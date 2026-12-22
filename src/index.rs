//! Overview first, then deeper. The brain as a tree an AI can walk with a few hundred tokens:
//!
//!   level 0  map            islands (topics/projects), one line each
//!   level 1  open <island>  the notes in it, one line each
//!   level 2  peek <note>    the note's outline with token sizes per section
//!   level 3  read <note> -s <section>
//!   level 4  read <note> --full
//!
//! Islands are computed locally from links, projects and folders. Their one-line descriptions are
//! cached in `.pirot/index/islands.json` with a signature of their members, so only islands whose
//! notes changed are described again (a maintenance AI can write better descriptions there; they
//! stay until the island changes). Every answer ends with its token cost and the next steps.

use crate::brain::{Brain, Note};
use crate::text::{clip, compact, est_tokens, fold, fnv, base36, tokenize};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;

pub struct Island {
    pub key: String,
    pub name: String,
    pub hub: usize,
    pub members: Vec<usize>,
    pub desc: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Cached {
    sig: String,
    desc: String,
    /// "pirot" (computed) or the AI that wrote it during maintenance
    by: String,
}

/// Private notes (frontmatter `private: true`, or anything under `Private/`) are never shown to
/// an AI: not in search, ask, map, links, briefings or packs. Only the user sees them, in the app.
pub fn private(n: &Note) -> bool {
    n.rel.starts_with("Private/") || n.meta.get("private").is_some_and(|v| matches!(v.as_str(), "true" | "yes" | "1"))
}

/// Ids of notes an AI read or wrote in the last 90 days (from the activity log, cached by its size).
fn used_recently(b: &Brain) -> HashSet<String> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<(std::path::PathBuf, u64, HashSet<String>)>> = OnceLock::new();
    let p = b.root.join(".pirot/activity.jsonl");
    let len = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    let c = CACHE.get_or_init(|| Mutex::new((Default::default(), u64::MAX, HashSet::new())));
    let mut g = c.lock().unwrap();
    if g.0 != b.root || g.1 != len {
        let since = crate::activity::now_ms().saturating_sub(90 * 86_400_000);
        let (ev, _) = crate::activity::read(&b.root, None, 20_000);
        let ids: HashSet<String> = ev.iter().filter(|e| e["t"].as_u64().unwrap_or(0) >= since).flat_map(|e| e["ids"].as_array().cloned().unwrap_or_default()).filter_map(|v| v.as_str().map(String::from)).collect();
        *g = (b.root.clone(), len, ids);
    }
    g.2.clone()
}

/// Tiers: fresh (changed in the last 14 days), work (changed or used by an AI in the last 90 days,
/// or a hub), archive (the rest, and every replaced note). Archive stays searchable, ranks lower.
pub fn tiers(b: &Brain) -> Vec<&'static str> {
    let used = used_recently(b);
    let now = crate::activity::now_ms();
    (0..b.notes.len())
        .map(|i| {
            let n = &b.notes[i];
            let age = now.saturating_sub(n.mtime) / 86_400_000;
            if n.meta.contains_key("superseded_by") {
                "archive"
            } else if age < 14 {
                "fresh"
            } else if age < 90 || used.contains(&n.id) || b.degree(i) >= 5 {
                "work"
            } else {
                "archive"
            }
        })
        .collect()
}

/// How sure the brain is about a note, as one word.
pub fn certainty(n: &Note) -> &str {
    if n.meta.contains_key("superseded_by") {
        return "replaced";
    }
    // unconfirmed knowledge that nobody touched for half a year may no longer hold
    let old = crate::activity::now_ms().saturating_sub(n.mtime) > 180 * 86_400_000;
    if let Some(c) = n.meta.get("certainty") {
        return if old && (c == "likely" || c == "assumed") { "maybe-stale" } else { c };
    }
    if n.src {
        return "file";
    }
    if n.by.is_empty() {
        return "confirmed"; // written by the user
    }
    let conf: f32 = n.meta.get("confidence").and_then(|c| c.parse().ok()).unwrap_or(0.0);
    crate::schema::certainty_of(conf, false, 0)
}

