//! Answer packs: questions an AI asks again and again ("how do we release?") answered once and
//! kept in `.pirot/packs/`. A pack is served as long as its signature holds: the same notes still
//! rank for the question and none of them changed. Otherwise it is rebuilt on the spot, so a pack
//! is never stale when it is read. Packs are made by hand (`pirot pack add`) or automatically for
//! questions asked three times.

use crate::brain::Brain;
use crate::text::{base36, fnv, fold};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
pub struct Pack {
    pub q: String,
    pub budget: usize,
    pub sig: String,
    pub text: String,
    pub built: u64,
    pub hits: u32,
    /// "you" (added by hand) or "auto"
    pub by: String,
}

fn dir(b: &Brain) -> PathBuf {
    b.root.join(".pirot/packs")
}

pub fn key(q: &str) -> String {
    let mut w = crate::text::tokenize(&crate::index::topic(q));
    w.sort();
    w.dedup();
    base36(fnv(&w.join(" ")), 8)
}

/// What the answer depends on: the notes that rank for the question, with their file stamps,
/// plus the glossary (terms are explained in answers).
pub fn signature(b: &Brain, q: &str) -> String {
    let mut parts: Vec<String> = b.search(&crate::index::topic(q), 16).into_iter().map(|(i, _)| format!("{}:{}", b.notes[i].rel, b.notes[i].stamp.1)).collect();
    for (i, _) in crate::glossary::terms(b) {
        parts.push(format!("t{}:{}", b.notes[i].rel, b.notes[i].stamp.1));
    }
    base36(fnv(&parts.join("|")), 10)
}

fn load(b: &Brain, k: &str) -> Option<Pack> {
    fs::read_to_string(dir(b).join(format!("{k}.json"))).ok().and_then(|t| serde_json::from_str(&t).ok())
}

fn store(b: &Brain, k: &str, p: &Pack) {
    let _ = fs::create_dir_all(dir(b));
    let _ = crate::text::write_atomic(&dir(b).join(format!("{k}.json")), serde_json::to_string_pretty(p).unwrap());
}

pub fn all(b: &Brain) -> Vec<(String, Pack)> {
    let mut v: Vec<(String, Pack)> = fs::read_dir(dir(b))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let k = n.strip_suffix(".json")?.to_string();
            Some((k.clone(), load(b, &k)?))
        })
        .collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1.hits));
    v
}

fn build(b: &Brain, q: &str, budget: usize, by: &str, hits: u32) -> Pack {
    Pack { q: q.to_string(), budget, sig: signature(b, q), text: crate::index::ask(b, q, budget), built: crate::activity::now_ms(), hits, by: by.into() }
}

/// The answer for `q`: from its pack when the pack still holds, else freshly computed (and a pack
/// is made once a question has been asked three times).
pub fn answer(b: &Brain, q: &str, budget: usize) -> String {
    let k = key(q);
    if let Some(mut p) = load(b, &k) {
        if p.budget == budget || budget == 0 {
            p.hits += 1;
            if p.sig == signature(b, q) {
                let text = p.text.replacen(&format!("ask \"{}\"", p.q), &format!("ask \"{q}\" · pack"), 1);
                store(b, &k, &p);
                return text;
            }
            let p = build(b, q, p.budget, &p.by, p.hits);
            store(b, &k, &p);
            return p.text;
        }
    }
    let text = crate::index::ask(b, q, budget);
    if !text.starts_with("nothing in the brain") && seen_often(b, q) {
        store(b, &k, &Pack { q: q.to_string(), budget, sig: signature(b, q), text: text.clone(), built: crate::activity::now_ms(), hits: 3, by: "auto".into() });
    }
    text
}

/// Has this question (same topic words) been asked 2+ times before? Reads the tail of the log.
fn seen_often(b: &Brain, q: &str) -> bool {
    let want = key(q);
    let (ev, _) = crate::activity::read(&b.root, None, 400);
    ev.iter().filter(|e| matches!(e["op"].as_str(), Some("ask" | "context")) && e["q"].as_str().is_some_and(|x| key(x) == want)).count() >= 2
}

pub fn add(b: &Brain, q: &str, budget: usize) -> String {
    let k = key(q);
    let p = build(b, q, budget, "you", 0);
    store(b, &k, &p);
    format!("pack {k} saved for \"{q}\" (~{}t). Served while its notes don't change.", crate::text::est_tokens(&p.text))
}

/// Packs whose notes changed (for doctor: PACK_STALE).
pub fn stale(b: &Brain) -> Vec<String> {
    all(b).into_iter().filter(|(_, p)| p.sig != signature(b, &p.q)).map(|(k, _)| k).collect()
}

/// Rebuild stale packs. Returns how many.
pub fn refresh(b: &Brain) -> usize {
    let mut n = 0;
    for (k, p) in all(b) {
        if p.sig != signature(b, &p.q) {
            store(b, &k, &build(b, &p.q, p.budget, &p.by, p.hits));
            n += 1;
        }
    }
    n
}

pub fn list(b: &Brain) -> String {
    let v = all(b);
    if v.is_empty() {
        return "no packs. Questions asked three times get one; or: pirot pack add \"question\"".into();
    }
    let st = stale(b);
    v.iter()
        .map(|(k, p)| format!("{k} \"{}\" · {} use(s) · {}{}", p.q, p.hits, if p.by == "auto" { "auto" } else { "added" }, if st.contains(k) { " · rebuilds on next use" } else { "" }))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Remove a pack (a cache entry; nothing of the user's is lost).
pub fn drop_pack(b: &Brain, q: &str) -> String {
    let k = if q.len() == 8 && load(b, q).is_some() { q.to_string() } else { key(q) };
    match fs::remove_file(dir(b).join(format!("{k}.json"))) {
        Ok(_) => format!("pack {k} dropped"),
        Err(_) => format!("no pack for \"{}\"", fold(q)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_hold_until_their_notes_change() {
        let dir = std::env::temp_dir().join(format!("pirot-pack-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Release.md"), "# Release\n\nWe release on Fridays after the tests pass.\n").unwrap();
        let mut b = Brain::open(&dir).unwrap();
        add(&b, "how do we release", 400);
        let a = answer(&b, "how do we release?", 400);
        assert!(a.contains("· pack") && a.contains("Fridays"), "{a}");
        assert!(stale(&b).is_empty());
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(dir.join("Release.md"), "# Release\n\nWe release on Mondays now.\n").unwrap();
        b.reload(true);
        assert_eq!(stale(&b).len(), 1);
        let a = answer(&b, "how do we release", 400);
        assert!(a.contains("Mondays") && !a.contains("· pack"), "rebuilt, not served stale: {a}");
        assert!(answer(&b, "release how", 400).contains("· pack"));
        let _ = fs::remove_dir_all(dir);
    }
}
