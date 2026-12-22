//! Agent-facing operations. Every output is plain, line-oriented text:
//! no JSON envelopes, short ids, budgets everywhere -> minimal tokens.

use crate::brain::Brain;
use crate::text::{clip, compact, est_tokens};
use serde_json::Value;

pub fn search(b: &Brain, q: &str, k: usize) -> String {
    let (found, fixed) = b.find(q, k.clamp(1, 50) + 10);
    let hits: Vec<(usize, f32)> = found.into_iter().filter(|h| !crate::index::private(&b.notes[h.0])).take(k.clamp(1, 50)).collect();
    if hits.is_empty() {
        return format!("0 hits \"{q}\"");
    }
    let mut s = fixed.as_ref().map(|f| format!("nothing for \"{q}\", closest: \"{f}\"\n")).unwrap_or_default();
    let q = fixed.as_deref().unwrap_or(q);
    for (i, _) in hits {
        let n = &b.notes[i];
        s.push_str(&format!("{} {} · {}\n", n.id, n.title, b.snippet(i, q, 90)));
    }
    s.trim_end().to_string()
}

pub fn context(b: &Brain, q: &str, budget: usize) -> String {
    b.context(q, budget.clamp(50, 8000))
}

/// mode: outline (default) | full | summary. `section` picks one heading. Budget caps output.
pub fn read(b: &Brain, key: &str, mode: &str, section: Option<&str>, budget: usize) -> String {
    let Some(i) = b.resolve(key).filter(|&i| !crate::index::private(&b.notes[i])) else {
        let alt = search(b, key, 3);
        return format!("not found: {key}\ndid you mean:\n{alt}");
    };
    let n = &b.notes[i];
    let names = |v: &[usize]| v.iter().filter(|&&j| !crate::index::private(&b.notes[j])).take(12).map(|&j| format!("{}:{}", b.notes[j].id, b.notes[j].title)).collect::<Vec<_>>().join(", ");
    if let Some(sec) = section {
        let f = crate::text::fold(sec);
        let found = b.sections(i).into_iter().find(|(h, _)| crate::text::fold(h).contains(&f));
        return match found {
            Some((_, t)) => {
                let (txt, more) = clip(&compact(&t), budget);
                format!("# {} [{}] §{}\n{}{}", n.title, n.id, sec, txt, if more > 0 { format!("\n…[+{more}t]") } else { String::new() })
            }
            None => format!("no section \"{sec}\". sections: {}", n.heads.iter().map(|h| h.1.as_str()).collect::<Vec<_>>().join(" | ")),
        };
    }
    match mode {
        "full" => {
            let (txt, more) = clip(&compact(&n.body), budget);
            let mut s = format!("# {} [{}] ~{}t\n{}", n.title, n.id, n.tokens, txt);
            if more > 0 {
                s.push_str(&format!("\n…[+{more}t, use section=]"));
            }
            s
        }
        "summary" => format!("{} [{}]: {}", n.title, n.id, n.summary),
        _ => {
            let mut s = format!("# {} [{}] ~{}t\n", n.title, n.id, n.tokens);
            if !n.tags.is_empty() {
                s.push_str(&format!("tags: {}\n", n.tags.join(" ")));
            }
            if !n.summary.is_empty() {
                s.push_str(&format!("sum: {}\n", n.summary));
            }
            if n.heads.len() > 1 || n.heads.first().is_some_and(|h| h.1 != n.title) {
                let hs: Vec<String> = n.heads.iter().filter(|(l, h)| !(*l == 1 && *h == n.title)).map(|(l, h)| format!("{}{}", ">".repeat((*l as usize).saturating_sub(1)), h)).collect();
                s.push_str(&format!("sections: {}\n", hs.join(" | ")));
            }
            if !b.out[i].is_empty() {
                s.push_str(&format!("out: {}\n", names(&b.out[i])));
            }
            if !b.back[i].is_empty() {
                s.push_str(&format!("in: {}\n", names(&b.back[i])));
            }
            s.trim_end().to_string()
        }
    }
}

pub fn links(b: &Brain, key: &str, depth: usize) -> String {
    let Some(i) = b.resolve(key).filter(|&i| !crate::index::private(&b.notes[i])) else { return format!("not found: {key}") };
    let nb: Vec<(usize, usize)> = b.neighbours(i, depth.clamp(1, 3)).into_iter().filter(|(j, _)| !crate::index::private(&b.notes[*j])).collect();
    if nb.is_empty() {
        return format!("{} has no links (orphan)", b.notes[i].title);
    }
    let mut s = format!("{} [{}] → {} linked\n", b.notes[i].title, b.notes[i].id, nb.len());
    for (j, d) in nb.into_iter().take(40) {
        s.push_str(&format!("{d} {} {}\n", b.notes[j].id, b.notes[j].title));
    }
    s.trim_end().to_string()
}

