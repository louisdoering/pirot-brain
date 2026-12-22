//! Open items and lessons: the two kinds of knowledge an AI needs at the start of every session.
//!
//! Open items (type `open`): something unresolved, with status open|doing|done|dropped, a priority
//! and an optional due date. Lessons (type `lesson`): a rule learned the hard way, with the
//! situation it applies to. Both are normal notes, written through the write gate, so they are
//! reviewed, linked and versioned like everything else. Only the status of an open item can be
//! changed in place (with a backup), because ticking a box should not need a review.

use crate::brain::{Brain, Note};
use crate::text::{fold, tokenize};
use std::collections::HashSet;
use std::fs;

pub fn project_of(cwd: &std::path::Path) -> String {
    let root = crate::project::root_of(cwd);
    if crate::project::is_project(&root) { root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() } else { "general".into() }
}

fn is(n: &Note, t: &str) -> bool {
    n.meta.get("type").is_some_and(|x| x == t) && !n.meta.contains_key("superseded_by") && !crate::index::private(n)
}

fn status(n: &Note) -> &str {
    n.meta.get("status").map(String::as_str).unwrap_or("open")
}

fn prio(n: &Note) -> u8 {
    match n.meta.get("priority").map(String::as_str) {
        Some("high") => 0,
        Some("low") => 2,
        _ => 1,
    }
}

/// Open items, this project's first, then by priority and due date.
pub fn open_items(b: &Brain, project: &str, all: bool) -> Vec<usize> {
    let mut v: Vec<usize> = (0..b.notes.len()).filter(|&i| is(&b.notes[i], "open") && (all || matches!(status(&b.notes[i]), "open" | "doing"))).collect();
    v.sort_by_key(|&i| {
        let n = &b.notes[i];
        (n.meta.get("project").is_none_or(|p| p != project), !matches!(status(n), "open" | "doing"), prio(n), n.meta.get("due").cloned().unwrap_or_else(|| "9999".into()), std::cmp::Reverse(n.mtime))
    });
    v
}

pub fn open_line(b: &Brain, i: usize) -> String {
    let n = &b.notes[i];
    let mut s = format!("{} {}", n.id, n.title);
    let st = status(n);
    let mut tags = vec![];
    if st != "open" {
        tags.push(st.to_string());
    }
    if prio(n) == 0 {
        tags.push("high".into());
    }
    if let Some(d) = n.meta.get("due") {
        tags.push(format!("due {d}"));
    }
    if let Some(p) = n.meta.get("project").filter(|p| *p != "general") {
        tags.push(p.clone());
    }
    if !tags.is_empty() {
        s.push_str(&format!(" ({})", tags.join(", ")));
    }
    s
}

pub fn list_open(b: &Brain, project: &str, all: bool) -> String {
    let v = open_items(b, project, all);
    if v.is_empty() {
        return "no open items. Add one: pirot open add \"what is unresolved\" [--priority high] [--due 2027-01-31]".into();
    }
    v.iter().take(40).map(|&i| open_line(b, i)).collect::<Vec<_>>().join("\n")
}

/// Change only the status line of an open item (backup first). Content stays as written.
pub fn set_status(b: &mut Brain, key: &str, to: &str, who: &str) -> Result<String, String> {
    if !matches!(to, "open" | "doing" | "done" | "dropped") {
        return Err("status is one of open, doing, done, dropped".into());
    }
    let i = b.resolve(key).ok_or_else(|| format!("not found: {key}"))?;
    if !is(&b.notes[i], "open") {
        return Err(format!("{} is not an open item", b.notes[i].title));
    }
    let rel = b.notes[i].rel.clone();
    let p = b.root.join(&rel);
    let raw = fs::read_to_string(&p).map_err(|e| e.to_string())?;
    let Some(rest) = raw.strip_prefix("---\n") else { return Err("no frontmatter".into()) };
    let Some(end) = rest.find("\n---") else { return Err("no frontmatter".into()) };
    let mut front: Vec<String> = rest[..end].lines().filter(|l| !l.starts_with("status:") && !l.starts_with("closed:")).map(String::from).collect();
    front.push(format!("status: {to}"));
    if matches!(to, "done" | "dropped") {
        front.push(format!("closed: {}", crate::schema::today()));
    }
    crate::health::backup_note(&b.root, &rel)?;
    crate::text::write_atomic(&p, format!("---\n{}{}", front.join("\n"), &rest[end..])).map_err(|e| e.to_string())?;
    let title = b.notes[i].title.clone();
    let id = b.notes[i].id.clone();
    crate::activity::log(&b.root, who, "status", &format!("{title}: {to}"), std::slice::from_ref(&id), 0);
    b.reload(true);
    Ok(format!("ok {id} {title}: {to}"))
}

/* ------------------------------------------------------------ lessons */

/// Lessons that fit a situation: applies_to shares a word with the project, the question or the
/// project's tags, or applies to everything ("all", "always", "general", "any").
pub fn lessons_for(b: &Brain, project: &str, context: &str) -> Vec<usize> {
    let mut want: HashSet<String> = tokenize(&format!("{project} {context}")).into_iter().collect();
    for n in b.notes.iter().filter(|n| n.meta.get("project").is_some_and(|p| p == project)) {
        want.extend(n.tags.iter().map(|t| fold(t)));
    }
    let mut v: Vec<(usize, usize)> = vec![];
    for (i, n) in b.notes.iter().enumerate() {
        if !is(n, "lesson") {
            continue;
        }
        let ap = n.meta.get("applies_to").cloned().unwrap_or_default();
        let words = tokenize(&ap);
        let general = words.iter().any(|w| matches!(w.as_str(), "all" | "always" | "general" | "any" | "everything"));
        let hit = words.iter().filter(|w| want.contains(*w)).count();
        if hit > 0 || general {
            v.push((i, hit * 2 + general as usize));
        }
    }
    v.sort_by_key(|x| (std::cmp::Reverse(x.1), std::cmp::Reverse(b.notes[x.0].mtime)));
    v.into_iter().map(|x| x.0).collect()
}

