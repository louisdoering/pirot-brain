//! Finds Claude Code and Codex on this computer and registers Pirot as an MCP server in each,
//! so a fresh `claude` or `codex` in any terminal already knows the brain.
//! Also reads and sets the default model of the tools that keep it in a config file.
//!
//! Every config file is backed up once into `<vault>/.pirot/backups/` before Pirot first changes it,
//! and only Pirot's own entry (and, when the user picks one, the model) is touched.

use crate::config::Config;
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const NAME: &str = "pirot";

#[derive(Clone, Copy, PartialEq)]
enum Fmt {
    /// Codex: `[mcp_servers.name]` in config.toml
    CodexToml,
    /// Claude Code: `claude mcp add -s user`, falling back to ~/.claude.json
    ClaudeCode,
}

#[derive(Clone, Copy, PartialEq)]
enum ModelAt {
    /// A JSON pointer in a JSON file.
    Json(&'static str, &'static str),
    /// Top-level `model = "…"` in Codex's config.toml.
    CodexToml,
}

pub(crate) struct Client {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    kind: &'static str, // terminal | app | editor
    fmt: Fmt,
    file: &'static str, // relative to $HOME
    bins: &'static [&'static str],
    apps: &'static [&'static str],
    dirs: &'static [&'static str],
    model: ModelAt,
}

pub(crate) const CLIENTS: &[Client] = &[
    Client { id: "claude-code", name: "Claude Code", kind: "terminal", fmt: Fmt::ClaudeCode, file: ".claude.json", bins: &["claude"], apps: &[], dirs: &[".claude"], model: ModelAt::Json(".claude/settings.json", "/model") },
    Client { id: "codex", name: "Codex", kind: "terminal", fmt: Fmt::CodexToml, file: ".codex/config.toml", bins: &["codex"], apps: &["Codex.app"], dirs: &[".codex"], model: ModelAt::CodexToml },
];

pub(crate) fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default()
}

/// Folders a GUI app does not get in its PATH but where CLIs usually live.
fn bin_dirs() -> Vec<PathBuf> {
    let h = home();
    let mut v: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        v.push(d.into());
    }
    for d in [".local/bin", ".npm-global/bin", ".bun/bin", ".volta/bin", ".cargo/bin", ".claude/local", ".opencode/bin", "bin"] {
        v.push(h.join(d));
    }
    if let Ok(rd) = fs::read_dir(h.join(".nvm/versions/node")) {
        for e in rd.flatten() {
            v.push(e.path().join("bin"));
        }
    }
    v
}

pub fn which(bin: &str) -> Option<PathBuf> {
    bin_dirs().into_iter().map(|d| d.join(bin)).find(|p| p.is_file())
}

pub fn path_env() -> String {
    std::env::join_paths(bin_dirs()).map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
}

pub(crate) fn detected(c: &Client) -> bool {
    let h = home();
    c.bins.iter().any(|b| which(b).is_some())
        || c.apps.iter().any(|a| Path::new("/Applications").join(a).exists() || h.join("Applications").join(a).exists())
        || c.dirs.iter().any(|d| h.join(d).is_dir())
}

/// What the tool should run: this binary, pinned to this brain.
pub fn command(vault: &Path) -> (String, Vec<String>) {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "pirot".into());
    (exe, vec!["--vault".into(), vault.to_string_lossy().to_string(), "mcp".into()])
}

/* ------------------------------------------------------------ file helpers */

pub(crate) fn backup(vault: &Path, id: &str, file: &Path) {
    if !file.exists() {
        return;
    }
    let dir = vault.join(".pirot/backups");
    let dst = dir.join(format!("{id}-{}", file.file_name().unwrap_or_default().to_string_lossy()));
    if !dst.exists() {
        let _ = fs::create_dir_all(&dir);
        let _ = fs::copy(file, dst);
    }
}

