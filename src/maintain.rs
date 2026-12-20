//! Maintenance by the user's own AI. Pirot never calls a model itself: it starts the Claude Code
//! or Codex the user already has, in non-interactive mode, with a short task list. The AI can only
//! use the `pirot` command, and everything it saves waits in Review (PIROT_REVIEW=all).
//!
//! Before: a snapshot. After: a self-test against that snapshot; if the brain got worse, the app
//! shows Keep / Roll back. Every run leaves a report in `.pirot/maintenance/`.
//!
//! Spending only leftover limit: Pirot can't read a plan's remaining quota, so it stays out of the
//! way instead. A scheduled run starts only inside the night window, only when no AI used the brain
//! for 45 minutes, at most every `maint_every_days`, and is stopped after `maint_minutes`.

use crate::brain::Brain;
use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Run {
    pub t: u64,
    pub tool: String,
    pub minutes: f32,
    pub tasks: usize,
    pub proposals: usize,
    pub snapshot: String,
    pub selftest: Option<crate::selftest::Report>,
    pub status: String,
    pub summary: String,
}

/// The work for one run, most useful first. Kept small: one run should stay well under 20 minutes.
pub fn tasks(b: &Brain) -> Vec<String> {
    let cfg = Config::load(&b.root);
    let mut v = vec![];
    for i in crate::health::check(b, &cfg) {
        let what = match i.code {
            "LINK_BROKEN" => "These links point nowhere. For each, find the note that was meant (pirot search) and save a corrected append, or save the missing note if you know its content",
            "SCHEMA_MISSING_FIELD" => "These notes lack fields. Read each and save a new version with --supersedes and the missing summary/tags/fields",
            "DUPLICATE" => "These notes say the same thing. Propose one merged note with --supersedes for both",
            "SUPERSEDED_LINKED" => "These notes link to replaced notes. Append a line pointing to the replacement",
            "TERM_NO_DEFINITION" | "LESSON_NO_SCOPE" | "OPEN_NO_PROJECT" => "These notes miss a key field. Save a corrected version with --supersedes",
            _ => continue,
        };
        v.push(format!("{what}:\n{}", i.plan.iter().take(6).map(|p| format!("  - {p}")).collect::<Vec<_>>().join("\n")));
    }
    let weak: Vec<String> = crate::index::islands(b).into_iter().filter(|g| g.members.len() >= 4).take(4).map(|g| format!("  - {} {} ({})", g.key, g.name, g.desc)).collect();
    if !weak.is_empty() {
        v.push(format!(
            "Describe these islands in one plain sentence each (what they are about and when to open them), with: pirot island describe <key> \"sentence\"\n{}",
            weak.join("\n")
        ));
    }
    let gaps: Vec<String> = crate::negcache::gaps(b).into_iter().take(5).map(|g| format!("  - \"{}\" (asked {}×)", g.q, g.n)).collect();
    if !gaps.is_empty() {
        v.push(format!("AIs asked these and found nothing. If linked folders (pirot search) or notes answer one, save a short note for it; otherwise skip it:\n{}", gaps.join("\n")));
    }
    v.truncate(6);
    v
}

pub fn prompt(b: &Brain, tasks: &[String], cmd: &str) -> String {
    format!(
        "You are maintaining the user's Pirot Brain, their local long-term memory ({} notes). Work only through the `{cmd}` command \
(run `{cmd} help` for usage). Do not edit or delete files directly. Everything you save waits for the user's review, so save only \
what you checked: read a note before you change it (`{cmd} peek <id>`, `{cmd} read <id> -s \"section\"`). Change a note by saving a \
new version with --supersedes \"Old title\". At most 10 saves. Skip a task rather than guess.\n\nTasks:\n{}\n\nWhen done, print three lines: \
what you saved, what you skipped and why, what the user should look at first.",
        b.notes.iter().filter(|n| !n.src).count(),
        tasks.iter().enumerate().map(|(i, t)| format!("{}. {t}", i + 1)).collect::<Vec<_>>().join("\n")
    )
}

/// The AI to use: the one set in Settings, else Claude Code, else Codex. With its binary.
pub fn tool(cfg: &Config) -> Option<(&'static str, std::path::PathBuf)> {
    let want: &[&'static str] = match cfg.maint_tool.as_str() {
        "codex" => &["codex"],
        "claude-code" => &["claude-code"],
        _ => &["claude-code", "codex"],
    };
    want.iter().find_map(|&id| {
        let bin = if id == "codex" { "codex" } else { "claude" };
        crate::clients::which(bin).map(|p| (id, p))
    })
}

fn in_window(w: &str) -> bool {
    let Some((a, z)) = w.split_once('-') else { return true };
    let (Ok(a), Ok(z)) = (a.trim().parse::<u32>(), z.trim().parse::<u32>()) else { return true };
    let h: u32 = Command::new("date").arg("+%H").output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok()).unwrap_or(3);
    if a <= z { (a..z).contains(&h) } else { h >= a || h < z }
}

/// Why a scheduled run should not start now, if it shouldn't.
pub fn not_now(vault: &Path, cfg: &Config) -> Option<String> {
    if !cfg.maint_on {
        return Some("maintenance is off".into());
    }
    if tool(cfg).is_none() {
        return Some("neither Claude Code nor Codex is installed".into());
    }
    let now = crate::activity::now_ms();
    if now.saturating_sub(cfg.maint_last) < cfg.maint_every_days.max(1) * 86_400_000 {
        return Some("ran recently".into());
    }
    if !in_window(&cfg.maint_window) {
        return Some(format!("outside {}h", cfg.maint_window));
    }
    let (ev, _) = crate::activity::read(vault, None, 50);
    if ev.iter().any(|e| e["who"].as_str().is_some_and(|w| w != "you" && w != "terminal" && w != "pirot") && now.saturating_sub(e["t"].as_u64().unwrap_or(0)) < 45 * 60_000) {
        return Some("an AI used the brain in the last 45 minutes".into());
    }
    None
}

