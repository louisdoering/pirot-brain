//! Typed relations. A link can say what it means:
//!
//!   depends_on:: [[Signing]]          in the text, one per line
//!   supersedes: "[[Old deploy]]"      in the frontmatter (written by the write gate)
//!
//! Known kinds: supersedes, superseded_by, depends_on, part_of, contradicts, caused_by, fixes,
//! example_of, see_also. Any other `word::` is kept as written. Plain [[links]] stay "links".

use crate::brain::Brain;
use crate::text::fold;

pub const KINDS: &[(&str, &str)] = &[
    ("supersedes", "superseded_by"),
    ("depends_on", "needed_by"),
    ("part_of", "has_part"),
    ("contradicts", "contradicts"),
    ("caused_by", "causes"),
    ("fixes", "fixed_by"),
    ("example_of", "has_example"),
    ("see_also", "see_also"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Rel {
    pub from: usize,
    pub kind: String,
    pub to: usize,
}

fn targets(v: &str) -> Vec<String> {
    let mut out = vec![];
    let mut s = v;
    while let Some(a) = s.find("[[") {
        let Some(e) = s[a..].find("]]") else { break };
        out.push(s[a + 2..a + e].split(['|', '#']).next().unwrap_or("").trim().to_string());
        s = &s[a + e + 2..];
    }
    out
}

/// Every typed relation in the brain, from the notes' text and frontmatter.
pub fn all(b: &Brain) -> Vec<Rel> {
    let mut v = vec![];
    for (i, n) in b.notes.iter().enumerate() {
        if !n.md || crate::index::private(n) {
            continue;
        }
        if let Some(s) = n.meta.get("superseded_by") {
            for t in targets(s) {
                if let Some(j) = b.resolve_exact(&t) {
                    let r = Rel { from: j, kind: "supersedes".into(), to: i };
                    if j != i && !v.contains(&r) {
                        v.push(r);
                    }
                }
            }
        }
        let mut push = |kind: &str, t: &str| {
            if let Some(j) = b.resolve_exact(t).filter(|&j| !crate::index::private(&b.notes[j])) {
                if j != i {
                    let r = Rel { from: i, kind: kind.to_string(), to: j };
                    if !v.contains(&r) {
                        v.push(r);
                    }
                }
            }
        };
        if let Some(s) = n.meta.get("supersedes") {
            for t in targets(s) {
                push("supersedes", &t);
            }
        }
        let mut fence = false;
        for line in n.body.lines() {
            let l = line.trim_start_matches(['-', '*', ' ']);
            if l.starts_with("```") {
                fence = !fence;
            }
            if fence {
                continue;
            }
            if let Some((k, rest)) = l.split_once("::") {
                let k = fold(k.trim()).replace([' ', '-'], "_");
                if !k.is_empty() && k.len() <= 24 && k.chars().all(|c| c.is_alphanumeric() || c == '_') && rest.contains("[[") {
                    for t in targets(rest) {
                        push(&k, &t);
                    }
                }
            }
        }
    }
    v
}

fn inverse(k: &str) -> String {
    KINDS.iter().find(|x| x.0 == k).map(|x| x.1.to_string()).unwrap_or_else(|| format!("{k} (from)"))
}

/// `pirot rel <note>`: typed relations in and out. `pirot rel --kind depends_on`: all of one kind.
pub fn show(b: &Brain, key: Option<&str>, kind: Option<&str>) -> String {
    let rs = all(b);
    let t = |i: usize| format!("{} {}", b.notes[i].id, b.notes[i].title);
    if let Some(k) = key.filter(|k| !k.is_empty()) {
        let Some(i) = b.resolve(k) else { return format!("not found: {k}") };
        let mut s = format!("{} relations\n", t(i));
        let mut n = 0;
        for r in rs.iter().filter(|r| kind.is_none_or(|k| r.kind == k)) {
            if r.from == i {
                s.push_str(&format!("  {} → {}\n", r.kind, t(r.to)));
                n += 1;
            } else if r.to == i {
                s.push_str(&format!("  {} → {}\n", inverse(&r.kind), t(r.from)));
                n += 1;
            }
        }
        if n == 0 {
            s.push_str(&format!("  none typed. Add one in the text, e.g. depends_on:: [[{}]]\n", b.out[i].first().map(|&j| b.notes[j].title.clone()).unwrap_or("Other note".into())));
        }
        return s.trim_end().to_string();
    }
    let mut s = String::new();
    for r in rs.iter().filter(|r| kind.is_none_or(|k| r.kind == k)).take(80) {
        s.push_str(&format!("{} —{}→ {}\n", b.notes[r.from].title, r.kind, b.notes[r.to].title));
    }
    if s.is_empty() {
        return format!("no typed relations{}. Write them as kind:: [[Title]] in a note.", kind.map(|k| format!(" of kind {k}")).unwrap_or_default());
    }
    s.trim_end().to_string()
}

/// `pirot timeline [words]`: what was decided or learned when, newest first, with replacements.
pub fn timeline(b: &Brain, q: &str) -> String {
    let pick: Vec<usize> = if q.trim().is_empty() {
        (0..b.notes.len()).filter(|&i| !b.notes[i].src && b.notes[i].meta.contains_key("type")).collect()
    } else {
        b.search(&crate::index::topic(q), 30).into_iter().map(|h| h.0).collect()
    };
    let date = |i: usize| {
        let m = &b.notes[i].meta;
        m.get("valid_from").or(m.get("created")).cloned().unwrap_or_else(|| crate::schema::date_of(b.notes[i].mtime / 86_400_000))
    };
    let mut v: Vec<(String, usize)> = pick.into_iter().filter(|&i| !crate::index::private(&b.notes[i])).map(|i| (date(i), i)).collect();
    v.sort_by(|a, c| c.0.cmp(&a.0).then(a.1.cmp(&c.1)));
    if v.is_empty() {
        return format!("nothing dated{}", if q.is_empty() { String::new() } else { format!(" about \"{q}\"") });
    }
    let mut s = String::new();
    for (d, i) in v.iter().take(40) {
        let n = &b.notes[*i];
        let kind = n.meta.get("type").map(String::as_str).unwrap_or("note");
        let until = n.meta.get("valid_until").map(|u| format!(" until {u}")).unwrap_or_default();
        let rep = n.meta.get("superseded_by").map(|r| format!(" → replaced by {r}")).unwrap_or_default();
        s.push_str(&format!("{d}{until} {kind} {} {}{rep}\n", n.id, n.title));
    }
    s.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn typed_relations_from_text_and_frontmatter() {
        let dir = std::env::temp_dir().join(format!("pirot-rel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Build.md"), "# Build\n\ndepends_on:: [[Signing]]\n- Part of:: [[Release]]\n\n```\nx:: [[Nope]]\n```\n").unwrap();
        fs::write(dir.join("Signing.md"), "# Signing\n\ncert\n").unwrap();
        fs::write(dir.join("Release.md"), "---\ntype: decision\nsupersedes: \"[[Old]]\"\nvalid_from: 2026-03-01\n---\n# Release\n\nship\n").unwrap();
        fs::write(dir.join("Old.md"), "---\ntype: decision\nsuperseded_by: \"[[Release]]\"\nvalid_from: 2025-01-01\n---\n# Old\n\nold way\n").unwrap();
        let b = Brain::open(&dir).unwrap();
        let rs = all(&b);
        let k: Vec<String> = rs.iter().map(|r| format!("{}-{}-{}", b.notes[r.from].title, r.kind, b.notes[r.to].title)).collect();
        assert!(k.contains(&"Build-depends_on-Signing".into()), "{k:?}");
        assert!(k.contains(&"Build-part_of-Release".into()), "{k:?}");
        assert!(k.contains(&"Release-supersedes-Old".into()), "{k:?}");
        assert_eq!(rs.len(), 3);
        assert!(show(&b, Some("Signing"), None).contains("needed_by → "));
        let t = timeline(&b, "");
        assert!(t.find("Release").unwrap() < t.find("Old").unwrap() && t.contains("replaced by"), "{t}");
        let _ = fs::remove_dir_all(dir);
    }
}
