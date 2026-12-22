//! Project memory: one note per code project (`Projects/<name>.md`) that every AI shares.
//!
//! * `start`   – a ~250-token briefing an agent reads first: the project's facts, the last
//!               handoff from whichever AI worked here before, recent memories, how to use the brain.
//! * `handoff` – "what I did, what's next", so Codex can pick up where Claude stopped (and back).
//! * `fact`    – a durable fact about the project (stack, decisions, commands).
//!
//! The project is the git root of the working directory (or the directory itself).

use crate::brain::Brain;
use crate::config::Config;
use crate::text::{clip, compact, est_tokens, slug_file};
use std::fs;
use std::path::{Path, PathBuf};

pub const DIR: &str = "Projects";
const KEEP_HANDOFFS: usize = 8;

/// The folder a session works in: its git root, else the folder itself.
pub fn root_of(cwd: &Path) -> PathBuf {
    let mut p = cwd.to_path_buf();
    loop {
        if p.join(".git").exists() {
            return p;
        }
        if !p.pop() {
            return cwd.to_path_buf();
        }
    }
}

/// Never treat the home folder or the filesystem root as a project.
pub fn is_project(root: &Path) -> bool {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    root.parent().is_some() && root != home
}

fn name_of(root: &Path) -> String {
    root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into())
}

/// The project note for `root`: matched by its `path:` line first, then by name.
fn find(vault: &Path, root: &Path) -> Option<PathBuf> {
    let dir = vault.join(DIR);
    let want = format!("path: {}", root.display());
    let mut by_name = None;
    for e in fs::read_dir(&dir).ok()?.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "md") {
            continue;
        }
        let head: String = fs::read_to_string(&p).unwrap_or_default().lines().take(8).collect::<Vec<_>>().join("\n");
        if head.lines().any(|l| l.trim() == want) {
            return Some(p);
        }
        if p.file_stem().is_some_and(|s| s.to_string_lossy() == slug_file(&name_of(root))) {
            by_name = Some(p);
        }
    }
    by_name
}

fn create(vault: &Path, root: &Path) -> Result<PathBuf, String> {
    let dir = vault.join(DIR);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = name_of(root);
    let mut p = dir.join(format!("{}.md", slug_file(&name)));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{} {n}.md", slug_file(&name)));
        n += 1;
    }
    let body = format!(
        "---\ntags: [project]\npath: {}\n---\n# {name}\n\nShared memory for this project. Every AI reads it when a session starts.\n\n## Facts\n\n## Handoffs\n",
        root.display()
    );
    crate::text::write_atomic(&p, body).map_err(|e| e.to_string())?;
    Ok(p)
}

fn now_label() -> String {
    std::process::Command::new("date")
        .arg("+%Y-%m-%d %H:%M")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{}", crate::activity::now_ms() / 1000))
}

/// Lines of the `## <head>` section (without the heading).
fn section<'a>(text: &'a str, head: &str) -> Vec<&'a str> {
    let mut out = vec![];
    let mut inside = false;
    for l in text.lines() {
        if l.starts_with("## ") {
            inside = l[3..].trim().eq_ignore_ascii_case(head);
            continue;
        }
        if inside {
            out.push(l);
        }
    }
    out
}

/// Handoff entries, oldest first: (heading line, body).
fn handoffs(text: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = vec![];
    for l in section(text, "Handoffs") {
        if let Some(h) = l.strip_prefix("### ") {
            v.push((h.trim().to_string(), String::new()));
        } else if let Some(last) = v.last_mut() {
            last.1.push_str(l);
            last.1.push('\n');
        }
    }
    v.into_iter().map(|(h, b)| (h, b.trim().to_string())).collect()
}

/// Insert `line` at the end of section `head` (creating the section before `## Handoffs` if needed).
/// The section is rewritten as: heading, blank line, its non-empty lines, blank line.
fn insert_in(text: &str, head: &str, line: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let is_head = |l: &str| l.starts_with("## ") && l[3..].trim().eq_ignore_ascii_case(head);
    let (s, e) = match lines.iter().position(|l| is_head(l)) {
        Some(s) => (s, lines[s + 1..].iter().position(|l| l.starts_with("## ")).map(|e| s + 1 + e).unwrap_or(lines.len())),
        None => {
            let h = lines.iter().position(|l| l.trim() == "## Handoffs").unwrap_or(lines.len());
            (h, h)
        }
    };
    let mut items: Vec<&str> = if s < e { lines[s + 1..e].iter().copied().filter(|l| !l.trim().is_empty()).collect() } else { vec![] };
    items.push(line);
    let mut before: Vec<&str> = lines[..s].to_vec();
    while before.last().is_some_and(|l| l.trim().is_empty()) {
        before.pop();
    }
    let mut out = before.join("\n");
    out.push_str(&format!("\n\n## {head}\n\n{}\n", items.join("\n")));
    if e < lines.len() {
        out.push('\n');
        out.push_str(&lines[e..].join("\n"));
        out.push('\n');
    }
    out
}

