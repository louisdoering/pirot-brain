//! Review inbox: memories an AI wrote that a person should see before they count.
//!
//! Every AI write goes through `save`: the gate checks it, and then it is either written straight
//! into the brain (clean, confident, trusted) or parked as a proposal in `.pirot/inbox/`. Hidden
//! folders are not indexed, so proposals are not searchable until accepted. Nothing is ever
//! deleted: discarded proposals move to `.pirot/inbox/discarded/`, accepted ones to `done/`.

use crate::brain::Brain;
use crate::config::Config;
use crate::gate::{self, Report};
use crate::schema::{self, Draft};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Proposal {
    pub pid: String,
    pub created: u64,
    /// "new" | "append" | "fix" (replace text in a note, from Pirot's heal) | "merge" (mark a duplicate replaced)
    pub mode: String,
    /// For appends: title of the note it goes into.
    pub target: String,
    pub draft: Draft,
    pub report: Report,
}

fn dir(vault: &Path) -> PathBuf {
    vault.join(".pirot/inbox")
}

fn path(vault: &Path, pid: &str) -> Result<PathBuf, String> {
    if pid.is_empty() || !pid.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("unknown proposal".into());
    }
    Ok(dir(vault).join(format!("{pid}.json")))
}

pub fn list(vault: &Path) -> Vec<Proposal> {
    let mut v: Vec<Proposal> = fs::read_dir(dir(vault))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_str(&fs::read_to_string(e.path()).ok()?).ok())
        .collect();
    v.sort_by_key(|p| std::cmp::Reverse(p.created));
    v
}

pub fn count(vault: &Path) -> usize {
    fs::read_dir(dir(vault)).map(|r| r.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).count()).unwrap_or(0)
}

pub fn park(vault: &Path, p: &Proposal) -> Result<(), String> {
    fs::create_dir_all(dir(vault)).map_err(|e| e.to_string())?;
    crate::text::write_atomic(&path(vault, &p.pid)?, serde_json::to_string_pretty(p).unwrap()).map_err(|e| e.to_string())
}

/// Move a proposal file into a subfolder (done / discarded): kept, never deleted.
fn file_away(vault: &Path, pid: &str, sub: &str) -> Result<(), String> {
    let from = path(vault, pid)?;
    let to = dir(vault).join(sub);
    fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    fs::rename(&from, to.join(format!("{pid}.json"))).map_err(|e| e.to_string())
}

pub fn new_pid() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    format!("p{}", crate::text::base36(crate::activity::now_ms() * 64 + (n % 64) + std::process::id() as u64 % 7, 9))
}

/// Add `superseded_by` to the frontmatter of a replaced note (it is kept, only marked).
fn mark_superseded(p: &Path, by_title: &str, date: &str) -> Result<(), String> {
    let raw = fs::read_to_string(&p).map_err(|e| e.to_string())?;
    let line = format!("superseded_by: \"[[{}]]\"\nvalid_until: {date}\n", by_title.replace('"', "'"));
    let out = match raw.strip_prefix("---\n") {
        Some(rest) if rest.contains("\n---") => {
            let rest: String = rest.lines().filter(|l| !l.starts_with("superseded_by:") && !l.starts_with("valid_until:")).collect::<Vec<_>>().join("\n");
            format!("---\n{line}{rest}\n")
        }
        _ => format!("---\n{line}---\n{raw}"),
    };
    crate::text::write_atomic(&p, out).map_err(|e| e.to_string())
}

/// Write an accepted memory into the brain. Returns the note id.
fn commit(b: &mut Brain, p: &Proposal) -> Result<String, String> {
    let d = &p.draft;
    if p.mode == "fix" || p.mode == "merge" {
        let i = b.resolve_exact(&p.target).ok_or_else(|| format!("[[{}]] no longer exists", p.target))?;
        let id = b.notes[i].id.clone();
        if p.mode == "fix" {
            let (from, to) = (d.extra.get("from").cloned().unwrap_or_default(), d.extra.get("to").cloned().unwrap_or_default());
            let rel = b.notes[i].rel.clone();
            let f = b.root.join(&rel);
            let raw = fs::read_to_string(&f).map_err(|e| e.to_string())?;
            if from.is_empty() || !raw.contains(&from) {
                return Err(format!("{} changed since; this fix no longer applies.", p.target));
            }
            crate::health::backup_note(&b.root, &rel)?;
            crate::text::write_atomic(&f, raw.replace(&from, &to)).map_err(|e| e.to_string())?;
        } else {
            for s in &d.supersedes {
                let j = b.resolve_exact(s).ok_or_else(|| format!("[[{s}]] no longer exists"))?;
                let rel = b.notes[j].rel.clone();
                crate::health::backup_note(&b.root, &rel)?;
                mark_superseded(&b.root.join(&rel), &p.target, &schema::today())?;
            }
        }
        b.reload(true);
        return Ok(id);
    }
    if p.mode == "append" {
        let i = b.resolve_exact(&p.target).ok_or_else(|| format!("[[{}]] no longer exists", p.target))?;
        let title = b.notes[i].title.clone();
        let who = if d.origin.by.is_empty() { String::new() } else { format!("by {} · ", d.origin.by) };
        let text = format!("{}\n<!-- {who}{} · confidence {:.2} -->", d.body.trim(), d.origin.date, d.confidence);
        return b.write(&title, &text, "append", &[], "");
    }
    // paths, not indices: creating the new note re-sorts the list
    let olds: Vec<PathBuf> = d.supersedes.iter().filter_map(|s| b.resolve_exact(s)).map(|i| b.path_of(i)).collect();
    let id = b.create(&d.title, &d.render())?;
    for o in olds {
        mark_superseded(&o, &d.title, &d.valid_from)?;
    }
    b.reload(true);
    Ok(id)
}