pub fn lesson_line(b: &Brain, i: usize) -> String {
    let n = &b.notes[i];
    let rule = n.meta.get("rule").cloned().unwrap_or_else(|| n.summary.clone());
    format!("{} {} (when: {})", n.id, rule, n.meta.get("applies_to").cloned().unwrap_or_default())
}

pub fn list_lessons(b: &Brain, project: &str, q: &str) -> String {
    let v = if q.trim().is_empty() && project == "general" {
        (0..b.notes.len()).filter(|&i| is(&b.notes[i], "lesson")).collect()
    } else {
        lessons_for(b, project, q)
    };
    if v.is_empty() {
        return "no lessons fit. Add one: pirot lesson add \"Rule in one sentence\" --applies-to \"rust, release\" [--situation \"…\"] [--evidence \"…\"]".into();
    }
    v.iter().take(30).map(|&i| lesson_line(b, i)).collect::<Vec<_>>().join("\n")
}

pub fn show_lesson(b: &Brain, key: &str) -> String {
    let Some(i) = b.resolve(key) else { return format!("not found: {key}") };
    let n = &b.notes[i];
    let f = |k: &str| n.meta.get(k).cloned().unwrap_or_default();
    format!(
        "# {} [{}] lesson, {}\nrule: {}\napplies to: {}\nsituation: {}\nevidence: {}\n\n{}",
        n.title,
        n.id,
        crate::index::certainty(n),
        f("rule"),
        f("applies_to"),
        f("situation"),
        f("evidence"),
        crate::text::compact(crate::brain::strip_title(&n.body)).trim()
    )
}

/// Short block for the session briefing: open items, lessons and terms that fit this project.
pub fn briefing(b: &Brain, project: &str) -> String {
    let mut s = String::new();
    let open: Vec<usize> = open_items(b, project, false).into_iter().filter(|&i| b.notes[i].meta.get("project").is_some_and(|p| p == project) || prio(&b.notes[i]) == 0).take(5).collect();
    if !open.is_empty() {
        s.push_str("Open:\n");
        for i in open {
            s.push_str(&format!("- {}\n", open_line(b, i)));
        }
    }
    let ls: Vec<usize> = lessons_for(b, project, "").into_iter().take(3).collect();
    if !ls.is_empty() {
        s.push_str("Lessons:\n");
        for i in ls {
            s.push_str(&format!("- {}\n", lesson_line(b, i)));
        }
    }
    let terms: Vec<String> = crate::glossary::terms(b)
        .into_iter()
        .filter(|(i, _)| b.notes[*i].meta.get("project").is_some_and(|p| p == project))
        .take(4)
        .map(|(i, _)| format!("{}: {}", b.notes[i].title, b.notes[i].summary))
        .collect();
    if !terms.is_empty() {
        s.push_str(&format!("Terms: {}\n", terms.join(" · ")));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_items_and_lessons_fit_the_project() {
        let dir = std::env::temp_dir().join(format!("pirot-work-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let w = |f: &str, t: &str| fs::write(dir.join(f), t).unwrap();
        w("A.md", "---\ntype: open\nproject: app\nstatus: open\npriority: normal\n---\n# Sign the DMG\n\nx\n");
        w("B.md", "---\ntype: open\nproject: app\nstatus: open\npriority: high\ndue: 2027-01-02\n---\n# Fix crash on start\n\nx\n");
        w("C.md", "---\ntype: open\nproject: other\nstatus: open\n---\n# Elsewhere\n\nx\n");
        w("L.md", "---\ntype: lesson\nrule: Run cargo test before every release build.\napplies_to: app, release\n---\n# Tests first\n\nx\n");
        w("M.md", "---\ntype: lesson\nrule: Never edit generated files.\napplies_to: python\n---\n# Generated\n\nx\n");
        w("T.md", "---\ntype: term\nproject: app\nsummary: The write check every AI note passes.\n---\n# Gate\n\nx\n");
        let mut b = Brain::open(&dir).unwrap();
        let l = list_open(&b, "app", false);
        assert!(l.find("Fix crash").unwrap() < l.find("Sign the DMG").unwrap() && l.find("Sign the DMG").unwrap() < l.find("Elsewhere").unwrap(), "{l}");
        let br = briefing(&b, "app");
        assert!(br.contains("Fix crash on start (high, due 2027-01-02, app)") && !br.contains("Elsewhere"), "{br}");
        assert!(br.contains("Run cargo test") && !br.contains("generated"), "{br}");
        assert!(br.contains("Gate: The write check"), "{br}");
        let id = b.notes.iter().find(|n| n.title == "Sign the DMG").unwrap().id.clone();
        set_status(&mut b, &id, "done", "you").unwrap();
        assert!(!list_open(&b, "app", false).contains("Sign the DMG"));
        assert!(fs::read_to_string(dir.join("A.md")).unwrap().contains("status: done\nclosed: "));
        assert!(set_status(&mut b, &id, "finished", "you").is_err());
        let _ = fs::remove_dir_all(dir);
    }
}
