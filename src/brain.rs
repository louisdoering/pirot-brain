//! The brain: markdown vault -> notes -> link graph + BM25 index.
//! Everything lives in memory; reloads are incremental (only changed files are re-parsed).

use crate::text::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct Note {
    pub id: String,
    pub rel: String,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub links: Vec<String>,
    pub summary: String,
    pub heads: Vec<(u8, String)>,
    pub mtime: u64,
    pub tokens: usize,
    /// Who wrote it (frontmatter `by:`), empty = you.
    pub by: String,
    /// Markdown / plain text (links, tags, headings are parsed) vs. code & data files.
    pub md: bool,
    /// Read-only copy from a linked folder (lives under Sources/).
    pub src: bool,
    /// Every frontmatter field, keys lower-cased (type, project, confidence, valid_from …).
    pub meta: HashMap<String, String>,
    /// File size + modification time in ns: what tells a changed file apart on reload.
    pub stamp: (u64, u128),
    /// Fingerprint of the words in the text (0 = too short to compare). Equal = same text.
    pub sig: u64,
    /// Folded title, for lookups.
    pub ftitle: String,
    /// Term counts (index into the brain's dictionary, weighted count).
    tf: Vec<(u32, f32)>,
}

type File = (String, PathBuf, u64, (u64, u128));

/// Terms of the notes one worker parsed, numbered in the order they appeared.
#[derive(Default)]
struct Dict {
    ids: FxMap<Box<str>, u32>,
    count: Vec<f32>,
    touched: Vec<u32>,
}

impl Dict {
    #[inline]
    fn add(&mut self, t: &str, w: f32) {
        let id = match self.ids.get(t) {
            Some(&i) => i,
            None => {
                let i = self.count.len() as u32;
                self.ids.insert(t.into(), i);
                self.count.push(0.0);
                i
            }
        };
        let c = &mut self.count[id as usize];
        if *c == 0.0 {
            self.touched.push(id);
        }
        *c += w;
    }

    /// Count a note's terms (title x3, tags x2, body x1) and fingerprint its text.
    fn index(&mut self, n: &mut Note) {
        use std::hash::Hasher;
        each_token(&n.title, |t| self.add(t, 3.0));
        for tag in &n.tags {
            each_token(tag, |t| self.add(t, 2.0));
        }
        let text = strip_title(&n.body);
        let head = &n.body[..n.body.len() - text.len()];
        each_token(head, |t| self.add(t, 1.0));
        let (mut h, mut words) = (Fx::default(), 0);
        each_token(text, |t| {
            self.add(t, 1.0);
            h.write(t.as_bytes());
            h.write_u8(0xff);
            words += 1;
        });
        n.sig = if words < 6 { 0 } else { h.finish().max(1) };
        n.tf = self.touched.drain(..).map(|i| (i, std::mem::take(&mut self.count[i as usize]))).collect();
    }
}
pub struct Brain {
    pub root: PathBuf,
    pub notes: Vec<Note>,
    pub by_id: FxMap<String, usize>,
    by_name: FxMap<String, usize>,
    pub out: Vec<Vec<usize>>,
    pub back: Vec<Vec<usize>>,
    pub broken: Vec<(usize, String)>,
    /// Files that are not valid text, with the stamp they were tried at.
    pub unreadable: Vec<(String, (u64, u128))>,
    /// term -> number, number -> (note, count), and the numbers in alphabetical order
    dict: FxMap<Box<str>, u32>,
    names: Vec<Box<str>>,
    post: Vec<Vec<(u32, f32)>>,
    sorted: Vec<u32>,
    dl: Vec<f32>,
    avgdl: f32,
    last_scan: Option<Instant>,
    scan_ms: u128,
    pub build_ms: f64,
    /// File extensions that are indexed.
    pub exts: Vec<String>,
    /// Bumped on every rebuild, so clients can skip unchanged graphs.
    pub version: u64,
}

const K1: f32 = 1.2;
const B: f32 = 0.75;