pub(crate) fn write_atomic(file: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = file.parent() {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = file.with_extension("pirot-tmp");
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    fs::rename(&tmp, file).map_err(|e| e.to_string())
}

pub(crate) fn read_json(file: &Path) -> Result<Value, String> {
    match fs::read_to_string(file) {
        Ok(s) if s.trim().is_empty() => Ok(json!({})),
        Ok(s) => serde_json::from_str(&s).map_err(|_| format!("{} is not valid JSON, so Pirot left it alone.", file.display())),
        Err(_) => Ok(json!({})),
    }
}

pub(crate) fn write_json(file: &Path, v: &Value) -> Result<(), String> {
    write_atomic(file, &(serde_json::to_string_pretty(v).unwrap() + "\n"))
}

/// Object at `key` inside `v`, created when missing.
pub(crate) fn obj<'a>(v: &'a mut Value, key: &str) -> Result<&'a mut Map<String, Value>, String> {
    let o = v.as_object_mut().ok_or("config is not a JSON object")?;
    let e = o.entry(key.to_string()).or_insert_with(|| json!({}));
    if !e.is_object() {
        *e = json!({});
    }
    Ok(e.as_object_mut().unwrap())
}

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Remove `[mcp_servers.pirot]` and its sub-tables from a TOML text.
fn toml_strip(text: &str) -> (String, bool) {
    let head = format!("[mcp_servers.{NAME}]");
    let sub = format!("[mcp_servers.{NAME}.");
    let mut out = Vec::new();
    let (mut skip, mut found) = (false, false);
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            skip = t == head || t.starts_with(&sub);
            found |= skip;
        }
        if !skip {
            out.push(line);
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    (out.join("\n") + "\n", found)
}

/* ------------------------------------------------------------ registration */

/// The command an existing Pirot entry runs, if there is one.
pub(crate) fn entry(c: &Client) -> Option<String> {
    let file = home().join(c.file);
    match c.fmt {
        Fmt::CodexToml => {
            let text = fs::read_to_string(&file).ok()?;
            let head = format!("[mcp_servers.{NAME}]");
            let mut inside = false;
            for line in text.lines() {
                let t = line.trim();
                if t.starts_with('[') {
                    inside = t == head;
                } else if inside && t.starts_with("command") {
                    return Some(t.split_once('=')?.1.trim().trim_matches('"').replace("\\\\", "\\"));
                }
            }
            if text.contains(&head) { Some(String::new()) } else { None }
        }
        _ => {
            let v = read_json(&file).ok()?;
            let e = v.pointer(&format!("/mcpServers/{NAME}"))?;
            Some(match e.get("command") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(a)) => a.first().and_then(Value::as_str).unwrap_or("").to_string(),
                _ => String::new(),
            })
        }
    }
}

fn connect(vault: &Path, c: &Client) -> Result<(), String> {
    let (exe, args) = command(vault);
    let file = home().join(c.file);
    backup(vault, c.id, &file);
    match c.fmt {
        Fmt::ClaudeCode => {
            if let Some(bin) = which("claude") {
                // the official way: Claude Code owns ~/.claude.json and rewrites it often
                let run = |a: &[&str]| Command::new(&bin).args(a).env("PATH", path_env()).output();
                let _ = run(&["mcp", "remove", NAME, "-s", "user"]);
                let mut a = vec!["mcp", "add", NAME, "-s", "user", "--", &exe];
                a.extend(args.iter().map(String::as_str));
                let o = run(&a).map_err(|e| format!("could not run claude: {e}"))?;
                if o.status.success() {
                    return Ok(());
                }
                let msg = String::from_utf8_lossy(&o.stderr).trim().to_string();
                if !file.exists() {
                    return Err(if msg.is_empty() { "claude mcp add failed".into() } else { msg });
                }
            }
            let mut v = read_json(&file)?;
            obj(&mut v, "mcpServers")?.insert(NAME.into(), json!({"type": "stdio", "command": exe, "args": args, "env": {}}));
            write_json(&file, &v)
        }
        Fmt::CodexToml => {
            let text = fs::read_to_string(&file).unwrap_or_default();
            let (mut text, _) = toml_strip(&text);
            if text.trim().is_empty() {
                text.clear();
            } else {
                text.push('\n');
            }
            let list = args.iter().map(|a| toml_str(a)).collect::<Vec<_>>().join(", ");
            text += &format!("[mcp_servers.{NAME}]\ncommand = {}\nargs = [{list}]\n", toml_str(&exe));
            write_atomic(&file, &text)
        }
    }
}

fn disconnect(vault: &Path, c: &Client) -> Result<(), String> {
    let file = home().join(c.file);
    if entry(c).is_none() {
        return Ok(());
    }
    backup(vault, c.id, &file);
    match c.fmt {
        Fmt::ClaudeCode => {
            if let Some(bin) = which("claude") {
                let o = Command::new(&bin).args(["mcp", "remove", NAME, "-s", "user"]).env("PATH", path_env()).output();
                if o.is_ok_and(|o| o.status.success()) {
                    return Ok(());
                }
            }
            let mut v = read_json(&file)?;
            obj(&mut v, "mcpServers")?.remove(NAME);
            write_json(&file, &v)
        }
        Fmt::CodexToml => {
            let (text, _) = toml_strip(&fs::read_to_string(&file).unwrap_or_default());
            write_atomic(&file, &text)
        }
    }
}

