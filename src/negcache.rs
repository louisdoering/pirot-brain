//! Negative cache: questions the brain had no answer for. A repeated miss is a known gap, shown
//! in the weekly review and to maintenance; an entry goes away by itself once a note answers it.

use crate::brain::Brain;
use crate::text::fold;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Miss {
    pub q: String,
    pub n: u32,
    pub first: u64,
    pub last: u64,
}

fn path(b: &Brain) -> std::path::PathBuf {
    b.root.join(".pirot/index/misses.json")
}

fn load(b: &Brain) -> BTreeMap<String, Miss> {
    fs::read_to_string(path(b)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn key(q: &str) -> String {
    let mut w = crate::text::tokenize(q);
    w.sort();
    w.dedup();
    if w.is_empty() { fold(q) } else { w.join(" ") }
}

/// Record a question with no answer and say so in a way that helps the asker.
pub fn miss(b: &Brain, q: &str) -> String {
    let mut m = load(b);
    let now = crate::activity::now_ms();
    let e = m.entry(key(q)).or_insert(Miss { q: q.to_string(), n: 0, first: now, last: now });
    e.n += 1;
    e.last = now;
    let n = e.n;
    if m.len() > 500 {
        let mut v: Vec<(String, u64)> = m.iter().map(|(k, x)| (k.clone(), x.last)).collect();
        v.sort_by_key(|x| x.1);
        for (k, _) in v.into_iter().take(100) {
            m.remove(&k);
        }
    }
    let _ = fs::create_dir_all(path(b).parent().unwrap());
    let _ = crate::text::write_atomic(&path(b), serde_json::to_string_pretty(&m).unwrap());
    let seen = if n > 1 { format!(" Known gap: asked {n} times.") } else { String::new() };
    format!("nothing in the brain about \"{q}\".{seen}\nIf you find out, save it: pirot save \"Title\" \"what you learned\" --type fact -s \"…\" -t tag\n~40t")
}

/// Questions asked 2+ times that still find nothing, most asked first. Answered ones are dropped.
pub fn gaps(b: &Brain) -> Vec<Miss> {
    let mut m = load(b);
    let before = m.len();
    m.retain(|_, x| b.search(&x.q, 1).is_empty());
    if m.len() != before {
        let _ = crate::text::write_atomic(&path(b), serde_json::to_string_pretty(&m).unwrap());
    }
    let mut v: Vec<Miss> = m.into_values().filter(|x| x.n >= 2).collect();
    v.sort_by_key(|x| std::cmp::Reverse((x.n, x.last)));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_misses_become_gaps_until_answered() {
        let dir = std::env::temp_dir().join(format!("pirot-neg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("A.md"), "# A\n\nsomething else\n").unwrap();
        let mut b = Brain::open(&dir).unwrap();
        assert!(!miss(&b, "kubernetes cluster").contains("Known gap"));
        assert!(miss(&b, "cluster kubernetes").contains("asked 2 times"));
        assert_eq!(gaps(&b).len(), 1);
        fs::write(dir.join("K.md"), "# Kubernetes\n\nOur kubernetes cluster runs on k3s.\n").unwrap();
        b.reload(true);
        assert!(gaps(&b).is_empty());
        let _ = fs::remove_dir_all(dir);
    }
}
