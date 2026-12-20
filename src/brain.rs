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
}

pub struct Brain {
    pub root: PathBuf,
    pub notes: Vec<Note>,
    pub by_id: HashMap<String, usize>,
    by_name: HashMap<String, usize>,
    pub out: Vec<Vec<usize>>,
    pub back: Vec<Vec<usize>>,
    pub broken: Vec<(usize, String)>,
    post: HashMap<String, Vec<(u32, f32)>>,
    terms: Vec<String>,
    dl: Vec<f32>,
    avgdl: f32,
    last_scan: Option<Instant>,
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
            by_id: HashMap::new(),
            by_name: HashMap::new(),
            out: vec![],
            back: vec![],
            broken: vec![],
            post: HashMap::new(),
            terms: vec![],
            dl: vec![],
            avgdl: 1.0,
            last_scan: None,
            build_ms: 0.0,
            exts: vec![],
            version: 0,
        };
        b.exts = crate::config::Config::load(&b.root).exts();
        b.reload(true);
        Ok(b)
    }

    /// Re-scan the vault. Throttled to 1x/s unless `force`. Returns true if something changed.
    pub fn reload(&mut self, force: bool) -> bool {
        if !force {
            if let Some(t) = self.last_scan {
                if t.elapsed().as_millis() < 1000 {
                    return false;
                }
            }
        }
        let t0 = Instant::now();
        self.last_scan = Some(t0);
        let mut files = Vec::new();
        walk(&self.root, &self.root, &self.exts, &mut files);
        let old: HashMap<&str, &Note> = self.notes.iter().map(|n| (n.rel.as_str(), n)).collect();
        let changed = files.len() != self.notes.len()
            || files.iter().any(|(rel, _, _, st)| old.get(rel.as_str()).map_or(true, |n| n.stamp != *st));
        if !changed && !self.notes.is_empty() {
            return false;
        }
        let mut notes = Vec::with_capacity(files.len());
        for (rel, abs, mt, st) in files {
            if let Some(n) = old.get(rel.as_str()).filter(|n| n.stamp == st) {
                notes.push((*n).clone());
            } else if let Ok(src) = fs::read_to_string(&abs) {
                let mut n = parse_note(&rel, &src, mt);
                n.stamp = st;
                notes.push(n);
            }
        }
        notes.sort_by(|a, b| a.rel.cmp(&b.rel));
        self.notes = notes;
        self.rebuild();
        self.build_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.version += 1;
        true
    }

    fn rebuild(&mut self) {
        let n = self.notes.len();
        self.by_id.clear();
        self.by_name.clear();
        for i in 0..n {
            let mut id = self.notes[i].id.clone();
            if self.by_id.contains_key(&id) {
                id = format!("{}{}", id, base36(i as u64, 2));
                self.notes[i].id = id.clone();
            }
            self.by_id.insert(id, i);
            let note = &self.notes[i];
            self.by_name.entry(fold(&note.title)).or_insert(i);
            let stem = stem_of(&note.rel);
            self.by_name.entry(fold(stem)).or_insert(i);
            self.by_name.entry(fold(note.rel.trim_end_matches(".md"))).or_insert(i);
        }
        // graph
        self.out = vec![vec![]; n];
        self.back = vec![vec![]; n];
        self.broken.clear();
        for i in 0..n {
            let mut seen = HashSet::new();
            for l in &self.notes[i].links {
                match self.by_name.get(&fold(l)) {
                    Some(&j) if j != i => {
                        if seen.insert(j) {
                            self.out[i].push(j);
                            self.back[j].push(i);
                        }
                    }
                    Some(_) => {}
                    None => self.broken.push((i, l.clone())),
                }
            }
        }
        // BM25 index (title x3, tags x2, body x1)
        self.post.clear();
        self.dl = vec![0.0; n];
        for (i, note) in self.notes.iter().enumerate() {
            let mut tf: HashMap<String, f32> = HashMap::new();
            for t in tokenize(&note.title) {
                *tf.entry(t).or_default() += 3.0;
            }
            for tag in &note.tags {
                for t in tokenize(tag) {
                    *tf.entry(t).or_default() += 2.0;
                }
            }
            for t in tokenize(&note.body) {
                *tf.entry(t).or_default() += 1.0;
            }
            self.dl[i] = tf.values().sum::<f32>().max(1.0);
            for (t, f) in tf {
                self.post.entry(t).or_default().push((i as u32, f));
            }
        }
        self.avgdl = if n > 0 { self.dl.iter().sum::<f32>() / n as f32 } else { 1.0 };
        self.terms = self.post.keys().cloned().collect();
        self.terms.sort();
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
                let mut it = self.notes.iter().enumerate().filter(|(_, n)| fold(&n.title).starts_with(&f));
                match (it.next(), it.next()) {
                    (Some((i, _)), None) => Some(i),
                    _ => {
                        // unique substring
                        let mut it = self.notes.iter().enumerate().filter(|(_, n)| fold(&n.title).contains(&f));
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
        let mut sc: HashMap<usize, f32> = HashMap::new();
        let last_raw = words(&rest).pop();
        let add_term = |term: &str, w: f32, sc: &mut HashMap<usize, f32>| {
            if let Some(p) = self.post.get(term) {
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
            let start = self.terms.partition_point(|t| t.as_str() < p.as_str());
            let stemmed = qt.last().cloned().unwrap_or_default();
            for t in self.terms[start..].iter().take_while(|t| t.starts_with(&p)).take(24) {
                if *t != stemmed {
                    add_term(t, 0.6, &mut sc);
                }
            }
        }
        let fq = fold(rest.trim());
        if !fq.is_empty() {
            for (i, note) in self.notes.iter().enumerate() {
                let ft = fold(&note.title);
                if ft == fq {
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

    /// Short snippet around the first query hit.
    pub fn snippet(&self, i: usize, q: &str, len: usize) -> String {
        let note = &self.notes[i];
        let p = plain(strip_title(&note.body));
        let chars: Vec<char> = p.chars().collect();
        let low: String = fold(&p);
        let ws = words(q);
        let mut pos = None;
        for w in &ws {
            let w3: String = w.chars().take(w.chars().count().max(4).min(6)).collect();
            if let Some(b) = low.find(&w3) {
                // map folded byte offset -> approx char offset
                let ci = low[..b].chars().count();
                pos = Some(ci.min(chars.len()));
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
                let t = fold(&self.notes[j].title);
                t.chars().count() >= 4 && contains_word(&body, &t)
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
        fs::write(&path, content).map_err(|e| e.to_string())?;
        self.reload(true);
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
        fs::write(&p, content).map_err(|e| e.to_string())?;
        self.reload(true);
        let rel = rel_of(&self.root, &p);
        self.notes.iter().find(|n| n.rel == rel).map(|n| n.id.clone()).ok_or("write failed".into())
    }

    /// Save a note from the editor. `title` renames the file when it changed.
    pub fn save(&mut self, i: Option<usize>, title: &str, raw: &str) -> Result<String, String> {
        let title = title.trim();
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
                    if to.exists() {
                        return Err("A memory with this name already exists.".into());
                    }
                    fs::rename(&cur, &to).map_err(|e| e.to_string())?;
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
        fs::write(&path, raw).map_err(|e| e.to_string())?;
        self.reload(true);
        let rel = rel_of(&self.root, &path);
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
        self.reload(true);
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
        self.reload(true);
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

fn walk(root: &Path, dir: &Path, exts: &[String], out: &mut Vec<(String, PathBuf, u64, (u64, u128))>) {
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
            let d = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
            out.push((rel_of(root, &p), p, d.as_millis() as u64, (md.len(), d.as_nanos())));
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
}