pub fn fact(vault: &Path, cwd: &Path, text: &str) -> Result<String, String> {
    let root = root_of(cwd);
    let p = match find(vault, &root) {
        Some(p) => p,
        None => create(vault, &root)?,
    };
    let t = fs::read_to_string(&p).map_err(|e| e.to_string())?;
    let item = text.trim().trim_start_matches("- ");
    crate::text::write_atomic(&p, insert_in(&t, "Facts", &format!("- {item}"))).map_err(|e| e.to_string())?;
    Ok(format!("ok fact saved to {}/{}", DIR, p.file_name().unwrap().to_string_lossy()))
}

pub fn handoff(vault: &Path, cwd: &Path, who: &str, text: &str) -> Result<String, String> {
    let root = root_of(cwd);
    let p = match find(vault, &root) {
        Some(p) => p,
        None => create(vault, &root)?,
    };
    let mut t = fs::read_to_string(&p).map_err(|e| e.to_string())?;
    if !t.lines().any(|l| l.trim() == "## Handoffs") {
        t = t.trim_end().to_string() + "\n\n## Handoffs\n";
    }
    let t = t.trim_end().to_string() + &format!("\n\n### {} · {}\n{}\n", now_label(), who, text.trim());
    // keep the note small: older handoffs move to .pirot/handoffs/<project>.md
    let all = handoffs(&t);
    let t = if all.len() > KEEP_HANDOFFS {
        let cut = all.len() - KEEP_HANDOFFS;
        let arch = vault.join(".pirot/handoffs");
        let _ = fs::create_dir_all(&arch);
        let old: String = all[..cut].iter().map(|(h, b)| format!("### {h}\n{b}\n\n")).collect();
        let ap = arch.join(p.file_name().unwrap());
        let prev = fs::read_to_string(&ap).unwrap_or_default();
        let _ = crate::text::write_atomic(&ap, prev + &old);
        let head_end = t.find("\n## Handoffs").map(|i| i + "\n## Handoffs".len()).unwrap_or(t.len());
        let keep: String = all[cut..].iter().map(|(h, b)| format!("\n### {h}\n{b}\n")).collect();
        format!("{}\n{}", &t[..head_end], keep)
    } else {
        t
    };
    crate::text::write_atomic(&p, t).map_err(|e| e.to_string())?;
    Ok(format!("ok handoff saved. The next AI in {} sees it when it starts.", name_of(&root)))
}

fn ago(ms: u64) -> String {
    let s = crate::activity::now_ms().saturating_sub(ms) / 1000;
    match s {
        0..=89 => "just now".into(),
        90..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    }
}

/// How an agent should talk to the brain, in its own channel.
pub enum Via {
    Shell(String),
    Mcp,
    /// Pasted into a chat: no tool hints, and a project only when one was named.
    Paste,
}

