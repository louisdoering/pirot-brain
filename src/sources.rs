//! Linked folders: folders from your computer are mirrored as copies into
//! `<vault>/Sources/<name>/`, so agents can search them instantly.
//! Originals are only ever read, never changed.

use crate::config::{Config, Source};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const DIR: &str = "Sources";
const MAX_FILES: usize = 20_000;

#[derive(Debug, Default, Clone)]
pub struct Stats {
    pub files: usize,
    pub bytes: u64,
    pub copied: usize,
    pub removed: usize,
}

pub fn dest(vault: &Path, name: &str) -> PathBuf {
    vault.join(DIR).join(name)
}

fn expand(p: &str) -> PathBuf {
    let p = p.trim();
    if let Some(rest) = p.strip_prefix("~/") {
        if let Ok(h) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
            return PathBuf::from(h).join(rest);
        }
    }
    PathBuf::from(p)
}

/// Validate a folder and register it. Returns the new source (not yet synced).
pub fn add(vault: &Path, cfg: &mut Config, path: &str) -> Result<Source, String> {
    let p = expand(path);
    let p = p.canonicalize().map_err(|_| format!("Folder not found: {}", p.display()))?;
    if !p.is_dir() {
        return Err(format!("Not a folder: {}", p.display()));
    }
    let v = vault.canonicalize().unwrap_or(vault.to_path_buf());
    if p.starts_with(&v) {
        return Err("This folder is already inside your brain.".into());
    }
    if v.starts_with(&p) {
        return Err("This folder contains your brain. Link a folder inside it instead.".into());
    }
    if p.parent().is_none() {
        return Err("Linking the whole disk is not supported. Pick a folder.".into());
    }
    let ps = p.to_string_lossy().to_string();
    if cfg.sources.iter().any(|s| s.path == ps) {
        return Err("This folder is already linked.".into());
    }
    let base: String = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Folder".into())
        .chars()
        .map(|c| if "/\\:*?\"<>|".contains(c) { '-' } else { c })
        .collect();
    let mut name = base.clone();
    let mut k = 2;
    while cfg.sources.iter().any(|s| s.name.eq_ignore_ascii_case(&name)) {
        name = format!("{base} {k}");
        k += 1;
    }
    let s = Source { name, path: ps, enabled: true, ..Default::default() };
    cfg.sources.push(s.clone());
    Ok(s)
}

/// Remove the copy (never the original).
pub fn remove_copy(vault: &Path, name: &str) {
    if name.is_empty() || name.contains("..") || name.contains('/') {
        return;
    }
    let _ = fs::remove_dir_all(dest(vault, name));
}

fn mtime(m: &fs::Metadata) -> u64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

/// Mirror `src.path` into `Sources/<name>`: copy new/changed files, delete vanished ones.
/// Runs without the brain lock; the brain picks up changes on its next scan.
pub fn sync(vault: &Path, exts: &[String], exclude: &[String], max_kb: u64, src: &Source) -> Result<Stats, String> {
    let from = expand(&src.path);
    if !from.is_dir() {
        return Err("Folder not found. It may have been moved or the drive is not connected.".into());
    }
    let to = dest(vault, &src.name);
    let ex: HashSet<String> = exclude.iter().map(|s| s.to_lowercase()).collect();
    let mut files = vec![];
    collect(&from, &from, exts, &ex, max_kb * 1024, &mut files)?;
    let mut st = Stats { files: files.len(), ..Default::default() };
    let mut keep = HashSet::new();
    for (rel, abs, size, mt) in &files {
        st.bytes += size;
        let d = to.join(rel);
        keep.insert(d.clone());
        let fresh = match fs::metadata(&d) {
            Ok(m) => m.len() != *size || mtime(&m) < *mt,
            Err(_) => true,
        };
        if fresh {
            if let Some(parent) = d.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            if fs::copy(abs, &d).is_ok() {
                st.copied += 1;
            }
        }
    }
    prune(&to, &keep, &mut st);
    Ok(st)
}

fn collect(root: &Path, dir: &Path, exts: &[String], ex: &HashSet<String>, max: u64, out: &mut Vec<(PathBuf, PathBuf, u64, u64)>) -> Result<(), String> {
    let Ok(rd) = fs::read_dir(dir) else { return Ok(()) };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || ex.contains(&name.to_lowercase()) {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let p = e.path();
        if ft.is_dir() {
            collect(root, &p, exts, ex, max, out)?;
        } else if ft.is_file() {
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !exts.contains(&ext) {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.len() > max || m.len() == 0 {
                continue;
            }
            out.push((p.strip_prefix(root).unwrap().to_path_buf(), p.clone(), m.len(), mtime(&m)));
            if out.len() > MAX_FILES {
                return Err(format!("More than {MAX_FILES} files. Link a smaller folder or skip more folders in Settings."));
            }
        }
    }
    Ok(())
}

/// Delete copies whose original is gone, then empty folders.
fn prune(dir: &Path, keep: &HashSet<PathBuf>, st: &mut Stats) -> bool {
    let Ok(rd) = fs::read_dir(dir) else { return false };
    let mut empty = true;
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if prune(&p, keep, st) {
                let _ = fs::remove_dir(&p);
            } else {
                empty = false;
            }
        } else if !keep.contains(&p) {
            if fs::remove_file(&p).is_ok() {
                st.removed += 1;
            }
        } else {
            empty = false;
        }
    }
    empty
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mirror() {
        let base = std::env::temp_dir().join(format!("pirot-src-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (orig, vault) = (base.join("orig"), base.join("vault"));
        fs::create_dir_all(orig.join("sub")).unwrap();
        fs::create_dir_all(orig.join("node_modules")).unwrap();
        fs::create_dir_all(&vault).unwrap();
        fs::write(orig.join("a.md"), "hello").unwrap();
        fs::write(orig.join("sub/b.py"), "print(1)").unwrap();
        fs::write(orig.join("img.png"), "x").unwrap();
        fs::write(orig.join("node_modules/c.js"), "x").unwrap();
        let mut cfg = Config::default();
        let s = add(&vault, &mut cfg, orig.to_str().unwrap()).unwrap();
        let st = sync(&vault, &cfg.exts(), &cfg.exclude, 512, &s).unwrap();
        assert_eq!((st.files, st.copied), (2, 2));
        assert!(dest(&vault, "orig").join("sub/b.py").exists());
        fs::remove_file(orig.join("a.md")).unwrap();
        let st = sync(&vault, &cfg.exts(), &cfg.exclude, 512, &s).unwrap();
        assert_eq!((st.files, st.copied, st.removed), (1, 0, 1));
        assert!(add(&vault, &mut cfg, orig.to_str().unwrap()).is_err());
        assert!(add(&vault, &mut cfg, base.to_str().unwrap()).is_err());
        let _ = fs::remove_dir_all(&base);
    }
}
