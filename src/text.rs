//! Tokenizer, stemming and small text helpers. No allocations beyond what is needed.

const STOP: &[&str] = &[
    // de
    "der", "die", "das", "und", "oder", "ein", "eine", "einer", "eines", "einem", "einen", "ist",
    "sind", "war", "mit", "von", "zu", "zum", "zur", "im", "in", "an", "am", "auf", "fuer", "es",
    "ich", "du", "er", "sie", "wir", "ihr", "nicht", "auch", "als", "wie", "bei", "den", "dem",
    "des", "so", "dass", "da", "wenn", "aber", "noch", "nur", "man", "hat", "haben", "wird",
    "werden", "kann", "aus", "um", "was", "sich", "mehr", "sehr", "hier", "dann", "diese", "dieser",
    // en
    "the", "and", "or", "of", "to", "is", "are", "was", "be", "it", "for", "on", "with", "as",
    "at", "by", "this", "that", "from", "an", "not", "but", "if", "we", "you", "they", "can",
    "will", "do", "does", "has", "have", "into", "its", "our", "your",
];

#[inline]
fn is_stop(w: &str) -> bool {
    STOP.contains(&w)
}

/// Light stemmer that works "well enough" for German and English.
pub fn stem(w: &str) -> String {
    if w.len() <= 4 || w.bytes().any(|b| b.is_ascii_digit()) {
        return w.to_string();
    }
    for suf in [
        "ungen", "heiten", "keiten", "ingen", "ung", "ing", "ern", "en", "er", "es", "ed", "ly",
        "e", "s", "n",
    ] {
        if w.len() > suf.len() + 3 && w.ends_with(suf) {
            return w[..w.len() - suf.len()].to_string();
        }
    }
    w.to_string()
}

/// Lowercase + umlaut folding of a single char into `out`.
#[inline]
pub fn fold_into(ch: char, out: &mut String) {
    for l in ch.to_lowercase() {
        match l {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            'é' | 'è' | 'ê' => out.push('e'),
            'à' | 'á' | 'â' => out.push('a'),
            'ó' | 'ò' | 'ô' => out.push('o'),
            'í' | 'ì' => out.push('i'),
            _ => out.push(l),
        }
    }
}

pub fn fold(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        fold_into(c, &mut o);
    }
    o
}

/// Tokenize into stemmed, folded terms (stopwords removed).
pub fn tokenize(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        if cur.len() >= 2 && !is_stop(cur) {
            out.push(stem(cur));
        }
        cur.clear();
    };
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            fold_into(ch, &mut cur);
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// Raw folded words (no stemming) – used for prefix search & snippets.
pub fn words(s: &str) -> Vec<String> {
    fold(s)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 2 && !is_stop(w))
        .map(str::to_string)
        .collect()
}

/// Cheap token estimate (~4 chars per token, matches BPE tokenizers closely for prose).
#[inline]
pub fn est_tokens(s: &str) -> usize {
    (s.chars().count() + 3) / 4
}

/// Strip markdown noise and collapse whitespace – what an agent actually needs.
pub fn plain(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut last_space = true;
    let mut in_fence = false;
    for line in s.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        let t = if in_fence { t } else { t.trim_start_matches(['#', '>', '-', '*', ' ']) };
        for c in t.chars() {
            let c = match c {
                '*' | '`' | '[' | ']' | '_' if !in_fence => continue,
                c if c.is_whitespace() => ' ',
                c => c,
            };
            if c == ' ' {
                if last_space {
                    continue;
                }
                last_space = true;
            } else {
                last_space = false;
            }
            o.push(c);
        }
        if !last_space {
            o.push(' ');
            last_space = true;
        }
    }
    o.trim_end().to_string()
}

/// Compact markdown for agents: keep structure, drop blank-line runs and trailing spaces.
pub fn compact(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut blank = false;
    for line in s.lines() {
        let t = line.trim_end();
        if t.is_empty() {
            if !blank && !o.is_empty() {
                o.push('\n');
            }
            blank = true;
            continue;
        }
        blank = false;
        // emphasis markers cost tokens and carry no meaning for a model
        if t.contains("**") || t.contains("__") {
            o.push_str(&t.replace("**", "").replace("__", ""));
        } else {
            o.push_str(t);
        }
        o.push('\n');
    }
    o.trim_end().to_string()
}

/// Truncate to a token budget at a char boundary, preferring a line break.
pub fn clip(s: &str, budget_tokens: usize) -> (String, usize) {
    let max_chars = budget_tokens.saturating_mul(4);
    let n = s.chars().count();
    if n <= max_chars {
        return (s.to_string(), 0);
    }
    let cut: String = s.chars().take(max_chars).collect();
    let cut = match cut.rfind('\n') {
        Some(i) if i > max_chars / 2 => cut[..i].to_string(),
        _ => cut,
    };
    let rest = est_tokens(&s[cut.len().min(s.len())..]);
    (cut, rest)
}

pub fn base36(mut v: u64, len: usize) -> String {
    const A: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = Vec::with_capacity(len);
    for _ in 0..len {
        s.push(A[(v % 36) as usize]);
        v /= 36;
    }
    String::from_utf8(s).unwrap()
}

pub fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn slug_file(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| if "/\\:*?\"<>|#^[]".contains(c) { '-' } else { c })
        .collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() { "Untitled".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tok() {
        assert_eq!(tokenize("Die Größen der Häuser"), vec!["groess", "haeus"]);
        assert_eq!(tokenize("running tests"), vec!["runn", "test"]);
    }
    #[test]
    fn clip_works() {
        let (c, rest) = clip(&"abcd ".repeat(100), 10);
        assert!(c.len() <= 40 && rest > 0);
    }
}
