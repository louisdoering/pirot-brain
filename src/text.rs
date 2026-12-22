//! Tokenizer, stemming and small text helpers. No allocations beyond what is needed.

/// Fast, non-cryptographic hasher for the in-memory index (keys come from the user's own notes).
#[derive(Default, Clone, Copy)]
pub struct Fx(u64);
impl std::hash::Hasher for Fx {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut c = bytes.chunks_exact(8);
        for w in &mut c {
            self.write_u64(u64::from_le_bytes(w.try_into().unwrap()));
        }
        let r = c.remainder();
        if !r.is_empty() {
            let mut b = [0u8; 8];
            b[..r.len()].copy_from_slice(r);
            self.write_u64(u64::from_le_bytes(b) ^ ((r.len() as u64) << 56));
        }
    }
    #[inline]
    fn write_u8(&mut self, v: u8) {
        self.write_u64(v as u64);
    }
    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
}
pub type FxMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<Fx>>;

/// German and English words that carry no meaning for search.
#[inline]
fn is_stop(w: &str) -> bool {
    w.len() <= 6 && matches!(w,
        "der" | "die" | "das" | "und" | "oder" | "ein" | "eine" | "einer" | "eines" | "einem" | "einen"
            | "ist" | "sind" | "war" | "mit" | "von" | "zu" | "zum" | "zur" | "im" | "in" | "an" | "am"
            | "auf" | "fuer" | "es" | "ich" | "du" | "er" | "sie" | "wir" | "ihr" | "nicht" | "auch"
            | "als" | "wie" | "bei" | "den" | "dem" | "des" | "so" | "dass" | "da" | "wenn" | "aber"
            | "noch" | "nur" | "man" | "hat" | "haben" | "wird" | "werden" | "kann" | "aus" | "um"
            | "was" | "sich" | "mehr" | "sehr" | "hier" | "dann" | "diese" | "dieser" | "the" | "and"
            | "or" | "of" | "to" | "is" | "are" | "be" | "it" | "for" | "on" | "with" | "as" | "at"
            | "by" | "this" | "that" | "from" | "not" | "but" | "if" | "we" | "you" | "they" | "can"
            | "will" | "do" | "does" | "has" | "have" | "into" | "its" | "our" | "your"
    )
}

/// Light stemmer that works "well enough" for German and English.
pub fn stem(w: &str) -> &str {
    if w.len() <= 4 || w.bytes().any(|b| b.is_ascii_digit()) {
        return w;
    }
    for suf in [
        "ungen", "heiten", "keiten", "ingen", "ung", "ing", "ern", "en", "er", "es", "ed", "ly",
        "e", "s", "n",
    ] {
        if w.len() > suf.len() + 3 && w.ends_with(suf) {
            return &w[..w.len() - suf.len()];
        }
    }
    w
}

/// Lowercase + umlaut folding of a single char into `out`.
#[inline]
pub fn fold_into(ch: char, out: &mut String) {
    if ch.is_ascii() {
        out.push(ch.to_ascii_lowercase());
        return;
    }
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

/// Call `f` with every stemmed, folded term of `s` (stopwords skipped). Allocates one buffer.
pub fn each_token(s: &str, mut f: impl FnMut(&str)) {
    let mut cur = String::with_capacity(32);
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            fold_into(ch, &mut cur);
        } else if !cur.is_empty() {
            if cur.len() >= 2 && !is_stop(&cur) {
                f(stem(&cur));
            }
            cur.clear();
        }
    }
    if cur.len() >= 2 && !is_stop(&cur) {
        f(stem(&cur));
    }
}

/// Tokenize into stemmed, folded terms (stopwords removed).
pub fn tokenize(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    each_token(s, |t| out.push(t.to_string()));
    out
}

/// Is `a` at most `max` typos (insert, delete, replace, swap) away from `b`?
pub fn typo_distance(a: &str, b: &str, max: usize) -> Option<usize> {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > max {
        return None;
    }
    let mut pp = vec![0usize; b.len() + 1];
    let mut p: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut c = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            c[j] = (p[j] + 1).min(c[j - 1] + 1).min(p[j - 1] + (a[i - 1] != b[j - 1]) as usize);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                c[j] = c[j].min(pp[j - 2] + 1);
            }
        }
        if c.iter().min().is_some_and(|m| *m > max) {
            return None;
        }
        pp = std::mem::replace(&mut p, c);
    }
    Some(p[b.len()]).filter(|d| *d <= max)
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
    fn typos() {
        assert_eq!(typo_distance("kubernets", "kubernetes", 2), Some(1));
        assert_eq!(typo_distance("realese", "release", 1), None);
        assert_eq!(typo_distance("relaese", "release", 1), Some(1)); // swapped letters
        assert_eq!(typo_distance("bread", "tide", 2), None);
    }
    #[test]
    fn clip_works() {
        let (c, rest) = clip(&"abcd ".repeat(100), 10);
        assert!(c.len() <= 40 && rest > 0);
    }
}

/// Write a file so that a crash or a full disk can never leave half of it: write next to it,
/// then swap. The temporary name starts with a dot, so the index never picks it up.
pub fn write_atomic(p: impl AsRef<std::path::Path>, text: impl AsRef<[u8]>) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    // follow a symlink, so the link itself is not replaced
    let real = std::fs::canonicalize(p.as_ref()).unwrap_or_else(|_| p.as_ref().to_path_buf());
    let tmp = real.with_file_name(format!(".pirot-{}-{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let r = std::fs::write(&tmp, text).and_then(|_| {
        if let Ok(m) = std::fs::metadata(&real) {
            let _ = std::fs::set_permissions(&tmp, m.permissions());
        }
        std::fs::rename(&tmp, &real)
    });
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}