/* ------------------------------------------------------------ models */

fn model_of(c: &Client) -> Option<String> {
    match c.model {
        ModelAt::Json(f, ptr) => read_json(&home().join(f)).ok()?.pointer(ptr).and_then(Value::as_str).map(String::from),
        ModelAt::CodexToml => {
            let text = fs::read_to_string(home().join(c.file)).ok()?;
            for line in text.lines() {
                let t = line.trim();
                if t.starts_with('[') {
                    break;
                }
                if let Some((k, v)) = t.split_once('=') {
                    if k.trim() == "model" {
                        return Some(v.trim().trim_matches('"').to_string());
                    }
                }
            }
            None
        }
    }
}

/// Models the tool offers. Read from the tool's own cache where it keeps one.
fn models_of(c: &Client) -> Vec<Value> {
    let m = |id: &str, label: &str| json!({"id": id, "label": label});
    match c.id {
        "claude-code" => vec![
            m("opus", "Opus (latest)"),
            m("sonnet", "Sonnet (latest)"),
            m("haiku", "Haiku (latest)"),
            m("claude-fable-5-2", "Fable 5.2"),
            m("claude-opus-5-5", "Opus 5.5"),
            m("claude-sonnet-5-5", "Sonnet 5.5"),
            m("claude-haiku-5-5", "Haiku 5.5"),
        ],
        "codex" => {
            let v = read_json(&home().join(".codex/models_cache.json")).unwrap_or(json!({}));
            v.get("models")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter(|x| x.get("visibility").and_then(Value::as_str) != Some("hide"))
                        .filter_map(|x| {
                            let id = x.get("slug").and_then(Value::as_str)?;
                            Some(m(id, x.get("display_name").and_then(Value::as_str).unwrap_or(id)))
                        })
                        .collect()
                })
                .unwrap_or_default()
        }
        _ => vec![],
    }
}

fn set_model(vault: &Path, c: &Client, model: &str) -> Result<(), String> {
    let model = model.trim();
    match c.model {
        ModelAt::Json(f, ptr) => {
            let file = home().join(f);
            backup(vault, &format!("{}-model", c.id), &file);
            let mut v = read_json(&file)?;
            // pointers are one or two levels deep: "/model" or "/model/name"
            let parts: Vec<&str> = ptr.trim_start_matches('/').split('/').collect();
            let last = parts[parts.len() - 1];
            let target: &mut Map<String, Value> = if parts.len() == 1 {
                v.as_object_mut().ok_or("config is not a JSON object")?
            } else {
                obj(&mut v, parts[0])?
            };
            if model.is_empty() {
                target.remove(last);
            } else {
                target.insert(last.into(), json!(model));
            }
            write_json(&file, &v)
        }
        ModelAt::CodexToml => {
            let file = home().join(c.file);
            backup(vault, c.id, &file);
            let text = fs::read_to_string(&file).unwrap_or_default();
            let mut lines: Vec<String> = text.lines().map(String::from).collect();
            let top = lines.iter().position(|l| l.trim().starts_with('[')).unwrap_or(lines.len());
            let at = lines[..top].iter().position(|l| l.split_once('=').is_some_and(|(k, _)| k.trim() == "model"));
            match (at, model.is_empty()) {
                (Some(i), true) => {
                    lines.remove(i);
                }
                (Some(i), false) => lines[i] = format!("model = {}", toml_str(model)),
                (None, false) => lines.insert(0, format!("model = {}", toml_str(model))),
                (None, true) => {}
            }
            write_atomic(&file, &(lines.join("\n") + "\n"))
        }
    }
}

/* ------------------------------------------------------------ public api */

/// Which tool an agent name in the activity log belongs to. MCP clients name themselves
/// ("codex-mcp-client", "claude-ai", "Visual Studio Code"…); the shell side uses our ids.
pub fn id_of(who: &str) -> Option<&'static str> {
    let w = who.to_lowercase();
    let has = |k: &str| w.contains(k);
    Some(if has("claude-code") || has("claude code") {
        "claude-code"
    } else if has("claude") {
        "claude-desktop"
    } else if has("codex") {
        "codex"
    } else if has("gemini") {
        "gemini"
    } else if has("opencode") {
        "opencode"
    } else if has("cursor") {
        "cursor"
    } else if has("windsurf") || has("codeium") {
        "windsurf"
    } else if has("visual studio code") || has("vscode") || has("copilot") {
        "vscode"
    } else if has("lm studio") || has("lm-studio") || has("lmstudio") {
        "lmstudio"
    } else {
        return None;
    })
}