/// What the AI asked for.
pub enum Write {
    New(Draft),
    Append { target: String, draft: Draft },
}

/// The single entry point for AI writes. Ok(text for the AI) whether saved or parked;
/// Err(text) when the gate refused it.
pub fn save(b: &mut Brain, cfg: &Config, w: Write) -> Result<String, String> {
    let today = schema::today();
    let (mode, target, mut d, report) = match w {
        Write::New(mut d) => {
            d.complete(&today);
            let r = gate::check_new(b, &d);
            ("new", String::new(), d, r)
        }
        Write::Append { target, mut draft } => {
            draft.complete(&today);
            let Some(i) = b.resolve_exact(&target) else {
                return Err(format!("not saved: no note called [[{target}]]. Create it as a new note (give type, summary, tags)."));
            };
            let r = gate::check_append(b, i, &draft.body, draft.untrusted);
            let t = b.notes[i].title.clone();
            draft.title = t.clone();
            ("append", t, draft, r)
        }
    };
    if !report.ok() {
        return Err(gate::explain(&report));
    }
    d.body = d.body.trim().to_string();
    if !report.conflicts.is_empty() {
        d.certainty = "conflicting".into();
    }
    let mut p = Proposal { pid: new_pid(), created: crate::activity::now_ms(), mode: mode.into(), target, draft: d, report };
    // a maintenance run sets PIROT_REVIEW=all: everything it writes waits for the user (only ever stricter)
    let mode = if std::env::var("PIROT_REVIEW").is_ok_and(|v| v == "all") { "all" } else { cfg.review.as_str() };
    let auto = match mode {
        "off" => true,
        "all" => false,
        _ => p.report.flags.is_empty() && !p.draft.untrusted && p.draft.confidence >= cfg.auto_accept,
    };
    if auto {
        let id = commit(b, &p)?;
        let i = b.by_id[&id];
        let n = &b.notes[i];
        let mut s = format!("ok {id} {} ~{}t", n.title, n.tokens);
        if mode == "new" {
            s.push_str(&format!(" · {} · confidence {:.2}", p.draft.kind, p.draft.confidence));
        }
        let sug = b.suggest(i);
        if !sug.is_empty() {
            s.push_str(&format!("\nunlinked mentions: {}", sug.iter().map(|&j| format!("[[{}]]", b.notes[j].title)).collect::<Vec<_>>().join(" ")));
        }
        return Ok(s);
    }
    if p.report.flags.is_empty() {
        p.report.flags.push(if p.draft.confidence < cfg.auto_accept {
            format!("confidence {:.0}% is below {:.0}%, the level for saving without review.", p.draft.confidence * 100.0, cfg.auto_accept * 100.0)
        } else {
            "review is set to check every AI write.".into()
        });
    }
    park(&b.root, &p)?;
    Ok(format!(
        "proposed {}: {} — waiting for review in Pirot, not searchable until accepted.\nwhy: {}",
        p.pid,
        p.draft.title,
        p.report.flags.join(" ")
    ))
}

/// A person's edits when accepting.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Edit {
    pub title: Option<String>,
    pub summary: Option<String>,
    pub body: Option<String>,
    pub kind: Option<String>,
    pub tags: Option<Vec<String>>,
    /// Accept it as the replacement of these notes (they are kept and marked).
    pub supersedes: Option<Vec<String>>,
}

