//! Health: find what is wrong with the brain, say it in a stable, machine-readable way, and fix
//! what is safe to fix without asking.
//!
//! Every problem has a code (LINK_BROKEN, CONFIG_DRIFT …), a severity, the notes it touches, a
//! one-sentence cause, a heal class and a plan:
//!   auto      safe and mechanical, `pirot heal` does it (always with a backup, never deletes)
//!   proposal  a change to content, goes to the review inbox with a diff
//!   decision  only a person can decide (contradictions, merges that lose text)
//! The write gate uses the same codes, so an AI that got a refused write can look the code up.

use crate::brain::Brain;
use crate::config::Config;
use crate::text::tokenize;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Serialize, Clone, Debug)]
pub struct Issue {
    pub code: &'static str,
    /// error | warn | info
    pub severity: &'static str,
    /// note ids, file paths or tool names
    pub items: Vec<String>,
    pub cause: String,
    /// auto | proposal | decision
    pub heal: &'static str,
    pub plan: Vec<String>,
}

/// (code, what it means, how to get it right) — for `pirot heal --explain`.
pub const CODES: &[(&str, &str, &str)] = &[
    ("LINK_BROKEN", "A [[link]] points to a note that does not exist.", "Link an existing title (pirot search \"words\" finds it), or save the missing note first. Example: [[Deploy via CI]], not [[deploy-ci]]."),
    ("SCHEMA_MISSING_FIELD", "A note an AI wrote lacks a required field (type, summary, tags, or a type-specific one like a lesson's rule).", "Write it again with every field: pirot save \"Title\" \"text\" --type fact -s \"One sentence.\" -t tag1,tag2. Lessons also need -f rule=\"…\" -f applies_to=\"…\"."),
    ("SCHEMA_INVALID", "A field has a value that is not allowed (unknown type, bad date, status not in the list).", "Use the values the error lists. Dates are YYYY-MM-DD. Types: fact, decision, entity, problem, lesson, source, overview, term, open."),
    ("SCHEMA_DERIVED", "A field Pirot can compute itself is missing (certainty from confidence).", "Nothing to do: pirot heal fills it in, with a backup."),
    ("TOO_LONG", "The note is longer than its type allows.", "Split it into notes that each state one thing and link them with [[…]]."),
    ("DUPLICATE", "Two notes say the same thing.", "Keep one. Append what is new to it, or save the new one with --supersedes \"Old title\"."),
    ("TITLE_TAKEN", "A note with this title already exists.", "Append to it (pirot save \"Title\" \"more\"), or replace it: new title plus --supersedes \"Title\"."),
    ("CONTRADICTION", "A new fact may contradict a saved one.", "If it replaces the old one, save with --supersedes. If both hold, say in the text how they differ. The user decides in Review."),
    ("UNTRUSTED_BLOCKED", "Text from outside (web, PDF, mail) tried to replace or extend a trusted note.", "Save it as its own note with --type source --untrusted. A person can promote it later."),
    ("SUPERSEDES_UNKNOWN", "--supersedes names a note that does not exist.", "Use the exact title of the note you replace (pirot search finds it)."),
    ("CONFIG_DRIFT", "An AI tool's connection to Pirot is missing or outdated (MCP entry, instruction block, start hook, pirot command).", "Nothing to do: pirot heal (or pirot connect) restores it, with backups."),
    ("FILE_UNREADABLE", "A file in the brain can't be read as text.", "Open it in an editor and save it as UTF-8, or move it out of the brain folder."),
    ("INBOX_BROKEN", "A proposal in the review inbox can't be read.", "Nothing to do: pirot heal moves it to .pirot/inbox/broken."),
    ("REVIEW_WAITING", "Proposals have waited in Review for days.", "Ask the user to look at Review in the app."),
    ("TERM_NO_DEFINITION", "A term has no definition (summary).", "Give it a one- or two-sentence summary that defines it."),
    ("OPEN_NO_PROJECT", "An open item has no project.", "Save it again with the project it belongs to."),
    ("LESSON_NO_SCOPE", "A lesson has no applies_to, so it is never shown.", "Add -f applies_to=\"project, technology or kind of task\"."),
    ("INDEX_STALE", "A file under .pirot/index can't be read. Everything there is derived from the notes.", "Nothing to do: pirot heal sets it aside and rebuilds it."),
    ("PACK_STALE", "An answer pack was built on notes that changed since.", "Nothing to do: it rebuilds on its next use, or pirot heal rebuilds it now."),
    ("SUPERSEDED_LINKED", "A note still links to a note that was replaced.", "Point the link at the replacement."),
];