pub fn overview(b: &Brain) -> String {
    let n = b.notes.len();
    let links: usize = b.out.iter().map(|v| v.len()).sum();
    let mut hubs: Vec<usize> = (0..n).collect();
    hubs.sort_by_key(|&i| std::cmp::Reverse(b.degree(i)));
    let hubs: Vec<String> = hubs.into_iter().take(8).filter(|&i| b.degree(i) > 0).map(|i| format!("{}:{}({})", b.notes[i].id, b.notes[i].title, b.degree(i))).collect();
    let tags: Vec<String> = b.tag_counts().into_iter().take(15).map(|(t, c)| format!("#{t}({c})")).collect();
    format!(
        "notes {n} · links {links} · ~{}t total · orphans {} · broken {}\nhubs: {}\ntags: {}",
        b.total_tokens(),
        b.orphans().len(),
        b.broken.len(),
        hubs.join(" "),
        tags.join(" ")
    )
}

pub fn write(b: &mut Brain, title: &str, body: &str, mode: &str, tags: &[String], by: &str) -> String {
    match b.write(title, body, mode, tags, by) {
        Ok(id) => {
            let i = b.by_id[&id];
            let sug = b.suggest(i);
            let mut s = format!("ok {id} {} ~{}t", b.notes[i].title, b.notes[i].tokens);
            if !sug.is_empty() {
                s.push_str(&format!("\nunlinked mentions: {}", sug.iter().map(|&j| format!("[[{}]]", b.notes[j].title)).collect::<Vec<_>>().join(" ")));
            }
            s
        }
        Err(e) => format!("error: {e}"),
    }
}

pub fn tokens_of(s: &str) -> usize {
    est_tokens(s)
}