impl Brain {
    pub fn open(root: impl Into<PathBuf>) -> std::io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        let mut b = Brain {
            root,
            notes: vec![],
            by_id: FxMap::default(),
            by_name: FxMap::default(),
            out: vec![],
            back: vec![],
            broken: vec![],
            unreadable: vec![],
            dict: FxMap::default(),
            names: vec![],
            post: vec![],
            sorted: vec![],
            dl: vec![],
            avgdl: 1.0,
            last_scan: None,
            scan_ms: 0,
            build_ms: 0.0,
            exts: vec![],
            version: 0,
        };
        b.exts = crate::config::Config::load(&b.root).exts();
        b.reload(true);
        Ok(b)
    }

    /// Re-scan the vault. Returns true if something changed. Unless `force`, at most once a second,
    /// and less often when a scan takes long, so a huge brain never keeps the CPU busy.
    pub fn reload(&mut self, force: bool) -> bool {
        if !force && self.last_scan.is_some_and(|t| t.elapsed().as_millis() < (self.scan_ms * 40).clamp(1000, 5000)) {
            return false;
        }
        let t0 = Instant::now();
        let mut files = Vec::new();
        walk(&self.root, &self.root, &self.exts, &mut files);
        self.scan_ms = t0.elapsed().as_millis();
        self.last_scan = Some(Instant::now());
        let changed = {
            let mut old: FxMap<&str, (u64, u128)> = self.notes.iter().map(|n| (n.rel.as_str(), n.stamp)).collect();
            old.extend(self.unreadable.iter().map(|(r, st)| (r.as_str(), *st)));
            files.len() != old.len() || files.iter().any(|f| old.get(f.0.as_str()) != Some(&f.3))
        };
        if !changed && self.version > 0 {
            return false;
        }
        let mut old: FxMap<String, Note> = std::mem::take(&mut self.notes).into_iter().map(|n| (n.rel.clone(), n)).collect();
        let bad: FxMap<String, (u64, u128)> = std::mem::take(&mut self.unreadable).into_iter().collect();
        let mut fresh: Vec<File> = vec![];
        for f in files {
            if bad.get(&f.0) == Some(&f.3) {
                self.unreadable.push((f.0, f.3));
                continue;
            }
            match old.remove(&f.0) {
                Some(n) if n.stamp == f.3 => self.notes.push(n),
                _ => fresh.push(f),
            }
        }
        self.read(fresh);
        self.rebuild();
        self.build_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.version += 1;
        true
    }

    /// Take in one file that was just written, without scanning the rest of the vault.
    fn refresh(&mut self, path: &Path) {
        let rel = rel_of(&self.root, path);
        self.notes.retain(|n| n.rel != rel);
        self.unreadable.retain(|u| u.0 != rel);
        if let Ok(md) = fs::metadata(path) {
            self.read(vec![file_of(rel, path.to_path_buf(), &md)]);
        }
        self.rebuild();
        self.version += 1;
    }

    /// Read and parse files, on all cores when there are many.
    fn read(&mut self, files: Vec<File>) {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
        let size = files.len().div_ceil(cores).max(64);
        let parse = |fs_: &[File]| {
            let mut d = Dict::default();
            let mut bad = vec![];
            let mut notes = Vec::with_capacity(fs_.len());
            for (rel, abs, mt, st) in fs_ {
                match fs::read_to_string(abs) {
                    Ok(src) => {
                        let mut n = parse_note(rel, &src, *mt);
                        n.stamp = *st;
                        d.index(&mut n);
                        notes.push(n);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::InvalidData => bad.push((rel.clone(), *st)),
                    Err(_) => {} // gone or locked: the next scan tries again
                }
            }
            (notes, d, bad)
        };
        let parts: Vec<_> = if files.len() <= size {
            vec![parse(&files)]
        } else {
            std::thread::scope(|s| {
                let hs: Vec<_> = files.chunks(size).map(|c| s.spawn(move || parse(c))).collect();
                hs.into_iter().filter_map(|h| h.join().ok()).collect()
            })
        };
        for (notes, d, bad) in parts {
            // the worker's term numbers -> the brain's
            let mut map = vec![0u32; d.count.len()];
            for (t, i) in d.ids {
                let next = self.names.len() as u32;
                let g = *self.dict.entry(t.clone()).or_insert(next);
                if g == next {
                    self.names.push(t);
                }
                map[i as usize] = g;
            }
            for mut n in notes {
                n.tf.iter_mut().for_each(|x| x.0 = map[x.0 as usize]);
                self.notes.push(n);
            }
            self.unreadable.extend(bad);
        }
    }

    /// Lookups, link graph and search index from the parsed notes. Only cheap work happens here.
    fn rebuild(&mut self) {
        self.notes.sort_by(|a, b| a.rel.cmp(&b.rel));
        let n = self.notes.len();
        self.by_id.clear();
        self.by_name.clear();
        for i in 0..n {
            // the id depends only on the file's path, so the app, the CLI and MCP always agree
            let low = self.notes[i].rel.to_lowercase();
            let mut id = base36(fnv(&low), 5);
            let mut k = 0;
            while self.by_id.contains_key(&id) {
                k += 1;
                id = format!("{}{}", &id[..5], base36(fnv(&format!("{low}#{k}")), 2));
            }
            self.notes[i].id = id.clone();
            self.by_id.insert(id, i);
            let note = &self.notes[i];
            self.by_name.entry(note.ftitle.clone()).or_insert(i);
            self.by_name.entry(fold(stem_of(&note.rel))).or_insert(i);
            self.by_name.entry(fold(note.rel.trim_end_matches(".md"))).or_insert(i);
        }
        // graph
        self.out = vec![vec![]; n];
        self.back = vec![vec![]; n];
        self.broken.clear();
        for i in 0..n {
            for l in &self.notes[i].links {
                match self.by_name.get(&fold(l)) {
                    Some(&j) if j != i => {
                        if !self.out[i].contains(&j) {
                            self.out[i].push(j);
                            self.back[j].push(i);
                        }
                    }
                    Some(_) => {}
                    None => self.broken.push((i, l.clone())),
                }
            }
        }
        // BM25 index
        self.post.iter_mut().for_each(Vec::clear);
        self.post.resize_with(self.names.len(), Vec::new);
        self.dl.clear();
        for (i, note) in self.notes.iter().enumerate() {
            let mut sum = 0.0;
            for &(t, f) in &note.tf {
                self.post[t as usize].push((i as u32, f));
                sum += f;
            }
            self.dl.push(sum.max(1.0));
        }
        self.avgdl = if n > 0 { self.dl.iter().sum::<f32>() / n as f32 } else { 1.0 };
        if self.sorted.len() != self.names.len() {
            self.sorted.extend(self.sorted.len() as u32..self.names.len() as u32);
            let names = &self.names;
            self.sorted.sort_by(|a, b| names[*a as usize].cmp(&names[*b as usize]));
        }
    }

    /// Only an id, a title or a file name, no guessing. What a [[link]] resolves to.
    pub fn resolve_exact(&self, key: &str) -> Option<usize> {
        let k = key.trim().trim_start_matches("[[").trim_end_matches("]]");
        let k = k.split(['|', '#']).next().unwrap_or(k).trim();
        self.by_id.get(k).or_else(|| self.by_name.get(&fold(k))).copied()
    }

    pub fn resolve(&self, key: &str) -> Option<usize> {
        let k = key.trim().trim_start_matches("[[").trim_end_matches("]]");
        self.by_id
            .get(k)
            .or_else(|| self.by_name.get(&fold(k)))
            .copied()
            .or_else(|| {
                // unique title prefix
                let f = fold(k);
                let mut it = self.notes.iter().enumerate().filter(|(_, n)| n.ftitle.starts_with(&f));
                match (it.next(), it.next()) {
                    (Some((i, _)), None) => Some(i),
                    _ => {
                        // unique substring
                        let mut it = self.notes.iter().enumerate().filter(|(_, n)| n.ftitle.contains(&f));
                        match (it.next(), it.next()) {
                            (Some((i, _)), None) => Some(i),
                            _ => None,
                        }
                    }
                }
            })
    }

    pub fn degree(&self, i: usize) -> usize {
        self.out[i].len() + self.back[i].len()
    }

    /// BM25 search with prefix expansion, tag filters (#tag), title bonus and a tiny graph prior.
    pub fn search(&self, q: &str, k: usize) -> Vec<(usize, f32)> {
        let mut tags = vec![];
        let mut rest = String::new();
        for w in q.split_whitespace() {
            if let Some(t) = w.strip_prefix('#').filter(|t| !t.is_empty()) {
                tags.push(fold(t));
            } else {
                rest.push_str(w);
                rest.push(' ');
            }
        }
        let has_tags = |i: usize| tags.iter().all(|t| self.notes[i].tags.iter().any(|x| fold(x) == *t || fold(x).starts_with(&format!("{t}/"))));
        let qt = tokenize(&rest);
        let n = self.notes.len() as f32;
        let mut sc: FxMap<usize, f32> = FxMap::default();
        let last_raw = words(&rest).pop();
        let add_term = |term: &str, w: f32, sc: &mut FxMap<usize, f32>| {
            if let Some(p) = self.dict.get(term).map(|&t| &self.post[t as usize]).filter(|p| !p.is_empty()) {
                let df = p.len() as f32;
                let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
                for &(d, f) in p {
                    let d = d as usize;
                    let norm = f * (K1 + 1.0) / (f + K1 * (1.0 - B + B * self.dl[d] / self.avgdl));
                    *sc.entry(d).or_default() += w * idf * norm;
                }
            }
        };
        for t in &qt {
            add_term(t, 1.0, &mut sc);
        }
        // prefix expansion for the last (possibly half-typed) word
        if let Some(p) = last_raw.filter(|p| p.len() >= 2) {
            let name = |t: &u32| &*self.names[*t as usize];
            let start = self.sorted.partition_point(|t| name(t) < p.as_str());
            let stemmed = qt.last().cloned().unwrap_or_default();
            let alive = |t: &&u32| !self.post[**t as usize].is_empty();
            for t in self.sorted[start..].iter().take_while(|t| name(t).starts_with(&p)).filter(alive).take(24).map(name) {
                if t != stemmed {
                    add_term(t, 0.6, &mut sc);
                }
            }
        }
        let fq = fold(rest.trim());
        if !fq.is_empty() {
            for (i, note) in self.notes.iter().enumerate() {
                let ft = &note.ftitle;
                if *ft == fq {
                    *sc.entry(i).or_default() += 6.0;
                } else if ft.contains(&fq) {
                    *sc.entry(i).or_default() += 2.5;
                }
            }
        }
        if qt.is_empty() && fq.is_empty() && !tags.is_empty() {
            for i in 0..self.notes.len() {
                sc.insert(i, 0.01);
            }
        }
        let mut v: Vec<(usize, f32)> = sc
            .into_iter()
            .filter(|(i, _)| has_tags(*i))
            .map(|(i, s)| (i, s + 0.15 * (1.0 + self.degree(i) as f32).ln()))
            .collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        v.truncate(k);
        v
    }

    /// Like `search`, but when nothing matches it tries the closest words the brain knows, so a
    /// typo still finds the note. Returns the corrected query when it did that.
    pub fn find(&self, q: &str, k: usize) -> (Vec<(usize, f32)>, Option<String>) {
        let hits = self.search(q, k);
        if !hits.is_empty() {
            return (hits, None);
        }
        let mut fixed = vec![];
        let mut changed = false;
        for w in q.split_whitespace() {
            let t = fold(w.trim_matches(|c: char| !c.is_alphanumeric()));
            let max = match t.chars().count() {
                0..=3 => 0,
                4..=7 => 1,
                _ => 2,
            };
            let st = stem(&t);
            let known = self.dict.get(st).is_some_and(|&i| !self.post[i as usize].is_empty());
            if w.starts_with('#') || max == 0 || known {
                fixed.push(w.to_string());
                continue;
            }
            // fewest typos first, then the more common word
            let best = (0..self.names.len())
                .filter(|&i| !self.post[i].is_empty())
                .filter_map(|i| typo_distance(st, &self.names[i], max).map(|d| (d, std::cmp::Reverse(self.post[i].len()), &self.names[i])))
                .min();
            match best {
                Some((_, _, name)) => {
                    fixed.push(name.to_string());
                    changed = true;
                }
                None => fixed.push(w.to_string()),
            }
        }
        if !changed {
            return (hits, None);
        }
        let q = fixed.join(" ");
        (self.search(&q, k), Some(q))
    }

    /// Short snippet around the first query hit.
    pub fn snippet(&self, i: usize, q: &str, len: usize) -> String {
        let note = &self.notes[i];
        let p = plain(strip_title(&note.body));
        let chars: Vec<char> = p.chars().collect();
        // folded text plus, for every folded byte, the character it came from (ä folds to two)
        let mut low = String::with_capacity(p.len());
        let mut at: Vec<u32> = Vec::with_capacity(p.len());
        for (ci, c) in chars.iter().enumerate() {
            fold_into(*c, &mut low);
            at.resize(low.len(), ci as u32);
        }
        let ws = words(q);
        let mut pos = None;
        for w in &ws {
            let w3: String = w.chars().take(w.chars().count().max(4).min(6)).collect();
            if let Some(b) = low.find(&w3) {
                pos = Some(at[b] as usize);
                break;
            }
        }
        let start = pos.map(|p| p.saturating_sub(len / 3)).unwrap_or(0);
        let end = (start + len).min(chars.len());
        let mut s: String = chars[start..end].iter().collect();
        if start > 0 {
            s.insert(0, '…');
        }
        if end < chars.len() {
            s.push('…');
        }
        if s.is_empty() { note.summary.clone() } else { s }
    }

    /// Split a note into (heading, text) sections. The title heading and empty sections are dropped.
    pub fn sections(&self, i: usize) -> Vec<(String, String)> {
        let note = &self.notes[i];
        if !note.md {
            return vec![(String::new(), note.body.clone())];
        }
        let mut out: Vec<(String, String)> = vec![(String::new(), String::new())];
        let mut fence = false;
        for line in note.body.lines() {
            if line.trim_start().starts_with("```") {
                fence = !fence;
            }
            if !fence {
                if let Some((lvl, h)) = heading(line) {
                    out.push((h.to_string(), String::new()));
                    if lvl == 1 && h == note.title {
                        continue; // title line carries no extra information
                    }
                }
            }
            let last = out.last_mut().unwrap();
            last.1.push_str(line);
            last.1.push('\n');
        }
        // keep a section only if it has content beyond its heading line
        out.retain(|(_, t)| t.lines().any(|l| !l.trim().is_empty() && heading(l).is_none()));
        out
    }

    /// Token-budgeted context pack: best sections of the best notes + graph neighbours.
    /// The top hit gets the largest share of the budget; neighbours only get a sliver.
    pub fn context(&self, q: &str, budget: usize) -> String {
        let hits = self.search(q, 8);
        if hits.is_empty() {
            return format!("no hits for \"{q}\"");
        }
        let mut order: Vec<(usize, f32)> = hits.clone();
        let mut seen: HashSet<usize> = hits.iter().map(|h| h.0).collect();
        for &(i, s) in hits.iter().take(3) {
            let mut nb: Vec<usize> = self.out[i].iter().chain(&self.back[i]).copied().collect();
            nb.sort_by_key(|&j| std::cmp::Reverse(self.degree(j)));
            for j in nb.into_iter().take(2) {
                if seen.insert(j) {
                    order.push((j, s * 0.3));
                }
            }
        }
        order.sort_by(|a, b| b.1.total_cmp(&a.1));
        let top = order[0].1.max(1e-6);
        let qt: HashSet<String> = tokenize(q).into_iter().collect();
        let mut out = String::new();
        let mut used = 0usize;
        let mut skipped = vec![];
        for (rank, (i, sc)) in order.into_iter().enumerate() {
            let note = &self.notes[i];
            let head = format!("# {} [{}]\n", note.title, note.id);
            let remaining = budget.saturating_sub(used + est_tokens(&head));
            if remaining < 24 || (rank > 0 && sc < top * 0.12) {
                skipped.push(note.id.clone());
                continue;
            }
            let share = if rank == 0 { budget / 2 } else { budget / 5 };
            let per = remaining.min(share.max(50));
            let secs = self.sections(i);
            let mut scored: Vec<(usize, usize)> = secs
                .iter()
                .enumerate()
                .map(|(k, (_, t))| (tokenize(t).iter().filter(|w| qt.contains(*w)).count(), k))
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            // take the best sections that fit, then emit them in document order
            let mut pick: Vec<usize> = vec![];
            let mut cost = 0;
            for &(hitsn, k) in &scored {
                let c = est_tokens(&compact(&secs[k].1));
                if pick.is_empty() || (hitsn > 0 && cost + c <= per) {
                    pick.push(k);
                    cost += c;
                }
            }
            pick.sort();
            let body: String = if secs.is_empty() {
                note.summary.clone()
            } else {
                pick.iter().map(|&k| compact(&secs[k].1)).collect::<Vec<_>>().join("\n")
            };
            let (txt, more) = clip(&body, per);
            let omitted: usize = more + (0..secs.len()).filter(|k| !pick.contains(k)).map(|k| est_tokens(&secs[k].1)).sum::<usize>();
            out.push_str(&head);
            out.push_str(&txt);
            if omitted > 0 {
                out.push_str(&format!(" …[+{omitted}t]"));
            }
            out.push('\n');
            used = est_tokens(&out);
        }
        // hard cap: never exceed the budget
        let tail = if skipped.is_empty() { String::new() } else { format!("more: {}", skipped.join(" ")) };
        let (mut out, _) = clip(out.trim_end(), budget.saturating_sub(est_tokens(&tail) + 1));
        if !tail.is_empty() {
            out.push('\n');
            out.push_str(&tail);
        }
        out
    }

    /// Unlinked mentions: other note titles that appear in this note's text but aren't linked.
    pub fn suggest(&self, i: usize) -> Vec<usize> {
        let body = fold(&self.notes[i].body);
        let linked: HashSet<usize> = self.out[i].iter().copied().collect();
        let mut v: Vec<usize> = (0..self.notes.len())
            .filter(|&j| j != i && !linked.contains(&j))
            .filter(|&j| {
                let t = &self.notes[j].ftitle;
                t.chars().count() >= 4 && contains_word(&body, t)
            })
            .collect();
        v.truncate(12);
        v
    }

    pub fn neighbours(&self, i: usize, depth: usize) -> Vec<(usize, usize)> {
        let mut seen = HashSet::from([i]);
        let mut q = VecDeque::from([(i, 0usize)]);
        let mut out = vec![];
        while let Some((x, d)) = q.pop_front() {
            if d == depth {
                continue;
            }
            for &y in self.out[x].iter().chain(&self.back[x]) {
                if seen.insert(y) {
                    out.push((y, d + 1));
                    q.push_back((y, d + 1));
                }
            }
        }
        out
    }

    pub fn path_of(&self, i: usize) -> PathBuf {
        self.root.join(&self.notes[i].rel)
    }

    pub fn raw(&self, i: usize) -> String {
        fs::read_to_string(self.path_of(i)).unwrap_or_default()
    }

    /// Create / append / replace a note. Returns its id.
    pub fn write(&mut self, title: &str, body: &str, mode: &str, tags: &[String], by: &str) -> Result<String, String> {
        if title.trim().is_empty() {
            return Err("title is empty".into());
        }
        let existing = self.resolve(title).filter(|&i| fold(&self.notes[i].title) == fold(title) || self.notes[i].id == title);
        if let Some(i) = existing.filter(|&i| self.notes[i].src) {
            return Err(format!("{} is a read-only copy from a linked folder; write a new memory instead", self.notes[i].title));
        }
        let path = match existing {
            Some(i) => self.path_of(i),
            None => {
                let mut p = self.root.join(format!("{}.md", slug_file(title)));
                let mut n = 2;
                while p.exists() {
                    p = self.root.join(format!("{} {n}.md", slug_file(title)));
                    n += 1;
                }
                p
            }
        };
        let content = match (existing, mode) {
            (Some(i), "append") => {
                let mut s = self.raw(i);
                if !s.ends_with('\n') {
                    s.push('\n');
                }
                s.push('\n');
                s.push_str(body.trim_end());
                s.push('\n');
                s
            }
            (Some(_), "create") => return Err(format!("exists: {title}")),
            _ => {
                let mut s = String::new();
                let needs_title = slug_file(title) != title.trim();
                if !tags.is_empty() || needs_title || !by.is_empty() {
                    s.push_str("---\n");
                    if needs_title {
                        s.push_str(&format!("title: {title}\n"));
                    }
                    if !by.is_empty() {
                        s.push_str(&format!("by: {by}\n"));
                    }
                    if !tags.is_empty() {
                        s.push_str(&format!("tags: [{}]\n", tags.join(", ")));
                    }
                    s.push_str("---\n");
                }
                s.push_str(body.trim_end());
                s.push('\n');
                s
            }
        };
        write_atomic(&path, &content).map_err(|e| e.to_string())?;
        self.refresh(&path);
        let rel = rel_of(&self.root, &path);
        self.notes.iter().find(|n| n.rel == rel).map(|n| n.id.clone()).ok_or("write failed".into())
    }

    /// Create a new file for `title` with exactly `content` (frontmatter included). Never overwrites.
    pub fn create(&mut self, title: &str, content: &str) -> Result<String, String> {
        let base = slug_file(title);
        let mut p = self.root.join(format!("{base}.md"));
        let mut n = 2;
        while p.exists() {
            p = self.root.join(format!("{base} {n}.md"));
            n += 1;
        }
        write_atomic(&p, content).map_err(|e| e.to_string())?;
        self.refresh(&p);
        let rel = rel_of(&self.root, &p);
        self.notes.iter().find(|n| n.rel == rel).map(|n| n.id.clone()).ok_or("write failed".into())
    }

    /// Save a note from the editor. `title` renames the file when it changed.
    pub fn save(&mut self, i: Option<usize>, title: &str, raw: &str) -> Result<String, String> {
        let title = title.trim();
        let mut moved = None;
        let mut raw = std::borrow::Cow::Borrowed(raw);
        let mut linked: Vec<(String, Vec<String>)> = vec![];
        let path = match i {
            Some(i) => {
                if self.notes[i].src {
                    return Err("Linked files are read-only copies. Edit the original file instead.".into());
                }
                let cur = self.path_of(i);
                let stem = stem_of(&self.notes[i].rel).to_string();
                if !title.is_empty() && slug_file(title) != stem && self.notes[i].md {
                    let ext = cur.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or("md".into());
                    let to = cur.with_file_name(format!("{}.{ext}", slug_file(title)));
                    // a change of upper/lower case is the same file on macOS and Windows
                    let same = fold(&slug_file(title)) == fold(&stem);
                    if to.exists() && !same {
                        return Err("A memory with this name already exists.".into());
                    }
                    fs::rename(&cur, &to).map_err(|e| e.to_string())?;
                    moved = Some(cur);
                    // the heading that carries the old name follows, and so do links to it
                    let head = format!("# {}", self.notes[i].title);
                    if let Some(at) = raw.lines().position(|l| l.trim_end() == head) {
                        let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
                        let mut ls: Vec<String> = raw.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect();
                        ls[at] = format!("# {title}");
                        raw = ls.join(nl).into();
                    }
                    let me = |l: &&String| self.by_name.get(&fold(l)) == Some(&i);
                    linked = self.back[i].iter().map(|&j| &self.notes[j]).filter(|n| n.md && !n.src)
                        .map(|n| (n.rel.clone(), n.links.iter().filter(me).cloned().collect())).collect();
                    to
                } else {
                    cur
                }
            }
            None => {
                let base = if title.is_empty() { "Untitled".to_string() } else { slug_file(title) };
                let mut p = self.root.join(format!("{base}.md"));
                let mut n = 2;
                while p.exists() {
                    p = self.root.join(format!("{base} {n}.md"));
                    n += 1;
                }
                p
            }
        };
        write_atomic(&path, raw.as_bytes()).map_err(|e| e.to_string())?;
        if let Some(o) = moved.filter(|o| *o != path) {
            self.refresh(&o);
        }
        self.refresh(&path);
        let rel = rel_of(&self.root, &path);
        for (from, links) in linked {
            // links by a name that still works stay as they are
            let gone: Vec<&String> = links.iter().filter(|l| self.by_name.get(&fold(l)).is_none_or(|&j| self.notes[j].rel != rel)).collect();
            let p = self.root.join(&from);
            let Ok(old) = fs::read_to_string(&p) else { continue };
            let mut new = old.clone();
            for l in gone {
                for end in ["]]", "|", "#"] {
                    new = new.replace(&format!("[[{l}{end}"), &format!("[[{}{end}", slug_file(title)));
                }
            }
            if new != old {
                crate::health::backup_note(&self.root, &from).map_err(|e| e.to_string())?;
                write_atomic(&p, &new).map_err(|e| e.to_string())?;
                self.refresh(&p);
            }
        }
        self.notes.iter().find(|n| n.rel == rel).map(|n| n.id.clone()).ok_or("save failed".into())
    }

    /// Undo a soft delete: move `.pirot/trash/<name>` back to where it was.
    pub fn restore(&mut self, name: &str) -> Result<String, String> {
        if name.contains('/') || name.contains("..") {
            return Err("unknown file".into());
        }
        let from = self.root.join(".pirot/trash").join(name);
        let rel = name.split_once('-').map(|x| x.1).ok_or("unknown file")?.replace("__", "/");
        let to = self.root.join(&rel);
        if to.exists() {
            return Err("A memory with this name exists again. The trashed copy stays in .pirot/trash.".into());
        }
        if let Some(d) = to.parent() {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        fs::rename(&from, &to).map_err(|_| "This memory is no longer in the trash.".to_string())?;
        self.refresh(&to);
        self.notes.iter().find(|n| n.rel == rel).map(|n| n.id.clone()).ok_or("restore failed".into())
    }

    /// Soft delete: move into .pirot/trash. Returns the name in the trash (for undo).
    pub fn trash(&mut self, i: usize) -> Result<String, String> {
        if self.notes[i].src {
            return Err("Linked files are copies. Remove the folder in Settings instead.".into());
        }
        let src = self.path_of(i);
        let dir = self.root.join(".pirot/trash");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let name = self.notes[i].rel.replace('/', "__");
        let tname = format!("{ts}-{name}");
        fs::rename(&src, dir.join(&tname)).map_err(|e| e.to_string())?;
        self.refresh(&src);
        Ok(tname)
    }

    pub fn total_tokens(&self) -> usize {
        self.notes.iter().map(|n| n.tokens).sum()
    }

    pub fn tag_counts(&self) -> Vec<(String, usize)> {
        let mut m: HashMap<&str, usize> = HashMap::new();
        for n in &self.notes {
            for t in &n.tags {
                *m.entry(t.as_str()).or_default() += 1;
            }
        }
        let mut v: Vec<(String, usize)> = m.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v
    }

    pub fn orphans(&self) -> Vec<usize> {
        (0..self.notes.len()).filter(|&i| self.degree(i) == 0).collect()
    }
}

fn contains_word(hay: &str, needle: &str) -> bool {
    let mut from = 0;
    while let Some(p) = hay[from..].find(needle) {
        let s = from + p;
        let e = s + needle.len();
        let ok_l = hay[..s].chars().next_back().map_or(true, |c| !c.is_alphanumeric());
        let ok_r = hay[e..].chars().next().map_or(true, |c| !c.is_alphanumeric());
        if ok_l && ok_r {
            return true;
        }
        from = s + needle.len().max(1);
        while !hay.is_char_boundary(from) {
            from += 1;
        }
    }
    false
}

fn strip_code(line: &str) -> String {
    if !line.contains('`') {
        return line.to_string();
    }
    line.split('`').enumerate().filter(|(k, _)| k % 2 == 0).map(|(_, p)| p).collect::<Vec<_>>().join(" ")
}

/// Body without a leading "# Title" line.
pub fn strip_title(body: &str) -> &str {
    let t = body.trim_start();
    if t.starts_with("# ") {
        t.split_once('\n').map(|x| x.1).unwrap_or("")
    } else {
        t
    }
}

fn rel_of(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// File name without its extension.
pub fn stem_of(rel: &str) -> &str {
    let f = rel.rsplit('/').next().unwrap_or(rel);
    match f.rsplit_once('.') {
        Some((s, e)) if is_md(e) => s,
        _ => f,
    }
}

fn is_md(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdx" | "txt")
}

fn file_of(rel: String, p: PathBuf, md: &fs::Metadata) -> File {
    let d = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
    (rel, p, d.as_millis() as u64, (md.len(), d.as_nanos()))
}

fn walk(root: &Path, dir: &Path, exts: &[String], out: &mut Vec<File>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        let p = e.path();
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            walk(root, &p, exts, out);
        } else if name.ends_with(".md") || name.rsplit_once('.').is_some_and(|(_, e)| exts.iter().any(|x| x.eq_ignore_ascii_case(e))) {
            out.push(file_of(rel_of(root, &p), p, &md));
        }
    }
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let t = line.trim_start();
    let h = t.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&h) && t[h..].starts_with(' ') {
        Some((h as u8, t[h..].trim()))
    } else {
        None
    }
}