pub fn explain(code: &str) -> Option<String> {
    let c = code.trim().to_uppercase();
    CODES.iter().find(|x| x.0 == c).map(|(k, what, fix)| format!("{k}\nwhat: {what}\nfix:  {fix}"))
}

/// The code for a write-gate message (they are written for people; this maps them for machines).
pub fn code_of(msg: &str) -> &'static str {
    let m = msg.to_lowercase();
    if m.contains("does not exist") && m.contains("[[") && m.contains("links to") {
        "LINK_BROKEN"
    } else if m.contains("untrusted") {
        "UNTRUSTED_BLOCKED"
    } else if m.starts_with("supersedes") {
        "SUPERSEDES_UNKNOWN"
    } else if m.contains("already exists") {
        "TITLE_TAKEN"
    } else if m.contains("already saved") || m.contains("already in") || m.contains("already says") {
        "DUPLICATE"
    } else if m.contains("split it") || m.contains("too much") {
        "TOO_LONG"
    } else if m.contains("missing") || m.contains("needs the field") || m.contains("is empty") {
        "SCHEMA_MISSING_FIELD"
    } else {
        "SCHEMA_INVALID"
    }
}

/// "1 note" / "3 notes"
fn n_of(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn issue(code: &'static str, severity: &'static str, heal: &'static str, items: Vec<String>, cause: String, plan: Vec<String>) -> Issue {
    Issue { code, severity, items, cause, heal, plan }
}

/// Every problem, most severe first. Fast: no AI, no network, a few ms for thousands of notes.
pub fn check(b: &Brain, cfg: &Config) -> Vec<Issue> {
    let mut v = vec![];
    let title = |i: usize| b.notes[i].title.clone();

    // --- AI connection
    let d = crate::shell::drift(&b.root, cfg);
    if !d.is_empty() {
        v.push(issue("CONFIG_DRIFT", "warn", "auto", d.clone(), format!("{} of the AI connection {} missing or outdated.", n_of(d.len(), "part", "parts"), if d.len() == 1 { "is" } else { "are" }), vec!["run pirot heal (it re-runs the connection with backups)".into()]));
    }

    // --- files the index could not read
    let mut unreadable = vec![];
    walk_md(&b.root, &b.root, &mut |rel| {
        if !b.notes.iter().any(|n| n.rel == rel) {
            unreadable.push(rel.to_string());
        }
    });
    if !unreadable.is_empty() {
        v.push(issue("FILE_UNREADABLE", "error", "decision", unreadable.clone(), format!("{} not valid UTF-8 text.", n_of(unreadable.len(), "file is", "files are")), unreadable.iter().map(|r| format!("open {r} and save it as UTF-8")).collect()));
    }

    // --- broken links
    let mut by_note: HashMap<usize, Vec<String>> = HashMap::new();
    for (i, t) in &b.broken {
        by_note.entry(*i).or_default().push(t.clone());
    }
    if !by_note.is_empty() {
        let mut items: Vec<String> = by_note.keys().map(|&i| b.notes[i].id.clone()).collect();
        items.sort();
        let n: usize = by_note.values().map(Vec::len).sum();
        let plan = by_note.iter().take(8).map(|(i, ts)| format!("{}: {}", title(*i), ts.iter().map(|t| format!("[[{t}]]")).collect::<Vec<_>>().join(", "))).collect();
        v.push(issue("LINK_BROKEN", "warn", "proposal", items, format!("{} to notes that don't exist.", n_of(n, "link points", "links point")), plan));
    }

    // --- schema
    let mut missing = vec![];
    let mut invalid = vec![];
    let mut derived = vec![];
    let mut terms = vec![];
    let mut opens = vec![];
    let mut lessons = vec![];
    for (i, n) in b.notes.iter().enumerate() {
        if n.src || !n.md {
            continue;
        }
        let Some(t) = n.meta.get("type") else { continue };
        if crate::schema::limit_of(t).is_none() {
            invalid.push((i, format!("type \"{t}\"")));
            continue;
        }
        let by_ai = !n.by.is_empty();
        let mut lack: Vec<&str> = vec![];
        if by_ai && n.meta.get("summary").is_none_or(|s| s.is_empty()) {
            lack.push("summary");
        }
        if by_ai && n.tags.is_empty() {
            lack.push("tags");
        }
        for (_, f, _, _) in crate::schema::FIELDS.iter().filter(|x| x.0 == t && x.2) {
            if !n.meta.contains_key(*f) {
                lack.push(f);
            }
        }
        if !lack.is_empty() {
            missing.push((i, lack.join(", ")));
        }
        if n.meta.contains_key("confidence") && !n.meta.contains_key("certainty") {
            derived.push(i);
        }
        match t.as_str() {
            "term" if n.summary.is_empty() => terms.push(i),
            "open" if n.meta.get("project").is_none_or(|p| p.is_empty()) => opens.push(i),
            "lesson" if !n.meta.contains_key("applies_to") => lessons.push(i),
            _ => {}
        }
    }
    let ids = |v: &[(usize, String)]| v.iter().map(|(i, _)| b.notes[*i].id.clone()).collect::<Vec<_>>();
    if !missing.is_empty() {
        v.push(issue("SCHEMA_MISSING_FIELD", "warn", "proposal", ids(&missing), format!("{} required fields.", n_of(missing.len(), "note lacks", "notes lack")), missing.iter().take(8).map(|(i, f)| format!("{}: add {f}", title(*i))).collect()));
    }
    if !invalid.is_empty() {
        v.push(issue("SCHEMA_INVALID", "warn", "proposal", ids(&invalid), format!("{} a type Pirot doesn't know.", n_of(invalid.len(), "note uses", "notes use")), invalid.iter().take(8).map(|(i, f)| format!("{}: {f} is not one of {}", title(*i), crate::schema::type_list())).collect()));
    }
    if !derived.is_empty() {
        v.push(issue("SCHEMA_DERIVED", "info", "auto", derived.iter().map(|&i| b.notes[i].id.clone()).collect(), format!("{} a confidence but no certainty label.", n_of(derived.len(), "note has", "notes have")), vec!["pirot heal adds certainty from confidence (backup first)".into()]));
    }
    for (code, list, what) in [("TERM_NO_DEFINITION", &terms, "term(s) without a definition"), ("OPEN_NO_PROJECT", &opens, "open item(s) without a project"), ("LESSON_NO_SCOPE", &lessons, "lesson(s) without applies_to")] {
        if !list.is_empty() {
            v.push(issue(code, "info", "proposal", list.iter().map(|&i| b.notes[i].id.clone()).collect(), format!("{} {what}.", list.len()), list.iter().take(8).map(|&i| title(i)).collect()));
        }
    }

    // --- duplicates: same words in the same order
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut dups = vec![];
    for (i, n) in b.notes.iter().enumerate() {
        if n.src || !n.md || n.meta.contains_key("superseded_by") {
            continue;
        }
        let k = tokenize(crate::brain::strip_title(&n.body)).join(" ");
        if k.split(' ').count() < 6 {
            continue;
        }
        if let Some(&j) = seen.get(&k) {
            dups.push((j, i));
        } else {
            seen.insert(k, i);
        }
    }
    if !dups.is_empty() {
        v.push(issue(
            "DUPLICATE",
            "warn",
            "proposal",
            dups.iter().flat_map(|(a, c)| [b.notes[*a].id.clone(), b.notes[*c].id.clone()]).collect(),
            format!("{} the same text.", n_of(dups.len(), "pair of notes has", "pairs of notes have")),
            dups.iter().take(8).map(|(a, c)| format!("{} = {}", title(*a), title(*c))).collect(),
        ));
    }

    // --- links that still go to a replaced note
    let mut old_links = vec![];
    for (i, outs) in b.out.iter().enumerate() {
        for &j in outs {
            if b.notes[j].meta.contains_key("superseded_by") && !b.notes[i].meta.contains_key("superseded_by") && !b.notes[i].meta.get("supersedes").is_some_and(|s| s.contains(&b.notes[j].title)) {
                old_links.push((i, j));
            }
        }
    }
    if !old_links.is_empty() {
        v.push(issue(
            "SUPERSEDED_LINKED",
            "info",
            "proposal",
            old_links.iter().map(|(i, _)| b.notes[*i].id.clone()).collect(),
            format!("{} to notes that were replaced.", n_of(old_links.len(), "link points", "links point")),
            old_links.iter().take(8).map(|(i, j)| format!("{} → {} (now {})", title(*i), title(*j), b.notes[*j].meta["superseded_by"])).collect(),
        ));
    }

    // --- derived index files (all rebuildable from the notes)
    let mut idx = vec![];
    for f in ["islands.json", "misses.json", "vectors.json"] {
        let p = b.root.join(".pirot/index").join(f);
        if p.exists() && fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_none() {
            idx.push(format!(".pirot/index/{f}"));
        }
    }
    if !idx.is_empty() {
        v.push(issue("INDEX_STALE", "warn", "auto", idx.clone(), format!("{} unreadable.", n_of(idx.len(), "index file is", "index files are")), vec!["pirot heal sets it aside and rebuilds it from the notes".into()]));
    }

    // --- answer packs whose notes changed
    let st = crate::packs::stale(b);
    if !st.is_empty() {
        v.push(issue("PACK_STALE", "info", "auto", st.clone(), format!("{} built on notes that changed since.", n_of(st.len(), "answer pack was", "answer packs were")), vec!["pirot heal rebuilds them (they also rebuild on their next use)".into()]));
    }

    // --- review inbox
    let dir = b.root.join(".pirot/inbox");
    let mut broken = vec![];
    let mut old = 0;
    for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        match fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            None => broken.push(p.file_name().unwrap().to_string_lossy().to_string()),
            Some(j) => {
                if crate::activity::now_ms().saturating_sub(j["created"].as_u64().unwrap_or(0)) > 5 * 86_400_000 {
                    old += 1;
                }
            }
        }
    }
    if !broken.is_empty() {
        v.push(issue("INBOX_BROKEN", "warn", "auto", broken.clone(), format!("{} can't be read.", n_of(broken.len(), "proposal file", "proposal files")), vec!["pirot heal moves them to .pirot/inbox/broken".into()]));
    }
    if old > 0 {
        v.push(issue("REVIEW_WAITING", "info", "decision", vec![], format!("{} waited in Review for more than 5 days.", n_of(old, "proposal has", "proposals have")), vec!["open Review in the app".into()]));
    }

    let rank = |s: &str| match s {
        "error" => 0,
        "warn" => 1,
        _ => 2,
    };
    v.sort_by_key(|i| rank(i.severity));
    v
}

