//! Glossary: notes of type `term` (with aliases). Terms used in a question or an answer are
//! explained in one line, so an AI doesn't guess what "the gate" or "Pirot" means here.

use crate::brain::Brain;
use crate::text::fold;

/// (note, names): the term's title and its aliases, folded.
pub fn terms(b: &Brain) -> Vec<(usize, Vec<String>)> {
    b.notes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.meta.get("type").is_some_and(|t| t == "term") && !n.meta.contains_key("superseded_by") && !crate::index::private(n))
        .map(|(i, n)| {
            let mut names = vec![fold(&n.title)];
            if let Some(a) = n.meta.get("aliases") {
                names.extend(crate::schema::list(a).iter().map(|x| fold(x)).filter(|x| !x.is_empty()));
            }
            (i, names)
        })
        .collect()
}

fn has_word(hay: &str, w: &str) -> bool {
    hay.match_indices(w).any(|(p, _)| {
        let before = hay[..p].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after = hay[p + w.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        before && after
    })
}

/// "Term: definition" for up to 5 terms mentioned in `text`.
pub fn used_in(b: &Brain, text: &str) -> Vec<String> {
    let hay = fold(text);
    terms(b)
        .into_iter()
        .filter(|(_, names)| names.iter().any(|n| n.len() > 1 && has_word(&hay, n)))
        .take(5)
        .map(|(i, _)| {
            let n = &b.notes[i];
            let def = if n.summary.is_empty() { crate::text::clip(&crate::text::compact(crate::brain::strip_title(&n.body)), 40).0 } else { n.summary.clone() };
            format!("{}: {}", n.title, def.trim())
        })
        .collect()
}

pub fn list(b: &Brain) -> String {
    let t = terms(b);
    if t.is_empty() {
        return "no terms yet. Add one: pirot save \"Name\" \"what it means here\" --type term -s \"One-sentence definition.\" -t glossary -f aliases=\"other name\"".into();
    }
    let mut s = String::new();
    for (i, _) in t {
        let n = &b.notes[i];
        let al = n.meta.get("aliases").map(|a| format!(" (also {})", crate::schema::list(a).join(", "))).unwrap_or_default();
        s.push_str(&format!("{}{al}: {}\n", n.title, n.summary));
    }
    s.trim_end().to_string()
}