/// One entry point for every agent call (MCP and HTTP). Runs the tool and logs it
/// to the activity feed, so you can watch what your AI reads and writes.
pub fn dispatch(b: &mut Brain, who: &str, tool: &str, a: &Value, default_budget: usize) -> Result<String, String> {
    let st = |k: &str| a.get(k).and_then(Value::as_str);
    let num = |k: &str, d: usize| a.get(k).and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).map(|v| v as usize).unwrap_or(d);
    b.reload(false);
    let op = tool.trim_start_matches("brain_");
    let (out, q) = match op {
        "context" | "ask" => {
            let q = st("q").ok_or("q required")?;
            (crate::packs::answer(b, q, num("budget", default_budget)), q.to_string())
        }
        "map" => (crate::index::map(b), String::new()),
        "open" => {
            let k = st("id").or(st("island")).ok_or("id required: an island key (iab) or a note")?;
            (crate::index::open(b, k), k.to_string())
        }
        "peek" => {
            let k = st("id").ok_or("id required")?;
            (crate::index::peek(b, k), k.to_string())
        }
        "terms" => (crate::glossary::list(b), String::new()),
        "pack" | "packs" => match (st("add"), st("drop")) {
            (Some(q), _) => (crate::packs::add(b, q, num("budget", default_budget)), q.to_string()),
            (_, Some(q)) => (crate::packs::drop_pack(b, q), q.to_string()),
            _ => (crate::packs::list(b), String::new()),
        },
        "todo" | "open_items" => {
            let cwd = st("cwd").map(std::path::PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
            if let Some(id) = st("id") {
                let to = st("status").unwrap_or("done");
                (crate::worklist::set_status(b, id, to, who)?, id.to_string())
            } else {
                (crate::worklist::list_open(b, &crate::worklist::project_of(&cwd), a.get("all").and_then(Value::as_bool).unwrap_or(false)), String::new())
            }
        }
        "lessons" => {
            let cwd = st("cwd").map(std::path::PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
            match st("id") {
                Some(id) => (crate::worklist::show_lesson(b, id), id.to_string()),
                None => (crate::worklist::list_lessons(b, &crate::worklist::project_of(&cwd), st("q").unwrap_or("")), st("q").unwrap_or("").to_string()),
            }
        }
        "rel" | "relations" => (crate::relations::show(b, st("id"), st("kind")), st("id").unwrap_or("").to_string()),
        "timeline" => (crate::relations::timeline(b, st("q").unwrap_or("")), st("q").unwrap_or("").to_string()),
        "search" => {
            let q = st("q").ok_or("q required")?;
            (search(b, q, num("k", 6)), q.to_string())
        }
        "read" => {
            let id = st("id").ok_or("id required")?;
            (read(b, id, st("mode").unwrap_or("outline"), st("section"), num("budget", 800)), id.to_string())
        }
        "links" => {
            let id = st("id").ok_or("id required")?;
            (links(b, id, num("depth", 1)), id.to_string())
        }
        "write" => {
            let list = |k: &str| -> Vec<String> {
                match a.get(k) {
                    Some(Value::Array(v)) => v.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                    Some(Value::String(s)) => crate::schema::list(s),
                    _ => vec![],
                }
            };
            let title = st("title").ok_or("title required")?.to_string();
            let body = st("body").ok_or("body required")?.to_string();
            let mode = st("mode").unwrap_or("create");
            let tags = list("tags");
            // you (the app, your own terminal) write directly, as always
            if who == "you" || who == "terminal" {
                let by = "";
                let m = if mode == "create" { "append" } else { mode };
                let out = write(b, &title, &body, m, &tags, by);
                return log_out(b, who, op, &title, out);
            }
            if mode == "replace" {
                return Err("an AI can't overwrite a note. Write a new note with supersedes set to the old one; the old one is kept and marked as replaced.".into());
            }
            let cwd = st("cwd").map(std::path::PathBuf::from).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
            let root = crate::project::root_of(&cwd);
            let project = st("project").map(String::from).unwrap_or_else(|| {
                if crate::project::is_project(&root) { root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() } else { "general".into() }
            });
            let untrusted = a.get("untrusted").and_then(Value::as_bool).unwrap_or(false) || st("trust") == Some("untrusted");
            let draft = crate::schema::Draft {
                title: title.clone(),
                body,
                kind: st("type").or_else(|| st("kind")).unwrap_or("").to_string(),
                summary: st("summary").unwrap_or("").to_string(),
                tags,
                project,
                confidence: a.get("confidence").and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0.0) as f32,
                valid_from: st("valid_from").unwrap_or("").to_string(),
                supersedes: list("supersedes"),
                untrusted,
                certainty: String::new(),
                extra: a.get("fields").and_then(Value::as_object).map(|o| o.iter().map(|(k, v)| (k.to_lowercase(), v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))).collect()).unwrap_or_default(),
                origin: crate::schema::Origin {
                    by: who.to_string(),
                    session: st("session").map(String::from).unwrap_or_else(session_id),
                    from: st("source").map(String::from).unwrap_or_else(|| root.to_string_lossy().to_string()),
                    date: String::new(),
                },
            };
            let cfg = crate::config::Config::load(&b.root);
            // append to a note that doesn't exist yet: it becomes a new note (and needs its fields)
            let w = if mode == "append" && b.resolve_exact(&title).is_some() {
                crate::inbox::Write::Append { target: title.clone(), draft }
            } else {
                crate::inbox::Write::New(draft)
            };
            let out = crate::inbox::save(b, &cfg, w)?;
            let op = if out.starts_with("proposed") { "propose" } else { "write" };
            return log_out(b, who, op, &title, out);
        }
        "overview" => (overview(b), String::new()),
        "health" => {
            let cfg = crate::config::Config::load(&b.root);
            let is = crate::health::check(b, &cfg);
            (if st("format") == Some("text") { crate::health::text(b, &is) } else { crate::health::json_report(b, &is).to_string() }, String::new())
        }
        "heal_plan" | "heal_apply" => {
            if let Some(c) = st("explain") {
                (crate::health::explain(c).ok_or("unknown code")?, c.to_string())
            } else {
                let cfg = crate::config::Config::load(&b.root);
                let mut l = crate::health::heal(b, &cfg, op == "heal_plan");
                if op == "heal_apply" && a.get("propose").and_then(Value::as_bool).unwrap_or(true) {
                    let p = crate::health::propose(b);
                    if !p.is_empty() {
                        l.push(format!("{} content fix(es) proposed, waiting for the user in Review:", p.len()));
                        l.extend(p);
                    }
                }
                (l.join("\n"), String::new())
            }
        }
        "start" | "fact" | "handoff" => {
            let cwd = st("cwd").map(std::path::PathBuf::from).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
            let name = crate::project::root_of(&cwd).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if op == "start" {
                let cfg = crate::config::Config::load(&b.root);
                let via = if who == "you" && st("cwd").is_none() { crate::project::Via::Paste } else { crate::project::Via::Mcp };
                (crate::project::start(b, &cfg, &cwd, via), name)
            } else {
                let text = st("text").or_else(|| st("body")).ok_or("text required")?;
                let who = if who == "you" { "an AI" } else { who };
                let r = if op == "fact" { crate::project::fact(&b.root, &cwd, text) } else { crate::project::handoff(&b.root, &cwd, who, text) }?;
                b.reload(true);
                (r, text.to_string())
            }
        }
        _ => return Err(format!("unknown tool {tool}")),
    };
    // one format for every answer: the content, then its cost (and the next step where there is one)
    let out = if out.lines().last().is_some_and(|l| l.starts_with('~')) || matches!(op, "health") { out } else { format!("{out}\n~{}t", est_tokens(&out) + 3) };
    log_out(b, who, op, &q, out)
}

fn log_out(b: &Brain, who: &str, op: &str, q: &str, out: String) -> Result<String, String> {
    let ids = crate::activity::ids_in(op, &out);
    crate::activity::log(&b.root, who, op, q, &ids, est_tokens(&out));
    Ok(out)
}

/// The AI session a write belongs to: what the tool tells us, else one id per process
/// (an MCP server lives exactly as long as its session).
fn session_id() -> String {
    static S: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    S.get_or_init(|| {
        for k in ["CLAUDE_CODE_SESSION_ID", "CODEX_SESSION_ID", "PIROT_SESSION"] {
            if let Ok(v) = std::env::var(k) {
                if !v.is_empty() {
                    return v.chars().take(64).collect();
                }
            }
        }
        format!("{}-{}", std::process::id(), crate::text::base36(crate::activity::now_ms(), 6))
    })
    .clone()
}
