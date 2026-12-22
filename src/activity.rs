//! Activity log: every read and write by an AI (and by you) is appended to
//! `<vault>/.pirot/activity.jsonl`. The MCP server runs in its own process, so a
//! file is the simplest way for the desktop app to see what agents are doing.

use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 2 << 20;

fn path(vault: &Path) -> PathBuf {
    vault.join(".pirot/activity.jsonl")
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Note ids mentioned in an agent answer ("# Title [id]" headers, "id title · …" hit lines, "ok id …").
pub fn ids_in(op: &str, out: &str) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    let is_id = |s: &str| (5..=7).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase());
    for line in out.lines() {
        let cand = if matches!(op, "ask" | "context" | "open" | "map") {
            line.split_once(" [").and_then(|(_, r)| r.split(']').next()).map(str::to_string).or_else(|| line.split_whitespace().next().map(str::to_string))
        } else if line.starts_with("# ") {
            line.rsplit_once('[').and_then(|(_, r)| r.split(']').next()).map(str::to_string)
        } else if op == "search" || op == "links" {
            let mut it = line.split_whitespace();
            let first = it.next().unwrap_or("");
            let id = if op == "links" { it.next().unwrap_or("") } else { first };
            Some(id.to_string())
        } else if let Some(r) = line.strip_prefix("ok ") {
            r.split_whitespace().next().map(str::to_string)
        } else {
            None
        };
        if let Some(c) = cand {
            if is_id(&c) && !v.contains(&c) {
                v.push(c);
            }
        }
    }
    v.truncate(24);
    v
}

pub fn log(vault: &Path, who: &str, op: &str, q: &str, ids: &[String], tokens: usize) {
    let p = path(vault);
    if let Some(d) = p.parent() {
        let _ = fs::create_dir_all(d);
    }
    // keep the log small: when it grows past 2 MB, keep the newest half
    if fs::metadata(&p).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        if let Ok(s) = fs::read(&p) {
            let cut = s.len() / 2; // bytes: the middle may be inside a letter like "ä"
            let start = s[cut..].iter().position(|&c| c == b'\n').map_or(s.len(), |i| cut + i + 1);
            let _ = crate::text::write_atomic(&p, &s[start..]);
        }
    }
    let q: String = q.chars().take(160).collect();
    let line = json!({"t": now_ms(), "who": who, "op": op, "q": q, "ids": ids, "tok": tokens});
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{line}");
    }
}

/// Events after byte `offset` (or the newest `tail` events when offset is None).
/// Returns (events, new offset).
pub fn read(vault: &Path, offset: Option<u64>, tail: usize) -> (Vec<Value>, u64) {
    let p = path(vault);
    let Ok(mut f) = fs::File::open(&p) else { return (vec![], 0) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = match offset {
        Some(o) if o <= len => o,
        _ => len.saturating_sub(256 * 1024), // fresh read or the log was rotated
    };
    let mut raw = vec![];
    let _ = f.seek(SeekFrom::Start(start));
    let _ = f.read_to_end(&mut raw);
    let s = String::from_utf8_lossy(&raw);
    let mut lines: Vec<&str> = s.lines().collect();
    if offset.is_none() || offset.is_some_and(|o| o > len) {
        if start > 0 && !lines.is_empty() {
            lines.remove(0); // probably cut mid-line
        }
        let n = lines.len();
        lines = lines[n.saturating_sub(tail)..].to_vec();
    }
    let ev = lines.iter().filter_map(|l| serde_json::from_str::<Value>(l).ok()).collect();
    (ev, len)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn umlauts_survive_a_full_log() {
        let dir = std::env::temp_dir().join(format!("pirot-act-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".pirot")).unwrap();
        // every alignment of a two-byte letter at the cut and at the tail
        for pad in 0..3 {
            let line = format!("{}{}\n", "x".repeat(pad), "ä".repeat(5000));
            fs::write(path(&dir), line.repeat(230)).unwrap();
            log(&dir, "you", "create", "Größe", &[], 0);
            let (ev, _) = read(&dir, None, 5);
            assert_eq!(ev.last().unwrap()["q"], "Größe");
            assert!(fs::metadata(path(&dir)).unwrap().len() < MAX_BYTES);
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