/// Last use and calls in the past 24 h, per tool, from the activity log.
fn usage(vault: &Path) -> std::collections::HashMap<&'static str, (u64, usize, usize)> {
    let (ev, _) = crate::activity::read(vault, None, 5000);
    let day = crate::activity::now_ms().saturating_sub(86_400_000);
    let mut m: std::collections::HashMap<&'static str, (u64, usize, usize)> = Default::default();
    for e in ev {
        let Some(id) = e.get("who").and_then(Value::as_str).and_then(id_of) else { continue };
        let t = e.get("t").and_then(Value::as_u64).unwrap_or(0);
        let tok = e.get("tok").and_then(Value::as_u64).unwrap_or(0) as usize;
        let u = m.entry(id).or_default();
        u.0 = u.0.max(t);
        if t > day {
            u.1 += 1;
            u.2 += tok;
        }
    }
    m
}

/// Light status for the sidebar: no model lookups, safe to poll.
pub fn live(vault: &Path) -> Value {
    let u = usage(vault);
    let items: Vec<Value> = CLIENTS
        .iter()
        .filter_map(|c| {
            let connected = entry(c).is_some();
            let (last, calls, tok) = u.get(c.id).copied().unwrap_or_default();
            (connected || last > 0).then(|| json!({"id": c.id, "name": c.name, "kind": c.kind, "connected": connected, "last_seen": last, "calls_24h": calls, "tokens_24h": tok, "via": crate::shell::channels(c.id, connected)}))
        })
        .collect();
    json!({"clients": items, "now": crate::activity::now_ms()})
}

fn find(id: &str) -> Result<&'static Client, String> {
    CLIENTS.iter().find(|c| c.id == id).ok_or_else(|| format!("unknown AI tool: {id}"))
}

pub fn list(vault: &Path, cfg: &Config) -> Value {
    let (exe, _) = command(vault);
    let u = usage(vault);
    let items: Vec<Value> = CLIENTS
        .iter()
        .map(|c| {
            let e = entry(c);
            json!({
                "id": c.id, "name": c.name, "kind": c.kind,
                "installed": detected(c),
                "connected": e.is_some(),
                "current": e.as_deref() == Some(exe.as_str()),
                "off": cfg.ai_off.iter().any(|x| x == c.id),
                "file": home().join(c.file).to_string_lossy(),
                "model": model_of(c),
                "model_in_app": false,
                "models": models_of(c),
                "last_seen": u.get(c.id).map(|x| x.0).unwrap_or(0),
                "calls_24h": u.get(c.id).map(|x| x.1).unwrap_or(0),
                "tokens_24h": u.get(c.id).map(|x| x.2).unwrap_or(0),
                "via": crate::shell::channels(c.id, e.is_some()),
            })
        })
        .collect();
    json!({"clients": items, "auto": cfg.auto_connect, "now": crate::activity::now_ms()})
}

pub fn set_connected(vault: &Path, id: &str, on: bool) -> Result<(), String> {
    let c = find(id)?;
    if on { connect(vault, c) } else { disconnect(vault, c) }
}

pub fn model(vault: &Path, id: &str, m: &str) -> Result<(), String> {
    set_model(vault, find(id)?, m)
}

/// Register Pirot with every installed tool the user has not turned off.
/// Entries that point at an old copy of the app are updated. Returns the names newly connected.
pub fn auto(vault: &Path, cfg: &Config) -> Vec<String> {
    if !cfg.auto_connect {
        return vec![];
    }
    let (exe, _) = command(vault);
    let mut done = vec![];
    for c in CLIENTS {
        if cfg.ai_off.iter().any(|x| x == c.id) || !detected(c) {
            continue;
        }
        let e = entry(c);
        if e.as_deref() == Some(exe.as_str()) {
            continue;
        }
        // a dev build (cargo run) never takes over an entry that points at a working app
        if !exe.contains(".app/") && e.as_deref().is_some_and(|p| Path::new(p).exists()) {
            continue;
        }
        if connect(vault, c).is_ok() && e.is_none() {
            done.push(c.name.to_string());
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_block_is_replaced_not_duplicated() {
        let src = "model = \"x\"\n\n[mcp_servers.other]\ncommand = \"a\"\n\n[mcp_servers.pirot]\ncommand = \"old\"\n\n[mcp_servers.pirot.env]\nA = \"1\"\n\n[plugins.x]\nenabled = true\n";
        let (out, found) = toml_strip(src);
        assert!(found);
        assert!(!out.contains("pirot"));
        assert!(out.contains("[mcp_servers.other]") && out.contains("[plugins.x]"));
    }
}