fn walk_md(root: &Path, dir: &Path, f: &mut dyn FnMut(&str)) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            walk_md(root, &p, f);
        } else if name.ends_with(".md") {
            let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            f(&rel);
        }
    }
}

/// 0–100. Note problems count relative to the brain's size (5 broken links in 1 000 notes is
/// fine, in 10 notes it isn't); a broken AI connection costs a fixed 10, unreadable files 15.
pub fn score(b: &Brain, issues: &[Issue]) -> u32 {
    let n = b.notes.iter().filter(|n| !n.src).count().max(1) as f32;
    let mut fixed = 0.0;
    let mut per_note = 0.0;
    for i in issues {
        match (i.code, i.severity) {
            ("CONFIG_DRIFT", _) => fixed += 10.0,
            ("FILE_UNREADABLE", _) => fixed += 15.0,
            ("REVIEW_WAITING", _) => fixed += 3.0,
            (_, "warn") => per_note += i.items.len().max(1) as f32,
            (_, "error") => per_note += 2.0 * i.items.len().max(1) as f32,
            _ => per_note += 0.2 * i.items.len().max(1) as f32,
        }
    }
    (100.0 - fixed - (per_note / n * 100.0).min(60.0)).clamp(0.0, 100.0).round() as u32
}

/// Log a repair to `.pirot/heal.jsonl`.
fn log(vault: &Path, code: &str, result: &str, backup: &str) {
    use std::io::Write;
    let _ = fs::create_dir_all(vault.join(".pirot"));
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(vault.join(".pirot/heal.jsonl")) {
        let _ = writeln!(f, "{}", json!({"t": crate::activity::now_ms(), "code": code, "result": result, "backup": backup}));
    }
}

