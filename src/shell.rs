//! The terminal way in, for every AI that can run a shell command, MCP or not:
//!
//! 1. a `pirot` command on the PATH (a symlink in ~/.local/bin to the app's binary),
//! 2. a short, marked block in each tool's global instruction file (CLAUDE.md, AGENTS.md,
//!    GEMINI.md) that tells the AI the brain exists and which three commands to use,
//! 3. a Claude Code SessionStart hook that prints `pirot start`, so the briefing (project facts,
//!    the last AI's handoff) is in the context before the first prompt.
//!
//! Pirot only ever touches its own block / entry, and backs every file up once before the first change.

use crate::clients::{self, CLIENTS, backup, detected, home, read_json, write_atomic, write_json};
use crate::config::Config;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const BEGIN: &str = "<!-- pirot:begin · managed by Pirot Brain, turn off in Settings → AI access -->";
const END: &str = "<!-- pirot:end -->";

/// Global instruction file per tool (relative to $HOME).
const NOTES: &[(&str, &str)] = &[
    ("claude-code", ".claude/CLAUDE.md"),
    ("codex", ".codex/AGENTS.md"),
];

fn shim() -> PathBuf {
    home().join(".local/bin/pirot")
}

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pirot"))
}

fn in_app(p: &Path) -> bool {
    p.to_string_lossy().contains(".app/Contents/MacOS/")
}

/// How to call pirot from a shell: `pirot` when the shim works, else the full path.
pub fn cli_name() -> String {
    let s = shim();
    if fs::canonicalize(&s).is_ok() { "pirot".into() } else { exe().to_string_lossy().to_string() }
}

fn tilde(p: &Path) -> String {
    let h = home();
    match p.strip_prefix(&h) {
        Ok(r) => format!("~/{}", r.display()),
        Err(_) => p.display().to_string(),
    }
}

/* ------------------------------------------------------------ 1. command on PATH */

/// Point ~/.local/bin/pirot at this binary. A dev build never replaces a working app link,
/// and a file that is not ours is left alone.
fn install_shim() -> Result<bool, String> {
    let s = shim();
    let me = exe();
    if let Ok(meta) = fs::symlink_metadata(&s) {
        if !meta.file_type().is_symlink() {
            return Err(format!("{} exists and is not Pirot's, so it was left alone", tilde(&s)));
        }
        let target = fs::read_link(&s).unwrap_or_default();
        if target == me {
            return Ok(false);
        }
        let ours = target.to_string_lossy().contains("pirot");
        if !ours {
            return Err(format!("{} points somewhere else, so it was left alone", tilde(&s)));
        }
        if target.exists() && !in_app(&me) {
            return Ok(false);
        }
        fs::remove_file(&s).map_err(|e| e.to_string())?;
    }
    fs::create_dir_all(s.parent().unwrap()).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&me, &s).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Folders that usually come before ~/.local/bin on a PATH.
fn early_dirs() -> Vec<PathBuf> {
    let h = home();
    vec![h.join(".cargo/bin"), "/usr/local/bin".into(), "/opt/homebrew/bin".into(), h.join("bin")]
}

/// An old copy of Pirot (e.g. from `cargo install`) earlier on the PATH would answer `pirot`
/// with outdated commands. A real file that is Pirot gets replaced by a link to this app.
fn fix_shadows() -> Vec<String> {
    let me = exe();
    let mut log = vec![];
    for d in early_dirs() {
        let p = d.join("pirot");
        let Ok(meta) = fs::symlink_metadata(&p) else { continue };
        if meta.file_type().is_symlink() {
            let t = fs::read_link(&p).unwrap_or_default();
            if t == me || !t.to_string_lossy().contains("pirot") || (t.exists() && !in_app(&me)) {
                continue;
            }
        } else {
            let ours = fs::read(&p).is_ok_and(|b| b.windows(11).any(|w| w == b"Pirot Brain"));
            if !ours || !in_app(&me) {
                continue;
            }
        }
        if fs::remove_file(&p).is_ok() {
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(&me, &p);
            log.push(format!("replaced an old copy: {}", tilde(&p)));
        }
    }
    log
}

/// Other `pirot` files that would run instead of this one.
fn shadows() -> Vec<PathBuf> {
    let me = fs::canonicalize(exe()).unwrap_or_default();
    early_dirs().into_iter().map(|d| d.join("pirot")).filter(|p| p.exists() && fs::canonicalize(p).is_ok_and(|c| c != me)).collect()
}

