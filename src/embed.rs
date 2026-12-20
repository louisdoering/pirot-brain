//! Optional meaning search with a local embedding model (Ollama on 127.0.0.1). Off unless
//! `embed_model` is set in Settings; nothing leaves the computer. Note vectors are cached in
//! `.pirot/index/vectors.json` by file stamp, so only changed notes are embedded again.

use crate::brain::Brain;
use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    model: String,
    v: HashMap<String, (u128, Vec<f32>)>,
}

fn path(b: &Brain) -> std::path::PathBuf {
    b.root.join(".pirot/index/vectors.json")
}

/// POST to the local Ollama server. Short timeouts: search must never hang on it.
fn embed(model: &str, texts: &[String]) -> Option<Vec<Vec<f32>>> {
    let body = serde_json::json!({"model": model, "input": texts}).to_string();
    let mut s = TcpStream::connect_timeout(&"127.0.0.1:11434".parse().ok()?, Duration::from_millis(150)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(if texts.len() > 1 { 120 } else { 3 }))).ok()?;
    write!(s, "POST /api/embed HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    let json = out.split_once("\r\n\r\n")?.1;
    let json = if json.trim_start().starts_with('{') { json.to_string() } else { dechunk(json) };
    let v: serde_json::Value = serde_json::from_str(&json).ok()?;
    serde_json::from_value(v["embeddings"].clone()).ok()
}

fn dechunk(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((len, r)) = rest.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(len.trim(), 16) else { break };
        if n == 0 || r.len() < n {
            break;
        }
        out.push_str(&r[..n]);
        rest = r[n..].trim_start_matches("\r\n");
    }
    out
}

fn text_of(b: &Brain, i: usize) -> String {
    let n = &b.notes[i];
    let body: String = crate::brain::strip_title(&n.body).chars().take(800).collect();
    format!("{}\n{}\n{}", n.title, n.summary, body)
}

fn norm(v: &mut [f32]) {
    let l = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter_mut().for_each(|x| *x /= l);
}

/// Embed new and changed notes. Returns how many were embedded, or why it could not.
pub fn build(b: &Brain, cfg: &Config) -> Result<usize, String> {
    if cfg.embed_model.is_empty() {
        return Err("meaning search is off (Settings → AI access → Meaning search)".into());
    }
    let mut c: Cache = fs::read_to_string(path(b)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    if c.model != cfg.embed_model {
        c = Cache { model: cfg.embed_model.clone(), v: HashMap::new() };
    }
    let todo: Vec<usize> = (0..b.notes.len()).filter(|&i| c.v.get(&b.notes[i].rel).is_none_or(|e| e.0 != b.notes[i].stamp.1)).collect();
    let mut done = 0;
    for chunk in todo.chunks(16) {
        let texts: Vec<String> = chunk.iter().map(|&i| text_of(b, i)).collect();
        let vs = embed(&cfg.embed_model, &texts).ok_or("Ollama is not running on this computer, or the model is not pulled (ollama pull nomic-embed-text)")?;
        for (&i, mut v) in chunk.iter().zip(vs) {
            norm(&mut v);
            c.v.insert(b.notes[i].rel.clone(), (b.notes[i].stamp.1, v));
            done += 1;
        }
    }
    let live: std::collections::HashSet<&str> = b.notes.iter().map(|n| n.rel.as_str()).collect();
    c.v.retain(|k, _| live.contains(k.as_str()));
    let _ = fs::create_dir_all(path(b).parent().unwrap());
    fs::write(path(b), serde_json::to_string(&c).unwrap()).map_err(|e| e.to_string())?;
    Ok(done)
}

/// (note, cosine) for the k most similar notes. Empty when off, not built, or Ollama is down.
pub fn similar(b: &Brain, q: &str, k: usize) -> Vec<(usize, f32)> {
    let cfg = Config::load(&b.root);
    if cfg.embed_model.is_empty() {
        return vec![];
    }
    let Some(c) = fs::read_to_string(path(b)).ok().and_then(|t| serde_json::from_str::<Cache>(&t).ok()) else { return vec![] };
    if c.model != cfg.embed_model {
        return vec![];
    }
    let Some(mut qv) = embed(&cfg.embed_model, &[q.to_string()]).and_then(|mut v| v.pop()) else { return vec![] };
    norm(&mut qv);
    let mut out: Vec<(usize, f32)> = b
        .notes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| c.v.get(&n.rel).map(|(_, v)| (i, v.iter().zip(&qv).map(|(a, b)| a * b).sum::<f32>())))
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.truncate(k);
    out
}