/// Copy a file into `.pirot/backups/notes/` before touching it. Returns the backup's path.
pub fn backup_note(vault: &Path, rel: &str) -> Result<String, String> {
    let dir = vault.join(".pirot/backups/notes");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let name = format!("{}-{}-{}", crate::activity::now_ms(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 1000, rel.replace('/', "__"));
    fs::copy(vault.join(rel), dir.join(&name)).map_err(|e| e.to_string())?;
    Ok(format!(".pirot/backups/notes/{name}"))
}

/// Heal class 1 (auto). Returns one line per repair. Content is never removed.
pub fn heal(b: &mut Brain, cfg: &Config, plan_only: bool) -> Vec<String> {
    let issues = check(b, cfg);
    let mut out = vec![];
    for i in issues.iter().filter(|i| i.heal == "auto") {
        if plan_only {
            out.push(format!("would fix {}: {}", i.code, i.cause));
            continue;
        }
        match i.code {
            "CONFIG_DRIFT" => {
                let mut l = crate::clients::auto(&b.root, cfg);
                l.extend(crate::shell::sync(&b.root, cfg));
                let left = crate::shell::drift(&b.root, cfg);
                let r = if left.is_empty() { "fixed".to_string() } else { format!("still: {}", left.join("; ")) };
                log(&b.root, i.code, &r, ".pirot/backups");
                out.push(format!("{}: {r}", i.code));
            }
            "SCHEMA_DERIVED" => {
                let mut n = 0;
                for id in &i.items {
                    let Some(&k) = b.by_id.get(id) else { continue };
                    let note = &b.notes[k];
                    let conf: f32 = note.meta.get("confidence").and_then(|c| c.parse().ok()).unwrap_or(0.0);
                    let label = crate::schema::certainty_of(conf, false, 0);
                    let rel = note.rel.clone();
                    let Ok(bk) = backup_note(&b.root, &rel) else { continue };
                    let p = b.root.join(&rel);
                    let Ok(raw) = fs::read_to_string(&p) else { continue };
                    if let Some(rest) = raw.strip_prefix("---\n") {
                        if fs::write(&p, format!("---\ncertainty: {label}\n{rest}")).is_ok() {
                            n += 1;
                            log(&b.root, i.code, &format!("{rel}: certainty {label}"), &bk);
                        }
                    }
                }
                b.reload(true);
                out.push(format!("{}: added certainty to {n} note(s)", i.code));
            }
            "INDEX_STALE" => {
                for f in &i.items {
                    let p = b.root.join(f);
                    let _ = fs::rename(&p, p.with_extension("json.broken"));
                }
                let _ = crate::index::islands(b);
                log(&b.root, i.code, &format!("rebuilt {}", i.items.join(", ")), ".json.broken");
                out.push(format!("{}: rebuilt {}", i.code, i.items.len()));
            }
            "PACK_STALE" => {
                let n = crate::packs::refresh(b);
                log(&b.root, i.code, &format!("rebuilt {n}"), "");
                out.push(format!("{}: rebuilt {n} answer pack(s)", i.code));
            }
            "INBOX_BROKEN" => {
                let dir = b.root.join(".pirot/inbox");
                let _ = fs::create_dir_all(dir.join("broken"));
                for f in &i.items {
                    let _ = fs::rename(dir.join(f), dir.join("broken").join(f));
                }
                log(&b.root, i.code, &format!("moved {} file(s)", i.items.len()), ".pirot/inbox/broken");
                out.push(format!("{}: moved {} unreadable proposal(s) to .pirot/inbox/broken", i.code, i.items.len()));
            }
            _ => {}
        }
    }
    if out.is_empty() {
        out.push("nothing to fix automatically".into());
    }
    let rest: Vec<&Issue> = issues.iter().filter(|i| i.heal != "auto").collect();
    if !rest.is_empty() {
        out.push(format!("left for review or the user: {}", rest.iter().map(|i| i.code).collect::<Vec<_>>().join(", ")));
    }
    out
}

/* ------------------------------------------------------------ heal class 2 and 3 */

fn closest(b: &Brain, broken: &str) -> Option<usize> {
    let f = crate::text::fold(broken);
    let words: Vec<String> = tokenize(broken);
    b.notes.iter().enumerate().filter(|(_, n)| !n.src && !n.meta.contains_key("superseded_by")).map(|(i, n)| {
        let t = crate::text::fold(&n.title);
        let tw: Vec<String> = tokenize(&n.title);
        let shared = words.iter().filter(|w| tw.contains(w)).count() as f32 / words.len().max(tw.len()).max(1) as f32;
        let prefix = t.starts_with(&f) || f.starts_with(&t);
        (i, if prefix { shared.max(0.8) } else { shared })
    }).filter(|x| x.1 >= 0.66).max_by(|a, c| a.1.total_cmp(&c.1)).map(|x| x.0)
}

fn proposal(mode: &str, target: &str, summary: String, extra: &[(&str, String)], supersedes: Vec<String>, why: String) -> crate::inbox::Proposal {
    let mut d = crate::schema::Draft { title: target.into(), summary, kind: "fix".into(), supersedes, confidence: 0.9, ..Default::default() };
    d.origin.by = "pirot".into();
    d.origin.date = crate::schema::today();
    for (k, v) in extra {
        d.extra.insert((*k).into(), v.clone());
    }
    crate::inbox::Proposal { pid: crate::inbox::new_pid(), created: crate::activity::now_ms(), mode: mode.into(), target: target.into(), draft: d, report: crate::gate::Report { flags: vec![why], ..Default::default() } }
}

/// Heal class 2 (content fixes as proposals with a diff) and 3 (decisions: duplicates).
/// Nothing changes until the user accepts in Review. Returns the new proposals' one-liners.
pub fn propose(b: &Brain) -> Vec<String> {
    let pending: Vec<crate::inbox::Proposal> = crate::inbox::list(&b.root);
    let exists = |mode: &str, target: &str, from: &str| pending.iter().any(|p| p.mode == mode && p.target == target && p.draft.extra.get("from").map(String::as_str).unwrap_or("") == from);
    let mut out = vec![];
    let mut add = |p: crate::inbox::Proposal, line: String| {
        if crate::inbox::park(&b.root, &p).is_ok() {
            out.push(line);
        }
    };
    // broken link with one clear match → fix the spelling
    for (i, t) in &b.broken {
        let n = &b.notes[*i];
        if n.src || n.meta.contains_key("superseded_by") {
            continue;
        }
        let Some(j) = closest(b, t) else { continue };
        let raw = fs::read_to_string(b.path_of(*i)).unwrap_or_default();
        let Some(from) = ["", "|"].iter().find_map(|end| raw.find(&format!("[[{t}{end}")).map(|_| format!("[[{t}"))) else { continue };
        let to = format!("[[{}", b.notes[j].title);
        if exists("fix", &n.title, &from) {
            continue;
        }
        add(
            proposal("fix", &n.title, format!("Point the broken link [[{t}]] to [[{}]].", b.notes[j].title), &[("from", from.clone()), ("to", to.clone()), ("code", "LINK_BROKEN".into())], vec![], format!("LINK_BROKEN: [[{t}]] does not exist; [[{}]] is the closest title", b.notes[j].title)),
            format!("fix {}: [[{t}]] → [[{}]]", n.title, b.notes[j].title),
        );
    }
    // links to replaced notes → point them at the replacement
    for (i, outs) in b.out.iter().enumerate() {
        let n = &b.notes[i];
        if n.src || n.meta.contains_key("superseded_by") {
            continue;
        }
        for &j in outs {
            let Some(rep) = b.notes[j].meta.get("superseded_by") else { continue };
            if n.meta.get("supersedes").is_some_and(|s| s.contains(&b.notes[j].title)) {
                continue;
            }
            let new = rep.trim_matches(|c| c == '[' || c == ']' || c == '"').to_string();
            if b.resolve_exact(&new).is_none() {
                continue;
            }
            let from = format!("[[{}", b.notes[j].title);
            if !fs::read_to_string(b.path_of(i)).unwrap_or_default().contains(&from) || exists("fix", &n.title, &from) {
                continue;
            }
            add(
                proposal("fix", &n.title, format!("[[{}]] was replaced by [[{new}]]; point the link there.", b.notes[j].title), &[("from", from), ("to", format!("[[{new}")), ("code", "SUPERSEDED_LINKED".into())], vec![], format!("SUPERSEDED_LINKED: [[{}]] is replaced", b.notes[j].title)),
                format!("fix {}: [[{}]] → [[{new}]]", n.title, b.notes[j].title),
            );
        }
    }
    // duplicates → a decision: keep the older one, mark the newer as replaced
    let cfg = crate::config::Config::load(&b.root);
    for is in check(b, &cfg).into_iter().filter(|i| i.code == "DUPLICATE") {
        for pair in is.items.chunks(2) {
            let (Some(&x), Some(&y)) = (b.by_id.get(&pair[0]), pair.get(1).and_then(|p| b.by_id.get(p))) else { continue };
            let (keep, drop) = if b.notes[x].mtime <= b.notes[y].mtime { (x, y) } else { (y, x) };
            let (kt, dt) = (b.notes[keep].title.clone(), b.notes[drop].title.clone());
            if pending.iter().any(|p| p.mode == "merge" && (p.target == kt || p.target == dt)) {
                continue;
            }
            add(
                proposal("merge", &kt, format!("[[{dt}]] says the same as [[{kt}]]. Keep [[{kt}]] and mark [[{dt}]] as replaced (it stays, marked)."), &[("code", "DUPLICATE".into())], vec![dt.clone()], "DUPLICATE: same text".into()),
                format!("merge: keep {kt}, mark {dt} replaced"),
            );
        }
    }
    out
}

/// `pirot doctor` text for the brain part.
pub fn text(b: &Brain, issues: &[Issue]) -> String {
    let mut s = format!("health {}/100", score(b, issues));
    if issues.is_empty() {
        return s + ", no problems\n";
    }
    s.push('\n');
    for i in issues {
        let mark = match i.severity {
            "error" => "✗",
            "warn" => "!",
            _ => "·",
        };
        s.push_str(&format!("{mark} {:<20}{} [{}]\n", i.code, i.cause, i.heal));
        for p in i.plan.iter().take(3) {
            s.push_str(&format!("  {:<20}{p}\n", ""));
        }
    }
    s.push_str("fix the safe ones: pirot heal · details: pirot heal --explain CODE\n");
    s
}

pub fn json_report(b: &Brain, issues: &[Issue]) -> Value {
    json!({"score": score(b, issues), "issues": issues, "version": 1})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault(files: &[(&str, &str)]) -> std::path::PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("pirot-health-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".pirot/inbox")).unwrap();
        for (f, t) in files {
            fs::write(dir.join(f), t).unwrap();
        }
        dir
    }

    fn cfg() -> Config {
        Config { auto_connect: false, ..Config::default() }
    }

    #[test]
    fn finds_problems_with_stable_codes_and_json() {
        let dir = vault(&[
            ("A.md", "# A\n\nSee [[Nowhere]].\n"),
            ("B.md", "---\ntype: fact\nby: codex\nconfidence: 0.85\n---\n# B\n\nA fact without summary or tags.\n"),
            ("C.md", "---\ntype: lesson\n---\n# C\n\nAlways run the tests before you build the app.\n"),
            ("D.md", "# D\n\nAlways run the tests before you build the app.\n"),
        ]);
        fs::write(dir.join("E.md"), [0xff, 0xfe, 0x00, 0x41]).unwrap();
        fs::write(dir.join(".pirot/inbox/p1.json"), "{not json").unwrap();
        let b = Brain::open(&dir).unwrap();
        let is = check(&b, &cfg());
        let codes: Vec<&str> = is.iter().map(|i| i.code).collect();
        for c in ["FILE_UNREADABLE", "LINK_BROKEN", "SCHEMA_MISSING_FIELD", "SCHEMA_DERIVED", "LESSON_NO_SCOPE", "DUPLICATE", "INBOX_BROKEN"] {
            assert!(codes.contains(&c), "{c} missing in {codes:?}");
        }
        assert_eq!(is[0].severity, "error");
        let j = json_report(&b, &is);
        assert!(j["score"].as_u64().unwrap() < 100);
        assert_eq!(j["issues"][0]["code"], "FILE_UNREADABLE");
        assert!(j["issues"][0]["plan"].is_array());
        for c in &codes {
            assert!(explain(c).is_some(), "no explanation for {c}");
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn heal_fixes_only_safe_things_with_backups() {
        let dir = vault(&[("B.md", "---\ntype: fact\nconfidence: 0.95\n---\n# B\n\nSome fact that is long enough to matter.\n"), ("A.md", "# A\n\n[[Nowhere]]\n")]);
        fs::write(dir.join(".pirot/inbox/p1.json"), "{not json").unwrap();
        let mut b = Brain::open(&dir).unwrap();
        let plan = heal(&mut b, &cfg(), true);
        assert!(plan.iter().any(|l| l.contains("SCHEMA_DERIVED")));
        assert!(fs::read_to_string(dir.join("B.md")).unwrap().find("certainty").is_none(), "plan must not change files");
        let out = heal(&mut b, &cfg(), false);
        assert!(out.iter().any(|l| l.contains("LINK_BROKEN")), "{out:?}");
        let raw = fs::read_to_string(dir.join("B.md")).unwrap();
        assert!(raw.contains("certainty: confirmed") && raw.contains("Some fact"));
        assert!(fs::read_dir(dir.join(".pirot/backups/notes")).unwrap().count() == 1);
        assert!(dir.join(".pirot/inbox/broken/p1.json").exists());
        assert!(fs::read_to_string(dir.join("A.md")).unwrap().contains("[[Nowhere]]"), "content is never changed by heal class 1");
        assert!(fs::read_to_string(dir.join(".pirot/heal.jsonl")).unwrap().lines().count() >= 2);
        assert!(check(&b, &cfg()).iter().all(|i| i.code != "SCHEMA_DERIVED" && i.code != "INBOX_BROKEN"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn content_fixes_are_proposed_and_applied_only_when_accepted() {
        let dir = vault(&[
            ("Deploy via CI.md", "# Deploy via CI\n\nWe deploy with an action.\n"),
            ("Notes.md", "# Notes\n\nSee [[Deploy via ci pipeline]] and [[Old way]].\n"),
            ("Old way.md", "---\nsuperseded_by: \"[[Deploy via CI]]\"\n---\n# Old way\n\nBy hand.\n"),
            ("X.md", "# X\n\nThe very same sentence appears in two notes here.\n"),
            ("Y.md", "# Y\n\nThe very same sentence appears in two notes here.\n"),
        ]);
        let mut b = Brain::open(&dir).unwrap();
        let p = propose(&b);
        assert_eq!(p.len(), 3, "{p:?}");
        assert!(propose(&b).is_empty(), "not proposed twice");
        assert!(fs::read_to_string(dir.join("Notes.md")).unwrap().contains("[[Deploy via ci pipeline]]"), "nothing changes before review");
        for pr in crate::inbox::list(&dir) {
            crate::inbox::accept(&mut b, &pr.pid, Default::default()).unwrap();
        }
        let notes = fs::read_to_string(dir.join("Notes.md")).unwrap();
        assert!(notes.contains("See [[Deploy via CI]] and [[Deploy via CI]]."), "{notes}");
        let y = fs::read_to_string(dir.join("Y.md")).unwrap();
        assert!(y.contains("superseded_by: \"[[X]]\"") && y.contains("The very same sentence"), "{y}");
        assert!(fs::read_dir(dir.join(".pirot/backups/notes")).unwrap().count() >= 3);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn gate_messages_map_to_codes() {
        assert_eq!(code_of("[[X]] links to a note that does not exist."), "LINK_BROKEN");
        assert_eq!(code_of("type is missing. Pick one: fact"), "SCHEMA_MISSING_FIELD");
        assert_eq!(code_of("a note called [[A]] (x) already exists."), "TITLE_TAKEN");
        assert_eq!(code_of("body is ~900 tokens; … Split it into"), "TOO_LONG");
    }
}
