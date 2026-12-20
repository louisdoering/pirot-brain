//! Pirot Brain – a tiny, fast, local "bird brain" for humans and AI agents.

mod activity;
mod agent;
mod clients;
mod config;
mod sources;
mod brain;
mod gui;
mod mcp;
mod project;
mod shell;
mod schema;
mod gate;
mod inbox;
mod health;
mod index;
mod embed;
mod negcache;
mod glossary;
mod relations;
mod worklist;
mod packs;
mod snapshot;
mod selftest;
mod maintain;
mod weekly;
mod seed;
mod server;
mod text;

use brain::Brain;
use std::io::Read;
use std::path::PathBuf;

const HELP: &str = r#"pirot - Pirot Brain, a local second brain for you and your AI

AI agents: run `pirot connect` to connect yourself, then `pirot start`.

USAGE  pirot [--vault DIR] <command> [args]

  app                               Open the desktop app (default)
  serve [--port 7777] [--no-open]   Run the app in a browser instead
  mcp                               MCP server over stdio (for Claude, Codex, ...)
  init [DIR]                        Create a brain with starter memories
  start                             Briefing for an AI: project, open items, lessons, last handoff

 find
  ask <task..> [-b 600]             What the brain knows, with path, certainty and why (also: ctx)
  map                               Top level: islands (topics), one line each
  open <island|id>                  One level down: an island's notes, or a note's outline
  peek <id|title>                   Outline with tokens per section
  read <id|title> [--full|--sum] [-s section] [-b 800]
  search <words..> [-k 6]           Hits: id title · snippet   (#tag filters)
  links <id|title> [-d 1]           Neighbours in the graph
  rel [id] [--kind depends_on]      Typed relations (kind:: [[Title]] in a note)
  timeline [words..]                What was decided or learned when, and what replaced what
  terms                             The glossary

 save
  save <title> [text|stdin] --type fact|decision|entity|problem|lesson|term|open
       -s "one sentence" -t a,b [-c 0.8] [--supersedes "Old"] [-f key=value] [--untrusted]
  fact <text>                       A fact about the project in this folder
  todo add|list|done|doing|drop     Open items (add: --priority high --due 2027-01-31)
  lesson add|list|show              Lessons (add: "rule" --applies-to "…" --evidence "…")
  handoff <text>                    What you did and what's next, for the next AI here

 care
  doctor [--json]                   Connections and brain health with error codes
  heal [--plan] [--explain CODE]    Fix what is safe to fix (backups first)
  index                             Rebuild islands (and meaning search, if turned on)
  connect [claude-code|codex|all] [--off]
                                    Connect an AI (MCP, instructions, start briefing). Run by
                                    an AI without a name, it connects that AI.
  link <folder> · sync · stats

Brain folder: --vault, else $PIROT_VAULT, else ~/PirotBrain"#;

fn default_vault() -> PathBuf {
    if let Ok(v) = std::env::var("PIROT_VAULT") {
        return PathBuf::from(v);
    }
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("PirotBrain")
}

fn flag(args: &mut Vec<String>, names: &[&str]) -> Option<String> {
    let p = args.iter().position(|a| names.contains(&a.as_str()))?;
    args.remove(p);
    if p < args.len() { Some(args.remove(p)) } else { None }
}

fn switch(args: &mut Vec<String>, names: &[&str]) -> bool {
    match args.iter().position(|a| names.contains(&a.as_str())) {
        Some(p) => {
            args.remove(p);
            true
        }
        None => false,
    }
}

fn open(vault: &PathBuf) -> Brain {
    let fresh = !vault.exists()
        || std::fs::read_dir(vault).map(|d| d.flatten().all(|e| e.file_name().to_string_lossy().starts_with('.'))).unwrap_or(true);
    if fresh {
        seed::write(vault);
    }
    Brain::open(vault).unwrap_or_else(|e| {
        eprintln!("vault {}: {e}", vault.display());
        std::process::exit(1)
    })
}

/// Run one agent tool from the shell, logged like an MCP call so the app shows it.
fn cli(vault: &PathBuf, tool: &str, a: serde_json::Value) {
    let mut b = open(vault);
    let budget = config::Config::load(vault).budget;
    match agent::dispatch(&mut b, &project::detect_agent(), tool, &a, budget) {
        Ok(t) => println!("{t}"),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let vault = flag(&mut args, &["--vault", "-V"]).map(PathBuf::from).unwrap_or_else(default_vault);
    // Finder passes "-psn_…" when a .app is opened; with no command the desktop window starts.
    args.retain(|a| !a.starts_with("-psn"));
    if args.is_empty() {
        args.push("gui".into());
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "gui" | "app" => {
            gui::run(open(&vault));
        }
        "serve" => {
            let port = flag(&mut args, &["--port", "-p"]).and_then(|p| p.parse().ok()).unwrap_or(7777);
            let no_open = switch(&mut args, &["--no-open"]);
            server::run(open(&vault), port, !no_open);
        }
        "mcp" => mcp::run(open(&vault)),
        "init" => {
            let dir = args.first().map(PathBuf::from).unwrap_or(vault);
            seed::write(&dir);
            println!("brain ready: {}", dir.display());
        }
        "start" => {
            let hook = switch(&mut args, &["--hook"]);
            let mut cwd = std::env::current_dir().unwrap_or_default();
            if hook {
                // hooks get JSON on stdin with the session's working directory
                let mut input = String::new();
                let _ = std::io::stdin().read_to_string(&mut input);
                if let Some(c) = serde_json::from_str::<serde_json::Value>(&input).ok().and_then(|v| v.get("cwd").and_then(|c| c.as_str()).map(PathBuf::from)) {
                    cwd = c;
                }
            }
            let b = open(&vault);
            let cfg = config::Config::load(&vault);
            let exe = shell::cli_name();
            println!("{}", project::start(&b, &cfg, &cwd, project::Via::Shell(exe)));
            activity::log(&vault, &project::detect_agent(), "start", &cwd.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), &[], 0);
        }
        "ctx" | "context" | "ask" => {
            let budget = flag(&mut args, &["-b", "--budget"]).and_then(|v| v.parse().ok()).unwrap_or(600);
            cli(&vault, "brain_ask", serde_json::json!({"q": args.join(" "), "budget": budget}));
        }
        "map" => cli(&vault, "brain_map", serde_json::json!({})),
        "open" | "o" => cli(&vault, "brain_open", serde_json::json!({"id": args.join(" ")})),
        "peek" | "p" => cli(&vault, "brain_peek", serde_json::json!({"id": args.join(" ")})),
        "rel" | "relations" => {
            let kind = flag(&mut args, &["--kind", "-k"]);
            cli(&vault, "brain_rel", serde_json::json!({"id": args.join(" "), "kind": kind}));
        }
        "timeline" | "when" => cli(&vault, "brain_timeline", serde_json::json!({"q": args.join(" ")})),
        "open-items" | "todo" | "openitem" => run_open(&vault, args),
        "lesson" | "lessons" => run_lesson(&vault, args),
        "pack" | "packs" => {
            let sub = if args.is_empty() { "list".to_string() } else { args.remove(0) };
            let budget = flag(&mut args, &["-b", "--budget"]).and_then(|v| v.parse().ok()).unwrap_or(600);
            match sub.as_str() {
                "add" => cli(&vault, "brain_pack", serde_json::json!({"add": args.join(" "), "budget": budget})),
                "drop" | "rm" => cli(&vault, "brain_pack", serde_json::json!({"drop": args.join(" ")})),
                _ => cli(&vault, "brain_pack", serde_json::json!({})),
            }
        }
        "maintain" | "maintenance" => {
            let plan = switch(&mut args, &["--plan", "--dry-run"]);
            let scheduled = switch(&mut args, &["--scheduled"]);
            if scheduled {
                if let Some(why) = maintain::not_now(&vault, &config::Config::load(&vault)) {
                    println!("not now: {why}");
                    return;
                }
            }
            match maintain::run(&vault, plan) {
                Ok(t) => println!("{t}"),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        "snapshot" | "snap" => {
            let sub = if args.is_empty() { "list".to_string() } else { args.remove(0) };
            let mut b = open(&vault);
            let r = match sub.as_str() {
                "take" | "new" => snapshot::take(&b, &args.join(" ")).map(|m| format!("snapshot {} ({} notes, health {})", m.name, m.files, m.score)),
                "diff" => snapshot::diff(&b, &args.join(" ")).map(|(a, c, g)| format!("since then: {} new, {} changed, {} gone
{}", a.len(), c.len(), g.len(), a.iter().map(|f| format!("+ {f}")).chain(c.iter().map(|f| format!("~ {f}"))).chain(g.iter().map(|f| format!("- {f}"))).collect::<Vec<_>>().join("\n"))),
                "rollback" => snapshot::rollback(&mut b, &args.join(" ")),
                _ => Ok(snapshot::list(&b).iter().map(|m| format!("{} · {} notes · health {} · {}", m.name, m.files, m.score, m.why)).collect::<Vec<_>>().join("\n")),
            };
            match r {
                Ok(t) => println!("{}", if t.is_empty() { "no snapshots yet: pirot snapshot take".into() } else { t }),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        "selftest" => {
            let mut b = open(&vault);
            let before = snapshot::list(&b).into_iter().next();
            println!("{}", selftest::text(&selftest::run(&mut b, before.as_ref())));
        }
        "eval" => {
            let b = open(&vault);
            if args.first().map(String::as_str) == Some("add") && args.len() >= 3 {
                match selftest::add_case(&b, &args[1], &args[2..].join(" ")) {
                    Ok(t) => println!("{t}"),
                    Err(e) => eprintln!("{e}"),
                }
            } else {
                match selftest::eval(&b) {
                    Some(e) => println!("eval {}/{} pass{}", e.passed, e.total, e.failed.iter().map(|f| format!("\n- {f}")).collect::<String>()),
                    None => println!("no eval questions. Add one: pirot eval add \"how do we release\" \"Release checklist\""),
                }
            }
        }
        "island" => {
            let b = open(&vault);
            if args.first().map(String::as_str) == Some("describe") && args.len() >= 3 {
                let who = project::detect_agent();
                match index::set_desc(&b, &args[1], &args[2..].join(" "), &who) {
                    Ok(()) => println!("ok: {} described", args[1]),
                    Err(e) => eprintln!("{e}"),
                }
            } else {
                eprintln!("usage: pirot island describe <key> \"one sentence\"");
            }
        }
        "review" | "week" => {
            let write = switch(&mut args, &["--write", "-w"]);
            let last = switch(&mut args, &["--last", "--previous"]);
            let auto = switch(&mut args, &["--auto"]);
            let mut b = open(&vault);
            if auto {
                let w = weekly::week(activity::now_ms(), true);
                let (ev, _) = activity::read(&vault, None, 2000);
                if !ev.iter().any(|e| e["t"].as_u64().is_some_and(|t| t >= w.from && t < w.to)) {
                    return; // a quiet week gets no note
                }
            }
            if write || auto {
                match weekly::write(&mut b, last || auto) {
                    Ok((t, true)) => println!("ok: Reviews/{t}.md"),
                    Ok((t, false)) => println!("{t} is already written (Reviews/{t}.md)"),
                    Err(e) => eprintln!("{e}"),
                }
            } else {
                let w = weekly::week(activity::now_ms(), last);
                println!("# {}\n\n{}", w.title, weekly::body(&b, &w).trim_end());
            }
        }
        "terms" | "glossary" => cli(&vault, "brain_terms", serde_json::json!({})),
        "index" => {
            let b = open(&vault);
            let cfg = config::Config::load(&vault);
            let n = index::islands(&b).len();
            match embed::build(&b, &cfg) {
                Ok(k) => println!("index ok: {n} islands, {k} note(s) embedded with {}", cfg.embed_model),
                Err(e) => println!("index ok: {n} islands. {e}"),
            }
        }
        "search" | "s" => {
            let k = flag(&mut args, &["-k"]).and_then(|v| v.parse().ok()).unwrap_or(6);
            cli(&vault, "brain_search", serde_json::json!({"q": args.join(" "), "k": k}));
        }
        "read" | "r" => {
            let budget = flag(&mut args, &["-b", "--budget"]).and_then(|v| v.parse().ok()).unwrap_or(800);
            let section = flag(&mut args, &["-s", "--section"]);
            let mode = if switch(&mut args, &["--full", "-f"]) { "full" } else if switch(&mut args, &["--sum"]) { "summary" } else { "outline" };
            cli(&vault, "brain_read", serde_json::json!({"id": args.join(" "), "mode": mode, "section": section, "budget": budget}));
        }
        "links" | "l" => {
            let d = flag(&mut args, &["-d", "--depth"]).and_then(|v| v.parse().ok()).unwrap_or(1);
            cli(&vault, "brain_links", serde_json::json!({"id": args.join(" "), "depth": d}));
        }
        "add" | "a" | "save" | "remember" => {
            let list = |v: Option<String>| v.map(|t| t.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>()).unwrap_or_default();
            let tags = list(flag(&mut args, &["-t", "--tags"]));
            let kind = flag(&mut args, &["--type", "-k"]);
            let summary = flag(&mut args, &["-s", "--summary"]);
            let conf = flag(&mut args, &["-c", "--confidence"]).and_then(|c| c.parse::<f64>().ok());
            let sup = list(flag(&mut args, &["--supersedes", "--replaces"]));
            let src = flag(&mut args, &["--source"]);
            let untrusted = switch(&mut args, &["--untrusted"]);
            let new = switch(&mut args, &["--new"]);
            let mut fields = serde_json::Map::new();
            while let Some(f) = flag(&mut args, &["-f", "--field"]) {
                if let Some((k, v)) = f.split_once('=') {
                    fields.insert(k.trim().into(), serde_json::json!(v.trim()));
                }
            }
            if args.is_empty() {
                eprintln!("save <title> [text] [--type fact|decision|entity|problem|lesson|source|overview] [-s summary] [-t tags] [-c 0.8] [--supersedes old]");
                std::process::exit(2);
            }
            let title = args.remove(0);
            let mut body = args.join(" ");
            if body.is_empty() {
                let _ = std::io::stdin().read_to_string(&mut body);
            }
            let mut a = serde_json::json!({"title": title, "body": body, "mode": if new || kind.is_some() { "create" } else { "append" }, "tags": tags, "supersedes": sup, "untrusted": untrusted, "fields": fields});
            for (k, v) in [("type", kind), ("summary", summary), ("source", src)] {
                if let Some(v) = v {
                    a[k] = serde_json::json!(v);
                }
            }
            if let Some(c) = conf {
                a["confidence"] = serde_json::json!(c);
            }
            cli(&vault, "brain_write", a);
        }
        "fact" | "handoff" => {
            let mut text = args.join(" ");
            if text.trim().is_empty() {
                let _ = std::io::stdin().read_to_string(&mut text);
            }
            if text.trim().is_empty() {
                eprintln!("{cmd} <text>");
                std::process::exit(2);
            }
            let cwd = std::env::current_dir().unwrap_or_default();
            let who = project::detect_agent();
            let r = if cmd == "fact" { project::fact(&vault, &cwd, &text) } else { project::handoff(&vault, &cwd, &who, &text) };
            match r {
                Ok(m) => {
                    activity::log(&vault, &who, if cmd == "fact" { "write" } else { "handoff" }, &text, &[], 0);
                    println!("{m}");
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
            }
        }
        "connect" => {
            let off = switch(&mut args, &["--off", "off"]);
            print!("{}", shell::connect(&vault, args.first().map(String::as_str), off));
        }
        "doctor" => {
            let as_json = switch(&mut args, &["--json"]);
            let b = open(&vault);
            let cfg = config::Config::load(&vault);
            let is = health::check(&b, &cfg);
            if as_json {
                println!("{}", serde_json::to_string_pretty(&health::json_report(&b, &is)).unwrap());
            } else {
                print!("{}\n{}", shell::doctor(&vault), health::text(&b, &is));
            }
        }
        "heal" => {
            if let Some(c) = flag(&mut args, &["--explain"]) {
                match health::explain(&c) {
                    Some(t) => println!("{t}"),
                    None => {
                        eprintln!("unknown code {c}. Known: {}", health::CODES.iter().map(|x| x.0).collect::<Vec<_>>().join(", "));
                        std::process::exit(2);
                    }
                }
                return;
            }
            let plan = switch(&mut args, &["--plan", "--dry-run"]);
            let propose = switch(&mut args, &["--propose", "--all"]);
            let mut b = open(&vault);
            let cfg = config::Config::load(&vault);
            for l in health::heal(&mut b, &cfg, plan) {
                println!("{l}");
            }
            if propose && !plan {
                let p = health::propose(&b);
                println!("{}", if p.is_empty() { "no content fixes to propose".to_string() } else { format!("{} proposal(s) wait in Review:\n{}", p.len(), p.join("\n")) });
            }
        }
        "stats" | "overview" => {
            let b = open(&vault);
            println!("{}\nbrain: {} · index {:.1} ms", agent::overview(&b), b.root.display(), b.build_ms);
        }
        "link" => {
            let mut cfg = config::Config::load(&vault);
            match sources::add(&vault, &mut cfg, &args.join(" ")) {
                Ok(s) => {
                    let r = sources::sync(&vault, &cfg.exts(), &cfg.exclude, cfg.max_file_kb, &s);
                    if let (Ok(st), Some(x)) = (&r, cfg.sources.iter_mut().find(|x| x.name == s.name)) {
                        x.files = st.files;
                        x.bytes = st.bytes;
                        x.last_sync = activity::now_ms();
                    }
                    let _ = cfg.save(&vault);
                    match r {
                        Ok(st) => println!("linked {} -> {}/{} ({} files)", s.path, sources::DIR, s.name, st.files),
                        Err(e) => eprintln!("linked, but sync failed: {e}"),
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        "sync" => {
            let mut cfg = config::Config::load(&vault);
            let (exts, ex, max) = (cfg.exts(), cfg.exclude.clone(), cfg.max_file_kb);
            for s in cfg.sources.iter_mut() {
                match sources::sync(&vault, &exts, &ex, max, s) {
                    Ok(st) => {
                        println!("{}: {} files, {} copied, {} removed", s.name, st.files, st.copied, st.removed);
                        s.files = st.files;
                        s.bytes = st.bytes;
                        s.last_sync = activity::now_ms();
                        s.error.clear();
                    }
                    Err(e) => {
                        println!("{}: {e}", s.name);
                        s.error = e;
                    }
                }
            }
            let _ = cfg.save(&vault);
        }
        "-h" | "--help" | "help" => println!("{HELP}"),
        "-v" | "--version" => println!("pirot {}", env!("CARGO_PKG_VERSION")),
        other => {
            eprintln!("unknown command: {other}\n\n{HELP}");
            std::process::exit(2);
        }
    }
}

/// `pirot todo add|list|done|doing|drop …` (also `pirot open add …`).
fn run_open(vault: &PathBuf, mut args: Vec<String>) {
    let sub = if args.is_empty() { "list".to_string() } else { args.remove(0) };
    match sub.as_str() {
        "add" | "new" => {
            let prio = flag(&mut args, &["--priority", "-p"]).unwrap_or_else(|| "normal".into());
            let due = flag(&mut args, &["--due"]);
            let tags = flag(&mut args, &["-t", "--tags"]).unwrap_or_else(|| "todo".into());
            let text = args.join(" ");
            if text.trim().is_empty() {
                eprintln!("usage: pirot todo add \"what is unresolved\" [--priority high|normal|low] [--due YYYY-MM-DD]");
                std::process::exit(2);
            }
            let title: String = text.split(['.', '\n']).next().unwrap_or(&text).chars().take(80).collect();
            let mut fields = serde_json::json!({"priority": prio, "status": "open"});
            if let Some(d) = due {
                fields["due"] = serde_json::json!(d);
            }
            let summary = if text.ends_with('.') { text.clone() } else { format!("{text}.") };
            cli(vault, "brain_write", serde_json::json!({"title": title.trim(), "body": text, "mode": "create", "type": "open", "summary": summary, "tags": tags, "fields": fields, "confidence": 0.9}));
        }
        "list" | "ls" => {
            let all = switch(&mut args, &["--all", "-a"]);
            cli(vault, "brain_todo", serde_json::json!({"all": all}));
        }
        "done" | "doing" | "drop" | "dropped" | "reopen" => {
            let to = match sub.as_str() {
                "drop" | "dropped" => "dropped",
                "reopen" => "open",
                x => x,
            };
            cli(vault, "brain_todo", serde_json::json!({"id": args.join(" "), "status": to}));
        }
        _ => {
            // `pirot open <island|note>` is navigation; reached only through `todo`
            eprintln!("usage: pirot todo add|list|done|doing|drop|reopen");
            std::process::exit(2);
        }
    }
}

/// `pirot lesson add|list|show …`
fn run_lesson(vault: &PathBuf, mut args: Vec<String>) {
    let sub = if args.is_empty() { "list".to_string() } else { args.remove(0) };
    match sub.as_str() {
        "add" | "new" => {
            let applies = flag(&mut args, &["--applies-to", "-a"]);
            let situation = flag(&mut args, &["--situation"]);
            let evidence = flag(&mut args, &["--evidence", "-e"]);
            let tags = flag(&mut args, &["-t", "--tags"]).unwrap_or_else(|| "lesson".into());
            let rule = args.join(" ");
            let Some(applies) = applies.filter(|_| !rule.trim().is_empty()) else {
                eprintln!("usage: pirot lesson add \"Rule in one sentence.\" --applies-to \"project, tech or kind of task\" [--situation \"…\"] [--evidence \"…\"]");
                std::process::exit(2);
            };
            let title: String = rule.trim_end_matches('.').chars().take(80).collect();
            let mut fields = serde_json::json!({"rule": rule, "applies_to": applies});
            let mut body = rule.clone();
            if let Some(s) = situation {
                body.push_str(&format!("\n\n## Situation\n{s}"));
                fields["situation"] = serde_json::json!(s);
            }
            if let Some(e) = evidence {
                body.push_str(&format!("\n\n## Evidence\n{e}"));
                fields["evidence"] = serde_json::json!(e);
            }
            let summary = if rule.ends_with('.') { rule.clone() } else { format!("{rule}.") };
            cli(vault, "brain_write", serde_json::json!({"title": title, "body": body, "mode": "create", "type": "lesson", "summary": summary, "tags": tags, "fields": fields}));
        }
        "list" | "ls" => cli(vault, "brain_lessons", serde_json::json!({"q": args.join(" ")})),
        "show" => cli(vault, "brain_lessons", serde_json::json!({"id": args.join(" ")})),
        _ => cli(vault, "brain_lessons", serde_json::json!({"q": format!("{sub} {}", args.join(" "))})),
    }
}