fn weight(n: &Note) -> f32 {
    match certainty(n) {
        "confirmed" | "file" => 1.0,
        "likely" => 0.9,
        "assumed" => 0.75,
        "maybe-stale" => 0.6,
        "conflicting" => 0.55,
        "replaced" => 0.15,
        _ => 0.8,
    }
}

/// Islands: each linked folder, each project with 2+ notes, then link communities
/// (label propagation, hubs first, deterministic). Small leftovers go to "Loose notes".
pub fn islands(b: &Brain) -> Vec<Island> {
    let n = b.notes.len();
    let mut label: Vec<Option<String>> = vec![None; n];
    // folders
    for (i, note) in b.notes.iter().enumerate() {
        if note.src {
            let f = note.rel.split('/').nth(1).unwrap_or("files");
            label[i] = Some(format!("folder:{f}"));
        }
    }
    // projects
    let mut by_project: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, note) in b.notes.iter().enumerate() {
        if label[i].is_none() {
            if let Some(p) = note.meta.get("project").filter(|p| !p.is_empty() && *p != "general") {
                by_project.entry(p.clone()).or_default().push(i);
            }
        }
    }
    for (p, v) in &by_project {
        if v.len() >= 2 {
            for &i in v {
                label[i] = Some(format!("project:{p}"));
            }
        }
    }
    // link communities among the rest
    let mut order: Vec<usize> = (0..n).filter(|&i| label[i].is_none()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(b.degree(i)), b.notes[i].rel.clone()));
    let mut lp: Vec<usize> = (0..n).collect();
    for _ in 0..12 {
        let mut changed = false;
        for &i in &order {
            let mut cnt: BTreeMap<usize, usize> = BTreeMap::new();
            for &j in b.out[i].iter().chain(b.back[i].iter()) {
                if label[j].is_none() {
                    *cnt.entry(lp[j]).or_default() += 1 + b.degree(j).min(5);
                }
            }
            if let Some((&best, _)) = cnt.iter().max_by_key(|(l, c)| (**c, std::cmp::Reverse(**l))) {
                if best != lp[i] && cnt.get(&lp[i]).copied().unwrap_or(0) < cnt[&best] {
                    lp[i] = best;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for i in (0..n).filter(|&i| !private(&b.notes[i])) {
        let l = label[i].clone().unwrap_or_else(|| format!("links:{}", lp[i]));
        groups.entry(l).or_default().push(i);
    }
    let mut loose = vec![];
    let mut out = vec![];
    for (l, mut m) in groups {
        if l.starts_with("links:") && m.len() < 3 {
            loose.extend(m);
            continue;
        }
        m.sort_by_key(|&i| (std::cmp::Reverse(b.degree(i)), b.notes[i].title.to_lowercase()));
        let hub = m[0];
        let name = match l.split_once(':') {
            Some(("folder", f)) => format!("Folder {f}"),
            Some(("project", p)) => p.to_string(),
            _ => b.notes[hub].title.clone(),
        };
        out.push(Island { key: String::new(), name, hub, members: m, desc: String::new() });
    }
    if !loose.is_empty() {
        loose.sort_by_key(|&i| std::cmp::Reverse(b.notes[i].mtime));
        out.push(Island { key: String::new(), name: "Loose notes".into(), hub: loose[0], members: loose, desc: String::new() });
    }
    out.sort_by_key(|g| (g.name == "Loose notes", std::cmp::Reverse(g.members.len()), g.name.to_lowercase()));
    for g in &mut out {
        g.key = format!("i{}", base36(fnv(&fold(&g.name)), 3));
    }
    describe(b, &mut out);
    out
}

/// One line about an island, from its own notes: what it is mostly about and where to start.
fn local_desc(b: &Brain, g: &Island) -> String {
    let mut tags: HashMap<&str, usize> = HashMap::new();
    let mut words: HashMap<String, usize> = HashMap::new();
    for &i in &g.members {
        for t in &b.notes[i].tags {
            *tags.entry(t.as_str()).or_default() += 1;
        }
        for w in tokenize(&b.notes[i].title) {
            if w.len() > 2 {
                *words.entry(w).or_default() += 1;
            }
        }
    }
    let mut tv: Vec<(&str, usize)> = tags.into_iter().filter(|x| x.1 >= 2 || g.members.len() < 4).collect();
    tv.sort_by_key(|x| (std::cmp::Reverse(x.1), x.0.to_string()));
    let topics: Vec<String> = if tv.is_empty() {
        let mut wv: Vec<(String, usize)> = words.into_iter().collect();
        wv.sort_by_key(|x| (std::cmp::Reverse(x.1), x.0.clone()));
        wv.into_iter().take(3).map(|x| x.0).collect()
    } else {
        tv.into_iter().take(3).map(|x| format!("#{}", x.0)).collect()
    };
    let kinds: HashSet<&str> = g.members.iter().filter_map(|&i| b.notes[i].meta.get("type").map(String::as_str)).collect();
    let mut s = format!("{} notes", g.members.len());
    if !topics.is_empty() {
        s.push_str(&format!(" about {}", topics.join(", ")));
    }
    if kinds.contains("decision") {
        s.push_str(", with decisions");
    }
    s.push_str(&format!(". Start with {}.", b.notes[g.hub].title));
    s
}

fn sig(b: &Brain, g: &Island) -> String {
    let mut v: Vec<String> = g.members.iter().map(|&i| format!("{}:{}", b.notes[i].rel, b.notes[i].stamp.1)).collect();
    v.sort();
    base36(fnv(&v.join("|")), 8)
}

/// Fill descriptions: from the cache when the island is unchanged, else computed and stored.
fn describe(b: &Brain, gs: &mut [Island]) {
    let p = b.root.join(".pirot/index/islands.json");
    let mut cache: BTreeMap<String, Cached> = fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut dirty = false;
    for g in gs.iter_mut() {
        let s = sig(b, g);
        match cache.get(&g.key) {
            Some(c) if c.sig == s => g.desc = c.desc.clone(),
            _ => {
                g.desc = local_desc(b, g);
                cache.insert(g.key.clone(), Cached { sig: s, desc: g.desc.clone(), by: "pirot".into() });
                dirty = true;
            }
        }
    }
    let keys: HashSet<&String> = gs.iter().map(|g| &g.key).collect();
    let before = cache.len();
    cache.retain(|k, _| keys.contains(k));
    if dirty || cache.len() != before {
        let _ = fs::create_dir_all(p.parent().unwrap());
        let _ = crate::text::write_atomic(&p, serde_json::to_string_pretty(&cache).unwrap());
    }
}

/// Store a better description for an island (maintenance). Kept until the island changes.
pub fn set_desc(b: &Brain, key: &str, desc: &str, by: &str) -> Result<(), String> {
    let gs = islands(b);
    let g = gs.iter().find(|g| g.key == key).ok_or("unknown island")?;
    let p = b.root.join(".pirot/index/islands.json");
    let mut cache: BTreeMap<String, Cached> = fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    cache.insert(key.into(), Cached { sig: sig(b, g), desc: desc.trim().into(), by: by.into() });
    crate::text::write_atomic(&p, serde_json::to_string_pretty(&cache).unwrap()).map_err(|e| e.to_string())
}

fn foot(s: &mut String, next: &[String]) {
    let t = est_tokens(s) + 8;
    s.push_str(&format!("\n~{t}t"));
    if !next.is_empty() {
        s.push_str(&format!(" · next: {}", next.join(" · ")));
    }
}

fn island_of(gs: &[Island], i: usize) -> Option<&Island> {
    gs.iter().find(|g| g.members.contains(&i))
}

/// Level 0.
pub fn map(b: &Brain) -> String {
    let gs = islands(b);
    let mem = b.notes.iter().filter(|n| !n.src).count();
    let mut s = format!("brain: {mem} notes, {} files, {} islands, ~{}t in all\n", b.notes.len() - mem, gs.len(), b.total_tokens());
    for g in gs.iter().take(30) {
        s.push_str(&format!("{} {} · {}\n", g.key, g.name, g.desc));
    }
    if gs.len() > 30 {
        s.push_str(&format!("… {} more islands\n", gs.len() - 30));
    }
    let first = gs.first().map(|g| format!("open {}", g.key)).into_iter().collect::<Vec<_>>();
    foot(&mut s, &[first, vec!["ask \"task\"".into()]].concat());
    s
}

fn line(b: &Brain, i: usize) -> String {
    let n = &b.notes[i];
    let kind = n.meta.get("type").map(String::as_str).unwrap_or(if n.src { "file" } else { "note" });
    let c = certainty(n);
    let sum = if n.summary.is_empty() { String::new() } else { format!(" · {}", n.summary) };
    format!("{} {} [{kind}, {c}] ~{}t{sum}", n.id, n.title, n.tokens)
}

/// Level 1 for an island, level 2 for a note.
pub fn open(b: &Brain, key: &str) -> String {
    let gs = islands(b);
    let k = key.trim();
    if let Some(g) = gs.iter().find(|g| g.key == k || fold(&g.name) == fold(k)) {
        let mut s = format!("{} {} · {}\n", g.key, g.name, g.desc);
        let mut m = g.members.clone();
        // current notes first, replaced ones last
        m.sort_by_key(|&i| (b.notes[i].meta.contains_key("superseded_by"), std::cmp::Reverse(b.degree(i)), std::cmp::Reverse(b.notes[i].mtime)));
        for &i in m.iter().take(40) {
            s.push_str(&line(b, i));
            s.push('\n');
        }
        if m.len() > 40 {
            s.push_str(&format!("… {} more\n", m.len() - 40));
        }
        foot(&mut s, &[format!("peek {}", b.notes[g.hub].id), "map".into()]);
        return s;
    }
    peek(b, k)
}

/// Level 2: outline with tokens per section.
pub fn peek(b: &Brain, key: &str) -> String {
    let Some(i) = b.resolve(key).filter(|&i| !private(&b.notes[i])) else {
        let alt: Vec<String> = b.search(key, 3).into_iter().filter(|h| !private(&b.notes[h.0])).map(|(j, _)| format!("{} {}", b.notes[j].id, b.notes[j].title)).collect();
        return format!("not found: {key}{}", if alt.is_empty() { String::new() } else { format!("\ndid you mean: {}", alt.join(" · ")) });
    };
    let n = &b.notes[i];
    let gs = islands(b);
    let path = island_of(&gs, i).map(|g| format!("{} › ", g.name)).unwrap_or_default();
    let mut s = format!("# {} [{}] {path}{}\n{}\n", n.title, n.id, n.title, line(b, i).split_once(" [").map(|x| format!("[{}", x.1)).unwrap_or_default());
    if let Some(r) = n.meta.get("superseded_by") {
        s.push_str(&format!("replaced by {r}\n"));
    }
    let secs = b.sections(i);
    for (h, t) in &secs {
        let name = if h.is_empty() || *h == n.title { "(intro)".to_string() } else { h.clone() };
        let first = compact(t).lines().find(|l| !l.trim().is_empty() && !l.starts_with('#')).unwrap_or("").chars().take(70).collect::<String>();
        s.push_str(&format!("§ {name} ~{}t · {first}\n", est_tokens(t)));
    }
    if !b.out[i].is_empty() {
        s.push_str(&format!("links to: {}\n", b.out[i].iter().take(8).map(|&j| format!("{} {}", b.notes[j].id, b.notes[j].title)).collect::<Vec<_>>().join(", ")));
    }
    let best = secs.iter().max_by_key(|x| est_tokens(&x.1)).map(|x| if x.0.is_empty() { "(intro)".to_string() } else { x.0.clone() });
    let mut next = vec![];
    if let Some(h) = best {
        next.push(format!("read {} -s \"{h}\"", n.id));
    }
    next.push(format!("read {} --full (~{}t)", n.id, n.tokens));
    foot(&mut s, &next);
    s
}

/* ------------------------------------------------------------ ask */

struct Pick {
    i: usize,
    score: f32,
    why: Vec<String>,
}

/// Hybrid retrieval: BM25 (with prefixes and #tags) + optional local embeddings, then rerank by
/// certainty, recency and links. Replaced notes only show up as "older".
/// Question words carry no topic: "how do we deploy the app" searches for "deploy app".
const STOP: &[&str] = &[
    "a", "an", "the", "how", "what", "why", "when", "where", "which", "who", "do", "does", "did", "we", "i", "you", "our", "my", "is", "are", "was", "to", "of", "in",
    "on", "for", "and", "or", "with", "it", "this", "that", "can", "should", "be", "about", "there", "any", "wie", "was", "warum", "wann", "wo", "wer", "der", "die", "das",
    "ein", "eine", "und", "oder", "ist", "sind", "wir", "ich", "du", "mit", "zu", "von", "im", "in", "auf", "fur", "für", "den", "dem", "des", "es", "machen", "mache",
];

pub fn topic(q: &str) -> String {
    let kept: Vec<&str> = q.split_whitespace().filter(|w| w.starts_with('#') || !STOP.contains(&fold(w.trim_matches(|c: char| !c.is_alphanumeric())).as_str())).collect();
    if kept.is_empty() { q.to_string() } else { kept.join(" ") }
}

fn rank(b: &Brain, q: &str) -> Vec<Pick> {
    let (hits, fixed) = b.find(&topic(q), 16);
    let q = &fixed.clone().unwrap_or_else(|| topic(q));
    let qw: Vec<String> = tokenize(q);
    let top = hits.first().map(|h| h.1).unwrap_or(1.0).max(1e-6);
    let emb = crate::embed::similar(b, q, 16);
    let mut picks: HashMap<usize, Pick> = HashMap::new();
    for (i, sc) in &hits {
        let n = &b.notes[*i];
        let mut why = vec![];
        let tw: HashSet<String> = tokenize(&n.title).into_iter().collect();
        let in_title: Vec<&String> = qw.iter().filter(|w| tw.contains(*w)).collect();
        if !in_title.is_empty() {
            why.push(format!("title has \"{}\"", in_title.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ")));
        } else {
            why.push("text matches".into());
        }
        if fixed.is_some() {
            why.push(format!("closest spelling: \"{q}\""));
        }
        picks.insert(*i, Pick { i: *i, score: sc / top, why });
    }
    for (i, sim) in emb {
        let p = picks.entry(i).or_insert(Pick { i, score: 0.0, why: vec![] });
        if sim > 0.55 {
            p.score += (sim - 0.5) * 1.6;
            p.why.push(format!("similar meaning ({:.0}%)", sim * 100.0));
        }
    }
    // private notes go before anything is said about them, their titles included
    picks.retain(|i, _| !private(&b.notes[*i]));
    // one hop from the best hits: notes they link to get a small share
    let mut best: Vec<(usize, f32)> = picks.values().map(|p| (p.i, p.score)).collect();
    best.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (i, s) in best.into_iter().take(3) {
        for &j in &b.out[i] {
            let p = picks.entry(j).or_insert(Pick { i: j, score: 0.0, why: vec![] });
            if p.score < 0.25 {
                p.score += s * 0.25;
                p.why.push(format!("linked from {}", b.notes[i].title));
            }
        }
    }
    let now = crate::activity::now_ms();
    picks.retain(|i, _| !private(&b.notes[*i]));
    let tier = tiers(b);
    for p in picks.values_mut() {
        let n = &b.notes[p.i];
        let c = certainty(n);
        p.score *= weight(n);
        if tier[p.i] == "archive" {
            p.score *= 0.75;
        }
        let age_days = now.saturating_sub(n.mtime) as f32 / 86_400_000.0;
        p.score *= 1.0 + 0.15 * (-age_days / 60.0).exp();
        if c != "file" {
            p.why.push(c.to_string());
        }
    }
    let mut v: Vec<Pick> = picks.into_values().filter(|p| p.score > 0.05).collect();
    v.sort_by(|a, c| c.score.total_cmp(&a.score).then(a.i.cmp(&c.i)));
    v
}

/// The best section of a note for a question, by shared words.
fn best_section(b: &Brain, i: usize, q: &str) -> (String, String) {
    let qw: HashSet<String> = tokenize(&topic(q)).into_iter().collect();
    let secs = b.sections(i);
    secs.into_iter()
        .max_by_key(|(h, t)| {
            let tw = tokenize(&format!("{h} {t}"));
            let hit = tw.iter().filter(|w| qw.contains(*w)).count();
            (hit * 100).saturating_sub(est_tokens(t) / 50)
        })
        .unwrap_or_default()
}

/// Everything a task needs within `budget` tokens: path, certainty, why it was picked, the text.
pub fn ask(b: &Brain, q: &str, budget: usize) -> String {
    let budget = budget.clamp(150, 8000);
    let picks = rank(b, q);
    let gs = islands(b);
    if picks.is_empty() {
        return crate::negcache::miss(b, q);
    }
    let mut used = 60;
    let mut body = String::new();
    let mut shown = 0;
    let mut left: Vec<String> = vec![];
    let mut older: Vec<String> = vec![];
    for p in &picks {
        let n = &b.notes[p.i];
        if n.meta.contains_key("superseded_by") {
            older.push(format!("{} {} → replaced by {}", n.id, n.title, n.meta["superseded_by"]));
            continue;
        }
        let (h, t) = best_section(b, p.i, q);
        let txt = compact(crate::brain::strip_title(&t));
        let share = if shown == 0 { budget / 2 } else { budget / 5 };
        let room = budget.saturating_sub(used).min(share);
        if room < 40 {
            left.push(format!("{} {} ~{}t", n.id, n.title, n.tokens));
            continue;
        }
        let (cut, more) = clip(txt.trim(), room.saturating_sub(30));
        let path = format!(
            "{}{}{}",
            island_of(&gs, p.i).map(|g| format!("{} › ", g.name)).unwrap_or_default(),
            n.title,
            if h.is_empty() || h == n.title { String::new() } else { format!(" › {h}") }
        );
        let kind = n.meta.get("type").map(|t| format!("{t}, ")).unwrap_or_default();
        let since = n.meta.get("valid_from").map(|v| format!(", since {v}")).unwrap_or_default();
        shown += 1;
        let block = format!(
            "{shown} {path} [{}] {kind}{}{since}\n  why: {}\n{}{}\n",
            n.id,
            certainty(n),
            p.why.iter().filter(|w| !crate::schema::CERTAINTY.contains(&w.as_str()) && *w != "replaced").cloned().collect::<Vec<_>>().join("; "),
            cut,
            if more > 0 { format!("\n…[+{more}t: read {} -s \"{}\"]", n.id, if h.is_empty() { "(intro)" } else { &h }) } else { String::new() }
        );
        used += est_tokens(&block);
        body.push_str(&block);
    }
    let terms = crate::glossary::used_in(b, &format!("{q}\n{body}"));
    let mut s = format!("ask \"{q}\" · {shown} of {} matches · budget {budget}t\n{body}", picks.len());
    if !terms.is_empty() {
        s.push_str(&format!("terms: {}\n", terms.join(" · ")));
    }
    if !older.is_empty() {
        s.push_str(&format!("older: {}\n", older.join(" · ")));
    }
    if !left.is_empty() {
        s.push_str(&format!("left out: {}\n", left.join(" · ")));
    }
    let next = picks.first().map(|p| vec![format!("peek {}", b.notes[p.i].id)]).unwrap_or_default();
    foot(&mut s, &next);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> (Brain, std::path::PathBuf) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("pirot-index-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let w = |f: &str, t: &str| fs::write(dir.join(f), t).unwrap();
        w("Deploy.md", "---\ntype: decision\nproject: app\n---\n# Deploy\n\nWe deploy with a GitHub Action. See [[Signing]].\n\n## Rollback\n\nRe-run the previous tag to roll back a deploy.\n");
        w("Signing.md", "---\ntype: fact\nproject: app\n---\n# Signing\n\nThe app is signed with the Developer ID certificate.\n");
        w("Old deploy.md", "---\ntype: fact\nproject: app\nsuperseded_by: \"[[Deploy]]\"\n---\n# Old deploy\n\nWe deploy by copying the app by hand.\n");
        w("Sourdough.md", "# Sourdough\n\nFeed the starter daily. #cooking See [[Bread]] and [[Oven]].\n");
        w("Bread.md", "# Bread\n\nBake at 250 degrees. #cooking [[Oven]]\n");
        w("Oven.md", "# Oven\n\nThe oven runs hot. #cooking\n");
        (Brain::open(&dir).unwrap(), dir)
    }

    #[test]
    fn islands_follow_projects_and_links() {
        let (b, dir) = vault();
        let gs = islands(&b);
        let names: Vec<&str> = gs.iter().map(|g| g.name.as_str()).collect();
        assert!(names.contains(&"app"), "{names:?}");
        let cook = gs.iter().find(|g| g.members.iter().any(|&i| b.notes[i].title == "Bread")).unwrap();
        assert_eq!(cook.members.len(), 3);
        assert!(cook.desc.contains("#cooking"), "{}", cook.desc);
        assert!(dir.join(".pirot/index/islands.json").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn descriptions_are_recomputed_only_for_changed_islands() {
        let (mut b, dir) = vault();
        let gs = islands(&b);
        let app = gs.iter().find(|g| g.name == "app").unwrap().key.clone();
        let cook = gs.iter().find(|g| g.name != "app").unwrap().key.clone();
        set_desc(&b, &app, "Shipping the app.", "codex").unwrap();
        set_desc(&b, &cook, "Baking.", "codex").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(dir.join("Oven.md"), "# Oven\n\nThe oven runs hot; use the lower rack. #cooking\n").unwrap();
        b.reload(true);
        let gs = islands(&b);
        assert_eq!(gs.iter().find(|g| g.key == app).unwrap().desc, "Shipping the app.", "unchanged island keeps its description");
        assert_ne!(gs.iter().find(|g| g.key == cook).unwrap().desc, "Baking.", "changed island is described again");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn walking_down_costs_little_and_says_what_next() {
        let (b, dir) = vault();
        let m = map(&b);
        assert!(m.contains("app") && m.contains("next: open"), "{m}");
        let key = islands(&b).into_iter().find(|g| g.name == "app").unwrap().key;
        let o = open(&b, &key);
        assert!(o.contains("Deploy [decision"), "{o}");
        assert!(o.find("Old deploy").unwrap() > o.find("Signing").unwrap(), "replaced notes come last");
        let p = peek(&b, "Deploy");
        assert!(p.contains("§ Rollback") && p.contains("read"), "{p}");
        for out in [&m, &o, &p] {
            assert!(est_tokens(out) < 400);
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn private_notes_never_reach_an_ai() {
        let (mut b, dir) = vault();
        fs::create_dir_all(dir.join("Private")).unwrap();
        fs::write(dir.join("Private/Salary.md"), "# Salary\n\nMy deploy bonus is secret.\n").unwrap();
        fs::write(dir.join("Health.md"), "---\nprivate: true\n---\n# Health\n\nDeploy day stress notes.\n").unwrap();
        b.reload(true);
        let a = ask(&b, "deploy bonus stress", 800);
        assert!(!a.contains("Salary") && !a.contains("Health") && !a.contains("secret"), "{a}");
        assert!(!map(&b).contains("Salary"));
        assert!(peek(&b, "Salary").starts_with("not found"));
        assert!(!crate::agent::search(&b, "bonus", 5).contains("Salary"));
        assert!(crate::agent::read(&b, "Salary", "full", None, 500).starts_with("not found"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn ask_packs_reasons_and_hides_replaced_notes() {
        let (b, dir) = vault();
        let a = ask(&b, "how do we deploy", 600);
        assert!(a.contains("app › Deploy"), "{a}");
        assert!(a.contains("why: title has \"deploy\""), "{a}");
        assert!(a.contains("older: ") && a.contains("Old deploy"), "{a}");
        assert!(!a.contains("copying the app by hand"), "replaced text is not served: {a}");
        assert!(a.contains("Signing"), "linked note comes along: {a}");
        assert!(est_tokens(&a) <= 600);
        let _ = fs::remove_dir_all(dir);
    }
}