pub fn accept(b: &mut Brain, pid: &str, e: Edit) -> Result<String, String> {
    let raw = fs::read_to_string(path(&b.root, pid)?).map_err(|_| "This proposal was already handled.".to_string())?;
    let mut p: Proposal = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if let Some(t) = e.title.filter(|t| !t.trim().is_empty()) {
        p.draft.title = t.trim().into();
    }
    if let Some(s) = e.summary {
        p.draft.summary = s.trim().into();
    }
    if let Some(x) = e.body.filter(|x| !x.trim().is_empty()) {
        p.draft.body = x.trim().into();
    }
    if let Some(k) = e.kind.filter(|k| !k.is_empty()) {
        p.draft.kind = k;
    }
    if let Some(t) = e.tags {
        p.draft.tags = t;
    }
    if let Some(s) = e.supersedes {
        for x in s {
            if !p.draft.supersedes.contains(&x) {
                p.draft.supersedes.push(x);
            }
        }
    }
    if p.mode == "fix" || p.mode == "merge" {
        let id = commit(b, &p)?;
        file_away(&b.root, pid, "done")?;
        return Ok(id);
    }
    // a person accepted it: their confirmation is worth more than the writer's guess
    p.draft.confidence = p.draft.confidence.max(0.9);
    p.draft.certainty = "confirmed".into();
    p.draft.complete(&schema::today());
    // the brain may have changed since: check the hard rules again (flags no longer matter)
    let r = if p.mode == "append" {
        match b.resolve_exact(&p.target) {
            Some(i) => gate::check_append(b, i, &p.draft.body, p.draft.untrusted),
            None => return Err(format!("[[{}]] no longer exists.", p.target)),
        }
    } else {
        gate::check_new(b, &p.draft)
    };
    if !r.ok() {
        return Err(r.errors.join(" "));
    }
    let id = commit(b, &p)?;
    file_away(&b.root, pid, "done")?;
    Ok(id)
}

pub fn discard(vault: &Path, pid: &str) -> Result<(), String> {
    file_away(vault, pid, "discarded")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Origin;

    fn setup() -> (Brain, Config, PathBuf) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("pirot-inbox-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Storage.md"), "# Storage\n\nWe keep notes as Markdown files on disk.\n").unwrap();
        (Brain::open(&dir).unwrap(), Config::default(), dir)
    }

    fn d(conf: f32) -> Draft {
        Draft {
            title: "Index format".into(),
            body: "The search index is rebuilt from the Markdown files, which stay the source of truth. See [[Storage]].".into(),
            kind: "decision".into(),
            summary: "Markdown files are the truth; the index is derived from them.".into(),
            tags: vec!["storage".into()],
            confidence: conf,
            origin: Origin { by: "claude-code".into(), ..Default::default() },
            ..Default::default()
        }
    }

    #[test]
    fn confident_clean_writes_go_in_others_wait() {
        let (mut b, cfg, dir) = setup();
        let out = save(&mut b, &cfg, Write::New(d(0.9))).unwrap();
        assert!(out.starts_with("ok "), "{out}");
        let n = &b.notes[b.resolve_exact("Index format").unwrap()];
        assert_eq!(n.meta.get("type").map(String::as_str), Some("decision"));
        assert_eq!(n.by, "claude-code");
        let mut low = d(0.5);
        low.title = "Index location".into();
        low.body = "The index lives in memory and is rebuilt at start in a few milliseconds.".into();
        let out = save(&mut b, &cfg, Write::New(low)).unwrap();
        assert!(out.starts_with("proposed "), "{out}");
        assert_eq!(count(&dir), 1);
        assert!(b.resolve_exact("Index location").is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn accept_and_discard_keep_files() {
        let (mut b, cfg, dir) = setup();
        save(&mut b, &cfg, Write::New(d(0.4))).unwrap();
        let pid = list(&dir)[0].pid.clone();
        let id = accept(&mut b, &pid, Edit { summary: Some("Edited by a person.".into()), ..Default::default() }).unwrap();
        let n = &b.notes[b.by_id[&id]];
        assert_eq!(n.summary, "Edited by a person.");
        assert_eq!(n.meta.get("confidence").map(String::as_str), Some("0.90"));
        assert!(dir.join(".pirot/inbox/done").join(format!("{pid}.json")).exists());
        let mut x = d(0.4);
        x.title = "Something else".into();
        x.body = "A different thought about caching search results between calls.".into();
        save(&mut b, &cfg, Write::New(x)).unwrap();
        let pid = list(&dir)[0].pid.clone();
        discard(&dir, &pid).unwrap();
        assert_eq!(count(&dir), 0);
        assert!(dir.join(".pirot/inbox/discarded").join(format!("{pid}.json")).exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn replacing_a_note_keeps_it_and_marks_it() {
        let (mut b, cfg, dir) = setup();
        let mut n = d(0.95);
        n.title = "Storage format".into();
        n.kind = "fact".into();
        n.body = "Notes are Markdown files; attachments live next to them in a folder per note.".into();
        n.supersedes = vec!["Storage".into()];
        save(&mut b, &cfg, Write::New(n)).unwrap();
        let old = &b.notes[b.resolve_exact("Storage").unwrap()];
        assert_eq!(old.meta.get("superseded_by").map(String::as_str), Some("[[Storage format]]"));
        assert!(old.body.contains("Markdown files on disk"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn refused_writes_say_why() {
        let (mut b, cfg, dir) = setup();
        let mut bad = d(0.9);
        bad.kind = "thought".into();
        let e = save(&mut b, &cfg, Write::New(bad)).unwrap_err();
        assert!(e.starts_with("not saved") && e.contains("fact, decision"), "{e}");
        let _ = fs::remove_dir_all(dir);
    }
}