/// The briefing an agent reads at the start of a session. Kept around 250 tokens.
pub fn start(b: &Brain, cfg: &Config, cwd: &Path, via: Via) -> String {
    // Stable parts first, changing parts last: an AI that caches its prompt keeps the prefix.
    let root = root_of(cwd);
    let mems = b.notes.iter().filter(|n| !n.src).count();
    let files = b.notes.len() - mems;
    let mut s = format!(
        "Pirot Brain: the user's long-term memory, shared by all their AIs. {mems} memories{}. Check it before re-reading files or asking the user something they told an AI before.\n",
        if files > 0 { format!(", {files} files from linked folders") } else { String::new() }
    );
    s.push_str(&match &via {
        Via::Shell(p) => format!(
            "\nUse it from the shell:\n  {p} ask \"task\"              what the brain knows about it, with why, ~600t\n  {p} map                     topics; then {p} open <key>, {p} peek <id>, {p} read <id> -s \"section\"\n  {p} save \"Title\" \"text\" --type fact -s \"one sentence\" -t tag1,tag2\n  {p} todo add \"…\" · {p} lesson add \"rule\" --applies-to \"…\" · {p} fact \"text\"\n  {p} handoff \"done · next\"  before you finish, for the next AI\n"
        ),
        Via::Paste => "\nAsk me (the user) to look something up in Pirot when you need more.\n".into(),
        Via::Mcp => "\nTools: brain_context(q) first · brain_map → brain_open → brain_peek → brain_read(id, section) · brain_write(title, body, type, summary, tags) · brain_todo · brain_lessons · brain_handoff(text) before you finish.\n".into(),
    });
    // the user's profile: notes tagged #profile, one line each
    let prof: Vec<String> = b.notes.iter().filter(|n| !n.src && !crate::index::private(n) && !n.meta.contains_key("superseded_by") && n.tags.iter().any(|t| t == "profile")).take(3).map(|n| if n.summary.is_empty() { n.title.clone() } else { n.summary.clone() }).collect();
    if !prof.is_empty() {
        s.push_str(&format!("\nAbout the user: {}\n", prof.join(" ")));
    }
    if is_project(&root) && !matches!(via, Via::Paste) {
        let name = name_of(&root);
        match find(&b.root, &root) {
            Some(p) => {
                let t = fs::read_to_string(&p).unwrap_or_default();
                let rel = format!("{DIR}/{}", p.file_name().unwrap().to_string_lossy());
                let id = b.notes.iter().find(|n| n.rel == rel).map(|n| n.id.as_str()).unwrap_or("");
                s.push_str(&format!("\nProject {name} [{id}]\n"));
                let facts: Vec<&str> = section(&t, "Facts").into_iter().filter(|l| !l.trim().is_empty()).collect();
                if !facts.is_empty() {
                    let (f, more) = clip(&facts.join("\n"), 110);
                    s.push_str(&f);
                    if more > 0 {
                        s.push_str(&format!("\n…[+{more}t, read {id}]"));
                    }
                    s.push('\n');
                }
                if let Some((h, body)) = handoffs(&t).pop() {
                    let (bdy, more) = clip(&compact(&body), 90);
                    s.push_str(&format!("Last handoff ({h}):\n{bdy}{}\n", if more > 0 { " …" } else { "" }));
                } else {
                    s.push_str("No handoff yet.\n");
                }
            }
            None => s.push_str(&format!("\nProject {name}: nothing saved yet. Save facts about it as you learn them.\n")),
        }
        if let Some(src) = cfg.sources.iter().find(|x| Path::new(&x.path) == root || root.starts_with(&x.path)) {
            s.push_str(&format!("This folder is linked as Sources/{} ({} files), so search covers it.\n", src.name, src.files));
        }
    }
    if !matches!(via, Via::Paste) {
        let w = crate::worklist::briefing(b, &crate::worklist::project_of(cwd));
        if !w.is_empty() {
            s.push('\n');
            s.push_str(&w);
        }
    }
    let mut recent: Vec<usize> = (0..b.notes.len()).filter(|&i| !b.notes[i].src && !b.notes[i].rel.starts_with(DIR) && !crate::index::private(&b.notes[i]) && !b.notes[i].meta.contains_key("superseded_by")).collect();
    recent.sort_by_key(|&i| std::cmp::Reverse(b.notes[i].mtime));
    let r: Vec<String> = recent.iter().take(5).map(|&i| format!("{} {}", b.notes[i].id, b.notes[i].title)).collect();
    if !r.is_empty() {
        s.push_str(&format!("\nRecent: {}\n", r.join(" · ")));
    }
    let _ = (est_tokens, ago);
    s.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_go_into_their_section() {
        let t = "# x\n\n## Facts\n\n## Handoffs\n\n### a · b\nhi\n";
        let t = insert_in(t, "Facts", "- one");
        let t = insert_in(&t, "Facts", "- two");
        assert_eq!(section(&t, "Facts").into_iter().filter(|l| !l.is_empty()).collect::<Vec<_>>(), vec!["- one", "- two"]);
        assert_eq!(handoffs(&t).len(), 1);
    }
}

/// Which AI is calling the CLI: an explicit PIROT_AGENT, the tool's own environment
/// variables, else the name of a parent process. Falls back to "terminal" (a person).
pub fn detect_agent() -> String {
    if let Ok(a) = std::env::var("PIROT_AGENT") {
        if !a.trim().is_empty() {
            return a.trim().chars().take(32).collect();
        }
    }
    let has = |p: &str| std::env::vars_os().any(|(k, _)| k.to_string_lossy().starts_with(p));
    if std::env::var_os("CLAUDECODE").is_some() {
        return "claude-code".into();
    }
    if has("CODEX_") {
        return "codex".into();
    }
    if has("GEMINI_CLI") {
        return "gemini".into();
    }
    if has("OPENCODE") {
        return "opencode".into();
    }
    if has("CURSOR_") {
        return "cursor".into();
    }
    // walk a few parent processes: claude, codex, gemini … usually spawn the shell we run in
    let mut pid = std::process::id().to_string();
    for _ in 0..6 {
        let Ok(o) = std::process::Command::new("ps").args(["-o", "ppid=,comm=", "-p", &pid]).output() else { break };
        let line = String::from_utf8_lossy(&o.stdout).trim().to_string();
        let Some((pp, comm)) = line.split_once(char::is_whitespace) else { break };
        let c = comm.rsplit('/').next().unwrap_or("").to_lowercase();
        for (k, name) in [("claude", "claude-code"), ("codex", "codex"), ("gemini", "gemini"), ("opencode", "opencode"), ("cursor", "cursor"), ("aider", "aider"), ("goose", "goose")] {
            if c.contains(k) {
                return name.into();
            }
        }
        pid = pp.trim().to_string();
        if pid == "1" || pid == "0" {
            break;
        }
    }
    "terminal".into()
}