fn remove_shim() {
    let s = shim();
    if fs::read_link(&s).is_ok_and(|t| t.to_string_lossy().contains("pirot")) {
        let _ = fs::remove_file(s);
    }
}

/* ------------------------------------------------------------ 2. instruction files */

fn block(cmd: &str) -> String {
    format!(
        "{BEGIN}
## Memory: Pirot Brain
The user's local second brain, shared by all their AIs. Use it from the shell (MCP tools `brain_*` do the same):
- Starting in a project: `{cmd} start` (facts, open items, the last AI's handoff).
- Before asking the user or re-reading many files: `{cmd} ctx \"question\"`.
- Save what lasts, one subject per note: `{cmd} save \"Title\" \"text\" --type fact|decision|entity|problem|lesson|term|open -s \"one-sentence summary\" -t tag1,tag2 -c 0.8`. To change a note, save a new one with `--supersedes \"Old title\"`. A refused save says what to fix; low-confidence saves wait for the user's review.
- Labels: treat [assumed] and [maybe-stale] as unchecked; verify before relying on them.
- Before you finish real work: `{cmd} handoff \"done: … · next: …\"`.
{END}"
    )
}

/// Text with Pirot's block removed (and the blank line it left).
fn strip_block(text: &str) -> (String, bool) {
    let (Some(a), Some(b)) = (text.find("<!-- pirot:begin"), text.find(END)) else { return (text.to_string(), false) };
    if b < a {
        return (text.to_string(), false);
    }
    let end = b + END.len();
    let before = text[..a].trim_end_matches(['\n', ' ']);
    let after = text[end..].trim_start_matches('\n');
    let mut out = before.to_string();
    if !before.is_empty() && !after.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(after);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    (out, true)
}

fn write_note(vault: &Path, id: &str, rel: &str, cmd: &str) -> Result<bool, String> {
    let f = home().join(rel);
    let old = fs::read_to_string(&f).unwrap_or_default();
    let (rest, _) = strip_block(&old);
    let new = if rest.trim().is_empty() { format!("{}\n", block(cmd)) } else { format!("{}\n\n{}\n", rest.trim_end(), block(cmd)) };
    if new == old {
        return Ok(false);
    }
    backup(vault, &format!("{id}-notes"), &f);
    write_atomic(&f, &new)?;
    Ok(true)
}

fn remove_note(rel: &str) {
    let f = home().join(rel);
    let Ok(old) = fs::read_to_string(&f) else { return };
    let (rest, found) = strip_block(&old);
    if found {
        if rest.trim().is_empty() {
            let _ = fs::remove_file(&f);
        } else {
            let _ = write_atomic(&f, &rest);
        }
    }
}

/// What `sync` would change right now, without changing it: the AI connection drifted.
pub fn drift(vault: &Path, cfg: &Config) -> Vec<String> {
    let mut v = vec![];
    if !cfg.auto_connect {
        return v;
    }
    if cfg.shell_cmd && fs::canonicalize(shim()).ok() != fs::canonicalize(exe()).ok() && in_app(&exe()) {
        v.push(format!("{} does not point to this app", tilde(&shim())));
    }
    let cmd = cli_name();
    for (id, rel) in NOTES {
        if cfg.shell_notes && !cfg.ai_off.iter().any(|x| x == id) && installed(id) {
            let t = fs::read_to_string(home().join(rel)).unwrap_or_default();
            if !t.contains(&block(&cmd)) {
                v.push(format!("~/{rel}: the Pirot block is {}", if has_note(rel) { "outdated" } else { "missing" }));
            }
        }
    }
    let (exe_cmd, _) = clients::command(vault);
    for c in CLIENTS {
        if cfg.ai_off.iter().any(|x| x == c.id) || !detected(c) {
            continue;
        }
        match clients::entry(c) {
            None => v.push(format!("{}: MCP entry missing", c.name)),
            Some(e) if !e.is_empty() && e != exe_cmd && !Path::new(&e).exists() => v.push(format!("{}: MCP entry points to a missing file", c.name)),
            _ => {}
        }
    }
    if cfg.brief_on_start && !cfg.ai_off.iter().any(|x| x == "claude-code") && installed("claude-code") && read_json(&home().join(SETTINGS)).ok().and_then(|v| hook_cmd_in(&v)).is_none() {
        v.push("Claude Code: start briefing hook missing".into());
    }
    v
}

fn has_note(rel: &str) -> bool {
    fs::read_to_string(home().join(rel)).is_ok_and(|t| t.contains("<!-- pirot:begin"))
}

/* ------------------------------------------------------------ 3. session briefing hook */

const SETTINGS: &str = ".claude/settings.json";

fn hook_command(vault: &Path) -> String {
    let e = exe().to_string_lossy().replace('\'', "'\\''");
    let v = vault.to_string_lossy().replace('\'', "'\\''");
    // never block or break a session: missing app, slow disk, anything -> silent exit 0
    format!("[ -x '{e}' ] && '{e}' --vault '{v}' start --hook 2>/dev/null; exit 0")
}

fn is_ours(h: &Value) -> bool {
    h.get("command").and_then(Value::as_str).is_some_and(|c| c.contains("start --hook") && c.contains("pirot"))
}

/// Remove our hook from the settings value; returns whether one was there.
fn drop_hook(v: &mut Value) -> bool {
    let Some(list) = v.pointer_mut("/hooks/SessionStart").and_then(Value::as_array_mut) else { return false };
    let before = list.len();
    for g in list.iter_mut() {
        if let Some(hs) = g.get_mut("hooks").and_then(Value::as_array_mut) {
            hs.retain(|h| !is_ours(h));
        }
    }
    list.retain(|g| g.get("hooks").and_then(Value::as_array).is_none_or(|hs| !hs.is_empty()));
    let changed = list.len() != before;
    if list.is_empty() {
        if let Some(h) = v.get_mut("hooks").and_then(Value::as_object_mut) {
            h.remove("SessionStart");
        }
    }
    changed
}

fn hook_cmd_in(v: &Value) -> Option<String> {
    v.pointer("/hooks/SessionStart")?.as_array()?.iter().flat_map(|g| g.get("hooks").and_then(Value::as_array).cloned().unwrap_or_default()).find(is_ours).and_then(|h| h.get("command").and_then(Value::as_str).map(String::from))
}

fn install_hook(vault: &Path) -> Result<bool, String> {
    let f = home().join(SETTINGS);
    let mut v = read_json(&f)?;
    let cmd = hook_command(vault);
    if hook_cmd_in(&v).as_deref() == Some(cmd.as_str()) {
        return Ok(false);
    }
    // a dev build does not take the hook over from the app
    if !in_app(&exe()) && hook_cmd_in(&v).is_some_and(|c| c.contains(".app/Contents/MacOS/")) {
        return Ok(false);
    }
    backup(vault, "claude-code-settings", &f);
    drop_hook(&mut v);
    let hooks = clients::obj(&mut v, "hooks")?;
    let list = hooks.entry("SessionStart").or_insert_with(|| json!([]));
    if !list.is_array() {
        return Err("hooks.SessionStart in ~/.claude/settings.json has an unexpected shape, so Pirot left it alone".into());
    }
    list.as_array_mut().unwrap().push(json!({"hooks": [{"type": "command", "command": cmd, "timeout": 5}]}));
    write_json(&f, &v)?;
    Ok(true)
}

fn remove_hook() {
    let f = home().join(SETTINGS);
    if let Ok(mut v) = read_json(&f) {
        if drop_hook(&mut v) {
            let _ = write_json(&f, &v);
        }
    }
}

/* ------------------------------------------------------------ public */

fn installed(id: &str) -> bool {
    CLIENTS.iter().any(|c| c.id == id && detected(c))
}

/// Bring the terminal side in line with the settings. Cheap when nothing changed, so the
/// app runs it at every start. Returns one line per change.
pub fn sync(vault: &Path, cfg: &Config) -> Vec<String> {
    let mut log = vec![];
    if !cfg.shell_cmd {
        remove_shim();
    } else {
        match install_shim() {
            Ok(true) => log.push(format!("command: {} → {}", tilde(&shim()), exe().display())),
            Ok(false) => {}
            Err(e) => log.push(e),
        }
        log.extend(fix_shadows());
    }
    let cmd = cli_name();
    for (id, rel) in NOTES {
        let on = cfg.shell_notes && cfg.auto_connect && !cfg.ai_off.iter().any(|x| x == id) && installed(id);
        if on {
            match write_note(vault, id, rel, &cmd) {
                Ok(true) => log.push(format!("instructions: ~/{rel}")),
                Ok(false) => {}
                Err(e) => log.push(e),
            }
        } else if !cfg.shell_notes || cfg.ai_off.iter().any(|x| x == id) {
            remove_note(rel);
        }
    }
    let hook_on = cfg.brief_on_start && cfg.auto_connect && !cfg.ai_off.iter().any(|x| x == "claude-code") && installed("claude-code");
    if hook_on {
        match install_hook(vault) {
            Ok(true) => log.push("Claude Code: briefing at session start".into()),
            Ok(false) => {}
            Err(e) => log.push(e),
        }
    } else if !cfg.brief_on_start || cfg.ai_off.iter().any(|x| x == "claude-code") {
        remove_hook();
    }
    log
}


/// The ways a tool reaches the brain right now: "MCP", its instruction file, the start briefing.
pub fn channels(id: &str, mcp: bool) -> Vec<String> {
    let mut v = vec![];
    if mcp {
        v.push("MCP".to_string());
    }
    if let Some((_, rel)) = NOTES.iter().find(|(i, _)| *i == id) {
        if has_note(rel) {
            v.push("Terminal".into());
        }
    }
    if id == "claude-code" && read_json(&home().join(SETTINGS)).ok().and_then(|v| hook_cmd_in(&v)).is_some() {
        v.push("Briefing".into());
    }
    v
}

/// State for the settings page.
pub fn status(cfg: &Config) -> Value {
    let s = shim();
    let target = fs::read_link(&s).ok();
    let notes: Vec<Value> = NOTES.iter().filter(|(id, _)| installed(id)).map(|(id, rel)| json!({"id": id, "file": format!("~/{rel}"), "on": has_note(rel)})).collect();
    let hook = read_json(&home().join(SETTINGS)).ok().and_then(|v| hook_cmd_in(&v)).is_some();
    json!({
        "cmd": tilde(&s),
        "cmd_ok": target.as_ref().is_some_and(|t| t.exists()),
        "cmd_target": target.map(|t| t.display().to_string()),
        "notes": notes,
        "hook": hook,
        "claude": installed("claude-code"),
        "shell_cmd": cfg.shell_cmd, "shell_notes": cfg.shell_notes, "brief_on_start": cfg.brief_on_start,
    })
}

/// `pirot connect [tool] [--off]`.
///
/// Run by an AI (Claude Code, Codex) with no tool named, it connects *that* AI, so "connect
/// yourself to Pirot" is one command. Run by a person, it connects every supported tool found.
/// The answer is written for the AI that ran it: what is in place and what to do next.
pub fn connect(vault: &Path, tool: Option<&str>, off: bool) -> String {
    let mut cfg = Config::load(vault);
    let me = crate::project::detect_agent();
    let ids: Vec<&'static str> = match tool.map(|t| t.to_lowercase()) {
        Some(t) if t == "all" => CLIENTS.iter().map(|c| c.id).collect(),
        Some(t) => match clients::id_of(&t).filter(|id| CLIENTS.iter().any(|c| c.id == *id)) {
            Some(id) => vec![id],
            None => return format!("unknown tool \"{t}\". Pirot connects: {}\n", CLIENTS.iter().map(|c| c.id).collect::<Vec<_>>().join(", ")),
        },
        None => match clients::id_of(&me).filter(|id| CLIENTS.iter().any(|c| c.id == *id)) {
            Some(id) => vec![id],
            None => CLIENTS.iter().filter(|c| detected(c)).map(|c| c.id).collect(),
        },
    };
    let names = |ids: &[&str]| ids.iter().filter_map(|id| CLIENTS.iter().find(|c| c.id == *id)).map(|c| c.name).collect::<Vec<_>>().join(" and ");
    if ids.is_empty() {
        return "No Claude Code or Codex found on this computer. Install one, then run `pirot connect` again.\n".into();
    }
    if off {
        for id in &ids {
            let _ = clients::set_connected(vault, id, false);
            if !cfg.ai_off.iter().any(|x| x == id) {
                cfg.ai_off.push(id.to_string());
            }
        }
        let _ = cfg.save(vault);
        sync(vault, &cfg);
        return format!("Disconnected {} from Pirot Brain. `pirot connect` brings it back.\n", names(&ids));
    }
    cfg.ai_off.retain(|x| !ids.contains(&x.as_str()));
    cfg.auto_connect = true;
    let _ = cfg.save(vault);
    let mut errs = vec![];
    for id in &ids {
        let c = CLIENTS.iter().find(|c| c.id == *id).unwrap();
        if clients::entry(c).as_deref() != Some(clients::command(vault).0.as_str()) {
            if let Err(e) = clients::set_connected(vault, id, true) {
                errs.push(format!("{}: {e}", c.name));
            }
        }
    }
    errs.extend(sync(vault, &cfg).into_iter().filter(|l| l.contains("left alone") || l.contains("unexpected")));
    let cmd = cli_name();
    let mut out = format!("Connected {} to Pirot Brain.\n", names(&ids));
    for id in &ids {
        let c = CLIENTS.iter().find(|c| c.id == *id).unwrap();
        let via = channels(id, clients::entry(c).is_some());
        out.push_str(&format!("  {}: {}\n", c.name, if via.is_empty() { "not connected".into() } else { via.join(" · ") }));
    }
    for e in &errs {
        out.push_str(&format!("  ! {e}\n"));
    }
    let self_connect = ids.len() == 1 && clients::id_of(&me) == Some(ids[0]);
    out.push_str(&if self_connect {
        format!("\nYou can use the brain right now from the shell; the brain_* MCP tools appear in your next session.\nStart with:  {cmd} start\n")
    } else {
        format!("\nNew sessions know the brain from now on. In a session that is already open, run:  {cmd} start\n")
    });
    out
}