fn reports_dir(b: &Brain) -> std::path::PathBuf {
    b.root.join(".pirot/maintenance")
}

pub fn history(b: &Brain) -> Vec<Run> {
    let mut v: Vec<Run> = fs::read_dir(reports_dir(b)).into_iter().flatten().flatten().filter_map(|e| fs::read_to_string(e.path()).ok().and_then(|t| serde_json::from_str(&t).ok())).collect();
    v.sort_by_key(|r| std::cmp::Reverse(r.t));
    v
}

/// One run. `plan` only prints what it would do.
pub fn run(vault: &Path, plan: bool) -> Result<String, String> {
    let mut b = Brain::open(vault).map_err(|e| e.to_string())?;
    let mut cfg = Config::load(vault);
    let ts = tasks(&b);
    let Some((id, bin)) = tool(&cfg) else { return Err("maintenance needs Claude Code or Codex installed".into()) };
    let cmd = crate::shell::cli_name();
    if plan {
        return Ok(format!("would run {id} ({}) for at most {} min with {} task(s):\n\n{}", bin.display(), cfg.maint_minutes, ts.len(), prompt(&b, &ts, &cmd)));
    }
    if ts.is_empty() {
        cfg.maint_last = crate::activity::now_ms();
        let _ = cfg.save(vault);
        return Ok("nothing to maintain: the brain is in order".into());
    }
    let snap = crate::snapshot::take(&b, &format!("before maintenance by {id}"))?;
    cfg.maint_last = crate::activity::now_ms(); // claimed now, so a second scheduler can't start too
    let _ = cfg.save(vault);
    let before = crate::inbox::count(vault);
    let t0 = Instant::now();
    let p = prompt(&b, &ts, &cmd);
    let mut c = if id == "codex" {
        let mut c = Command::new(&bin);
        c.args(["exec", "--skip-git-repo-check", "-s", "workspace-write", &p]);
        c
    } else {
        let mut c = Command::new(&bin);
        c.args(["-p", &p, "--allowedTools", &format!("Bash({cmd}:*)"), "--max-turns", "40"]);
        c
    };
    c.current_dir(vault)
        .env("PATH", crate::clients::path_env())
        .env("PIROT_AGENT", id)
        .env("PIROT_REVIEW", "all")
        .env("PIROT_SESSION", format!("maintenance-{}", crate::activity::now_ms()))
        .env("PIROT_VAULT", vault)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::activity::log(vault, "pirot", "maintain", &format!("started {id}"), &[], 0);
    let mut child = c.spawn().map_err(|e| format!("could not start {id}: {e}"))?;
    let out = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut o) = out {
            use std::io::Read;
            let _ = o.read_to_string(&mut s);
        }
        s
    });
    let limit = Duration::from_secs(cfg.maint_minutes.clamp(2, 120) * 60);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break if s.success() { "done" } else { "failed" },
            Ok(None) if t0.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                break "stopped at the time limit";
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(500)),
            Err(_) => break "failed",
        }
    };
    let text = reader.join().unwrap_or_default();
    let summary: String = text.lines().filter(|l| !l.trim().is_empty()).rev().take(3).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
    let st = crate::selftest::run(&mut b, Some(&snap));
    let r = Run {
        t: crate::activity::now_ms(),
        tool: id.into(),
        minutes: t0.elapsed().as_secs_f32() / 60.0,
        tasks: ts.len(),
        proposals: crate::inbox::count(vault).saturating_sub(before),
        snapshot: snap.name.clone(),
        selftest: Some(st.clone()),
        status: status.into(),
        summary: summary.chars().take(600).collect(),
    };
    fs::create_dir_all(reports_dir(&b)).map_err(|e| e.to_string())?;
    fs::write(reports_dir(&b).join(format!("{}.json", r.t)), serde_json::to_string_pretty(&r).unwrap()).map_err(|e| e.to_string())?;
    cfg = Config::load(vault);
    cfg.maint_last = r.t;
    let _ = cfg.save(vault);
    crate::activity::log(vault, "pirot", "maintain", &format!("{id} {status}: {} proposal(s)", r.proposals), &[], 0);
    Ok(format!("{id} {status} after {:.1} min: {} proposal(s) wait in Review.\n{}", r.minutes, r.proposals, crate::selftest::text(&st)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_come_from_health_and_the_prompt_limits_the_ai() {
        let dir = std::env::temp_dir().join(format!("pirot-maint-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("A.md"), "# A\n\nSee [[Missing note]].\n").unwrap();
        let b = Brain::open(&dir).unwrap();
        let t = tasks(&b);
        assert!(t[0].contains("Missing note"), "{t:?}");
        let p = prompt(&b, &t, "pirot");
        assert!(p.contains("waits for the user's review") && p.contains("At most 10 saves") && p.contains("--supersedes"));
        let cfg = Config { maint_on: false, ..Config::default() };
        assert_eq!(not_now(&dir, &cfg).as_deref(), Some("maintenance is off"));
        assert!(in_window("0-24"));
        let _ = fs::remove_dir_all(dir);
    }
}