pub fn parse_note(rel: &str, src: &str, mtime: u64) -> Note {
    let src = src.trim_start_matches('\u{feff}');
    let ext = rel.rsplit_once('.').map(|x| x.1).unwrap_or("");
    let in_sources = rel.starts_with(&format!("{}/", crate::sources::DIR));
    if !is_md(ext) {
        // code & data: whole file is the body, no markdown semantics
        let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
        let first = src.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        let summary: String = first.chars().take(140).collect();
        return Note {
            id: base36(fnv(&rel.to_lowercase()), 5),
            rel: rel.to_string(),
            title: name,
            body: src.to_string(),
            tags: vec![],
            links: vec![],
            summary,
            heads: vec![],
            mtime,
            tokens: est_tokens(src),
            by: String::new(),
            md: false,
            src: in_sources,
            meta: HashMap::new(),
            stamp: (0, 0),
            sig: 0,
            ftitle: fold(rel.rsplit('/').next().unwrap_or(rel)),
            tf: vec![],
        };
    }
    let mut fm: HashMap<String, String> = HashMap::new();
    let mut body = src;
    if let Some(rest) = src.strip_prefix("---\n").or_else(|| src.strip_prefix("---\r\n")) {
        if let Some(end) = rest.find("\n---") {
            for line in rest[..end].lines() {
                if let Some((k, v)) = line.split_once(':') {
                    fm.insert(k.trim().to_lowercase(), crate::schema::unquote(v));
                }
            }
            let after = &rest[end + 4..];
            body = after.strip_prefix('\n').or_else(|| after.strip_prefix("\r\n")).unwrap_or(after);
        }
    }
    let stem = stem_of(rel).to_string();
    let mut heads = vec![];
    let mut links = vec![];
    let mut tags: Vec<String> = vec![];
    if let Some(t) = fm.get("tags") {
        for x in t.trim_matches(['[', ']']).split(',') {
            let x = x.trim().trim_matches(['"', '\'', '#']).to_string();
            if !x.is_empty() {
                tags.push(x);
            }
        }
    }
    let mut fence = false;
    let mut first_para = String::new();
    let mut para_done = false;
    for line in body.lines() {
        if line.trim().is_empty() && !first_para.is_empty() {
            para_done = true;
        }
        if line.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        if let Some((lvl, h)) = heading(line) {
            heads.push((lvl, h.to_string()));
            continue;
        }
        if !para_done && first_para.len() < 160 && !line.trim().is_empty() && !line.trim_start().starts_with(['-', '>', '|', '!']) {
            if !first_para.is_empty() {
                first_para.push(' ');
            }
            first_para.push_str(line.trim());
        }
        // [[links]] (ignore `inline code`)
        let line_nc = strip_code(line);
        let line = line_nc.as_str();
        let mut s = line;
        while let Some(a) = s.find("[[") {
            let Some(b) = s[a + 2..].find("]]") else { break };
            let inner = &s[a + 2..a + 2 + b];
            let target = inner.split(['|', '#']).next().unwrap_or("").trim();
            if !target.is_empty() {
                links.push(target.to_string());
            }
            s = &s[a + 4 + b..];
        }
        // #tags (not headings, not inside words / urls)
        let bytes: Vec<char> = line.chars().collect();
        let mut k = 0;
        while k < bytes.len() {
            if bytes[k] == '#' && (k == 0 || bytes[k - 1].is_whitespace() || bytes[k - 1] == '(') {
                let mut e = k + 1;
                while e < bytes.len() && (bytes[e].is_alphanumeric() || "-_/".contains(bytes[e])) {
                    e += 1;
                }
                if e > k + 1 && !bytes[k + 1].is_ascii_digit() {
                    let t: String = bytes[k + 1..e].iter().collect();
                    if !tags.contains(&t) {
                        tags.push(t);
                    }
                }
                k = e;
            } else {
                k += 1;
            }
        }
    }
    let title = fm
        .get("title")
        .cloned()
        .filter(|t| !t.is_empty())
        .or_else(|| {
            // a leading "# Heading" counts as the title
            let first = body.lines().find(|l| !l.trim().is_empty())?;
            heading(first).filter(|h| h.0 == 1).map(|h| h.1.to_string())
        })
        .unwrap_or(stem);
    let mut summary = fm.get("summary").cloned().unwrap_or_else(|| plain(&first_para));
    if summary.chars().count() > 180 {
        summary = summary.chars().take(177).collect::<String>() + "…";
    }
    let tokens = est_tokens(body);
    let ftitle = fold(&title);
    Note {
        id: base36(fnv(&rel.to_lowercase()), 5),
        rel: rel.to_string(),
        title,
        body: body.to_string(),
        tags,
        links,
        summary,
        heads,
        mtime,
        tokens,
        by: fm.get("by").cloned().unwrap_or_default(),
        md: true,
        src: in_sources,
        meta: fm,
        stamp: (0, 0),
        sig: 0,
        ftitle,
        tf: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse() {
        let n = parse_note("a/Foo.md", "---\ntags: [x, y]\n---\n# Foo\nHello [[Bar|b]] and #tag1 here.\n## Sub\ntext", 1);
        assert_eq!(n.title, "Foo");
        assert_eq!(n.links, vec!["Bar"]);
        assert!(n.tags.contains(&"x".to_string()) && n.tags.contains(&"tag1".to_string()));
        assert_eq!(n.heads.len(), 2);
    }
    #[test]
    fn search_and_graph() {
        let dir = std::env::temp_dir().join(format!("pirot-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Rust.md"), "Rust is fast. See [[Tokio]].").unwrap();
        fs::write(dir.join("main.rs"), "# not a heading\nfn main() {}").unwrap();
        fs::write(dir.join("Tokio.md"), "Async runtime for #rust").unwrap();
        fs::write(dir.join("Coffee.md"), "Beans and [[Nowhere]]").unwrap();
        let b = Brain::open(&dir).unwrap();
        assert_eq!(b.notes.len(), 4);
        let m = b.resolve("main.rs").unwrap();
        assert!(!b.notes[m].md && b.notes[m].heads.is_empty() && b.sections(m).len() == 1);
        let r = b.search("fast", 3);
        assert_eq!(b.notes[r[0].0].title, "Rust");
        let r = b.search("tok", 3); // prefix
        assert_eq!(b.notes[r[0].0].title, "Tokio");
        assert_eq!(b.broken.len(), 1);
        let t = b.resolve("tokio").unwrap();
        assert_eq!(b.back[t].len(), 1);
        assert!(b.context("rust", 200).contains("# Rust ["));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn renaming_keeps_heading_and_links() {
        let dir = std::env::temp_dir().join(format!("pirot-ren-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Old.md"), "---\ntype: fact\n---\n# Old\n\ntext\n").unwrap();
        fs::write(dir.join("Other.md"), "see [[Old]], [[old|that one]], [[Old#Part]] and [[Older]]\n").unwrap();
        let mut b = Brain::open(&dir).unwrap();
        let i = b.notes.iter().position(|n| n.title == "Old").unwrap();
        let raw = b.raw(i);
        let id = b.save(Some(i), "New name", &raw).unwrap();
        let n = &b.notes[b.by_id[&id]];
        assert_eq!((n.title.as_str(), n.rel.as_str()), ("New name", "New name.md"));
        assert_eq!(fs::read_to_string(dir.join("Other.md")).unwrap(), "see [[New name]], [[New name|that one]], [[New name#Part]] and [[Older]]\n");
        assert_eq!(b.back[b.by_id[&id]].len(), 1);
        assert_eq!(fs::read_dir(dir.join(".pirot/backups/notes")).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn edits_show_up_and_typos_still_find() {
        let dir = std::env::temp_dir().join(format!("pirot-inc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for i in 0..300 {
            fs::write(dir.join(format!("N{i}.md")), format!("# N{i}\n\nplain note number {i}, see [[N{}]]\n", (i + 1) % 300)).unwrap();
        }
        fs::write(dir.join("Bad.md"), [0xff, 0xfe, 0x41]).unwrap();
        let mut b = Brain::open(&dir).unwrap();
        assert_eq!((b.notes.len(), b.unreadable.len()), (300, 1));
        assert!(!b.reload(true), "an unreadable file must not trigger a rebuild every time");
        let id = b.create("Größe", "# Größe\n\nKubernetes cluster size\n").unwrap();
        let v = b.version;
        assert_eq!(b.notes[b.search("groesse", 3)[0].0].id, id);
        assert!(b.search("kubrenetes", 3).is_empty());
        let (h, fixed) = b.find("kubrenetes", 3);
        assert_eq!((b.notes[h[0].0].id.as_str(), fixed.is_some()), (id.as_str(), true));
        // rename + new text: the old words are gone, the new ones are found, links are intact
        let i = b.by_id[&id];
        b.save(Some(i), "Cluster", "# Cluster\n\nnomad instead\n").unwrap();
        assert!(b.search("kubernetes", 3).is_empty() && b.version > v);
        assert_eq!(b.notes[b.search("nomad", 3)[0].0].title, "Cluster");
        assert!(!b.reload(true), "the in-memory state equals the files");
        assert_eq!(b.out.iter().map(Vec::len).sum::<usize>(), 300);
        // the same as a fresh start
        let c = Brain::open(&dir).unwrap();
        assert_eq!(b.notes.iter().map(|n| (&n.id, n.sig)).collect::<Vec<_>>(), c.notes.iter().map(|n| (&n.id, n.sig)).collect::<Vec<_>>());
        assert_eq!(b.search("plain number 7", 5), c.search("plain number 7", 5));
        let _ = fs::remove_dir_all(&dir);
    }
}