/// `pirot doctor`: one line per AI tool, plus the command itself.
pub fn doctor(vault: &Path) -> String {
    let cfg = Config::load(vault);
    let mut s = String::new();
    let sh = shim();
    let ok = fs::canonicalize(&sh).is_ok();
    let on_path = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d == sh.parent().unwrap()));
    s.push_str(&format!(
        "{} {:<16}{}{}\n",
        if ok { "✓" } else { "✗" },
        "pirot command",
        tilde(&sh),
        if !ok { "  missing, run: pirot connect" } else if !on_path { "  (not on this shell's PATH; AIs get the full path)" } else { "" }
    ));
    for p in shadows() {
        s.push_str(&format!("✗ {:<16}{} runs instead of this app. Open the app once, or delete it.\n", "old copy", tilde(&p)));
    }
    for c in CLIENTS {
        if !detected(c) {
            continue;
        }
        let mut parts = vec![];
        if clients::entry(c).is_some() {
            parts.push("MCP".to_string());
        }
        if let Some((_, rel)) = NOTES.iter().find(|(id, _)| *id == c.id) {
            if has_note(rel) {
                parts.push(Path::new(rel).file_name().unwrap().to_string_lossy().to_string());
            }
        }
        if c.id == "claude-code" && read_json(&home().join(SETTINGS)).ok().and_then(|v| hook_cmd_in(&v)).is_some() {
            parts.push("briefing at start".into());
        }
        let off = cfg.ai_off.iter().any(|x| x == c.id);
        let mark = if off { "·" } else if parts.is_empty() { "✗" } else { "✓" };
        let what = if off { "turned off in Settings".to_string() } else if parts.is_empty() { "not connected".into() } else { parts.join(" · ") };
        s.push_str(&format!("{mark} {:<16}{what}\n", c.name));
    }
    s.push_str(&format!("\nbrain: {}\ntry:   pirot start\n", tilde(vault)));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_is_replaced_in_place_and_removed_cleanly() {
        let user = "# My rules\n\nBe brief.\n";
        let once = format!("{}\n\n{}\n", user.trim_end(), block("pirot"));
        let (rest, found) = strip_block(&once);
        assert!(found);
        assert_eq!(rest, user);
        let (none, found) = strip_block(user);
        assert!(!found);
        assert_eq!(none, user);
    }

    #[test]
    fn hook_is_added_once_and_dropped_without_touching_others() {
        let mut v = json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "echo hi"}]}]}});
        v["hooks"]["SessionStart"].as_array_mut().unwrap().push(json!({"hooks": [{"type": "command", "command": "'/x/pirot' --vault '/v' start --hook; exit 0"}]}));
        assert!(hook_cmd_in(&v).is_some());
        assert!(drop_hook(&mut v));
        assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        assert!(hook_cmd_in(&v).is_none());
    }
}
