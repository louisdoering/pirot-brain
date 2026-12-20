//! Snapshots: a copy of every memory (not linked folders, not caches) in `.pirot/snapshots/<ts>/`,
//! with the health score and eval result at that moment. Taken before every maintenance run and on
//! request. Rolling back is always the user's decision: current files are moved to the trash first,
//! so a rollback can itself be undone.

use crate::brain::Brain;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Meta {
    pub name: String,
    pub why: String,
    pub t: u64,
    pub files: usize,
    pub score: u32,
    pub eval: Option<(usize, usize)>,
}

fn dir(b: &Brain) -> PathBuf {
    b.root.join(".pirot/snapshots")
}

fn memories(root: &Path, at: &Path, out: &mut Vec<String>) {
    for e in fs::read_dir(at).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let p = e.path();
        if name.starts_with('.') || (at == root && name == "Sources") {
            continue;
        }
        if p.is_dir() {
            memories(root, &p, out);
        } else if name.ends_with(".md") {
            out.push(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
        }
    }
}

pub fn take(b: &Brain, why: &str) -> Result<Meta, String> {
    let t = crate::activity::now_ms();
    let name = format!("{}-{}", crate::schema::today(), crate::text::base36(t, 4));
    let to = dir(b).join(&name);
    let mut files = vec![];
    memories(&b.root, &b.root, &mut files);
    for f in &files {
        let d = to.join("files").join(f);
        fs::create_dir_all(d.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::copy(b.root.join(f), &d).map_err(|e| e.to_string())?;
    }
    let cfg = crate::config::Config::load(&b.root);
    let score = crate::health::score(b, &crate::health::check(b, &cfg));
    let m = Meta { name: name.clone(), why: why.into(), t, files: files.len(), score, eval: crate::selftest::eval(b).map(|e| (e.passed, e.total)) };
    fs::write(to.join("meta.json"), serde_json::to_string_pretty(&m).unwrap()).map_err(|e| e.to_string())?;
    // keep the newest 20 snapshots (they are copies; the notes themselves are untouched)
    let mut all = list(b);
    if all.len() > 20 {
        all.sort_by_key(|m| m.t);
        for old in &all[..all.len() - 20] {
            let _ = fs::remove_dir_all(dir(b).join(&old.name));
        }
    }
    Ok(m)
}

pub fn list(b: &Brain) -> Vec<Meta> {
    let mut v: Vec<Meta> = fs::read_dir(dir(b))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| fs::read_to_string(e.path().join("meta.json")).ok().and_then(|t| serde_json::from_str(&t).ok()))
        .collect();
    v.sort_by_key(|m| std::cmp::Reverse(m.t));
    v
}

/// What changed since a snapshot: (added, changed, gone) relative paths.
pub fn diff(b: &Brain, name: &str) -> Result<(Vec<String>, Vec<String>, Vec<String>), String> {
    let base = dir(b).join(name).join("files");
    if !base.exists() {
        return Err(format!("no snapshot {name}"));
    }
    let mut then = vec![];
    memories(&base, &base, &mut then);
    let mut now = vec![];
    memories(&b.root, &b.root, &mut now);
    let then_m: BTreeMap<&String, ()> = then.iter().map(|f| (f, ())).collect();
    let added = now.iter().filter(|f| !then_m.contains_key(f)).cloned().collect();
    let gone = then.iter().filter(|f| !now.contains(f)).cloned().collect();
    let changed = now.iter().filter(|f| then_m.contains_key(f) && fs::read(b.root.join(f)).ok() != fs::read(base.join(f)).ok()).cloned().collect();
    Ok((added, changed, gone))
}

/// Put the brain back as it was. Changed and added files go to the trash first (undoable).
pub fn rollback(b: &mut Brain, name: &str) -> Result<String, String> {
    let (added, changed, gone) = diff(b, name)?;
    let base = dir(b).join(name).join("files");
    let trash = b.root.join(".pirot/trash");
    fs::create_dir_all(&trash).map_err(|e| e.to_string())?;
    let ts = crate::activity::now_ms() / 1000;
    for f in added.iter().chain(&changed) {
        fs::rename(b.root.join(f), trash.join(format!("{ts}-{}", f.replace('/', "__")))).map_err(|e| e.to_string())?;
    }
    for f in changed.iter().chain(&gone) {
        let to = b.root.join(f);
        fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::copy(base.join(f), &to).map_err(|e| e.to_string())?;
    }
    b.reload(true);
    crate::activity::log(&b.root, "you", "rollback", name, &[], 0);
    Ok(format!("rolled back to {name}: {} restored, {} new note(s) moved to the trash, {} brought back. The replaced versions are in the trash.", changed.len(), added.len(), gone.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_restores_and_keeps_what_it_replaced() {
        let dir = std::env::temp_dir().join(format!("pirot-snap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Sources/x")).unwrap();
        fs::write(dir.join("A.md"), "# A\n\none\n").unwrap();
        fs::write(dir.join("B.md"), "# B\n\nkeep\n").unwrap();
        fs::write(dir.join("Sources/x/f.md"), "# F\n").unwrap();
        let mut b = Brain::open(&dir).unwrap();
        let m = take(&b, "test").unwrap();
        assert_eq!(m.files, 2, "linked folders are not snapshotted");
        fs::write(dir.join("A.md"), "# A\n\ntwo\n").unwrap();
        fs::write(dir.join("C.md"), "# C\n\nnew\n").unwrap();
        fs::remove_file(dir.join("B.md")).unwrap();
        b.reload(true);
        let (a, c, g) = diff(&b, &m.name).unwrap();
        assert_eq!((a, c, g), (vec!["C.md".to_string()], vec!["A.md".to_string()], vec!["B.md".to_string()]));
        rollback(&mut b, &m.name).unwrap();
        assert_eq!(fs::read_to_string(dir.join("A.md")).unwrap(), "# A\n\none\n");
        assert!(dir.join("B.md").exists() && !dir.join("C.md").exists());
        let trashed: Vec<String> = fs::read_dir(dir.join(".pirot/trash")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert_eq!(trashed.len(), 2, "{trashed:?}");
        let _ = fs::remove_dir_all(dir);
    }
}
