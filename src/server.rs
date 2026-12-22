//! Local HTTP server: embedded UI + JSON API for the app + plain-text agent endpoints (/a/*).
//! Binds to 127.0.0.1 only. Nothing leaves the machine.

use crate::activity;
use crate::agent;
use crate::brain::Brain;
use crate::config::Config;
use crate::sources;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Response, Server};

const INDEX: &str = include_str!("../ui/index.html");
const CSS: &str = include_str!("../ui/app.css");
const JS: &str = include_str!("../ui/app.js");
const BIRD: &str = include_str!("../ui/bird.js");

fn hdr(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' => {
                // work on bytes: "%ä" must not cut a letter in half
                let hex = |k: usize| b.get(k).and_then(|c| (*c as char).to_digit(16));
                if let (Some(h), Some(l)) = (hex(i + 1), hex(i + 2)) {
                    out.push((h * 16 + l) as u8);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query(url: &str) -> (String, HashMap<String, String>) {
    let (path, q) = url.split_once('?').unwrap_or((url, ""));
    let m = q
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect();
    (path.to_string(), m)
}

/// Is this `host[:port]` this computer under the port we serve? Compared as a whole, so neither
/// `localhost.example.com` nor a domain that points at 127.0.0.1 (DNS rebinding) gets through.
fn is_us(host: &str, port: &str) -> bool {
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|h| host.strip_prefix(h).is_some_and(|r| r.strip_prefix(':').unwrap_or("80") == port))
}

/// May this request talk to the brain? Only our own page and local programs may; a website open
/// in the user's browser may not, neither to read nor to write.
fn allowed(host: Option<&str>, origin: Option<&str>, fetch_site: Option<&str>, port: &str) -> bool {
    host.is_some_and(|h| is_us(h, port))
        && origin.is_none_or(|o| o.strip_prefix("http://").is_some_and(|h| is_us(h, port)))
        && !matches!(fetch_site, Some("cross-site" | "same-site"))
}

type SyncResult = (String, Result<sources::Stats, String>);

struct App {
    b: Brain,
    cfg: Config,
    syncing: HashSet<String>,
    attempted: HashMap<String, Instant>,
    tx: Sender<SyncResult>,
    rx: Receiver<SyncResult>,
    url: String,
}

impl App {
    fn start_sync(&mut self, name: &str) {
        let Some(src) = self.cfg.sources.iter().find(|s| s.name == name).cloned() else { return };
        if !self.syncing.insert(src.name.clone()) {
            return;
        }
        self.attempted.insert(src.name.clone(), Instant::now());
        let (vault, exts, ex, max, tx) = (self.b.root.clone(), self.cfg.exts(), self.cfg.exclude.clone(), self.cfg.max_file_kb, self.tx.clone());
        std::thread::spawn(move || {
            let r = sources::sync(&vault, &exts, &ex, max, &src);
            let _ = tx.send((src.name, r));
        });
    }

    /// Collect finished syncs and start the ones that are due.
    fn tick(&mut self) {
        let mut changed = false;
        while let Ok((name, r)) = self.rx.try_recv() {
            self.syncing.remove(&name);
            if let Some(s) = self.cfg.sources.iter_mut().find(|s| s.name == name) {
                match r {
                    Ok(st) => {
                        s.last_sync = activity::now_ms();
                        s.files = st.files;
                        s.bytes = st.bytes;
                        s.error.clear();
                        if st.copied + st.removed > 0 {
                            changed = true;
                            activity::log(&self.b.root, "pirot", "sync", &name, &[], st.copied + st.removed);
                        }
                    }
                    Err(e) => s.error = e,
                }
            }
            let _ = self.cfg.save(&self.b.root);
        }
        if changed {
            self.b.reload(true);
        }
        let every = self.cfg.sync_minutes * 60;
        let due: Vec<String> = self
            .cfg
            .sources
            .iter()
            .filter(|s| s.enabled && !self.syncing.contains(&s.name))
            .filter(|s| match self.attempted.get(&s.name) {
                None => true, // first sync after start
                Some(t) => every > 0 && t.elapsed().as_secs() >= every,
            })
            .map(|s| s.name.clone())
            .collect();
        for n in due {
            self.start_sync(&n);
        }
    }
}

fn note_json(a: &App, i: usize) -> Value {
    let b = &a.b;
    let n = &b.notes[i];
    let lst = |v: &[usize]| v.iter().map(|&j| json!({"id": b.notes[j].id, "t": b.notes[j].title, "src": b.notes[j].src})).collect::<Vec<_>>();
    // original file of a linked copy: Sources/<name>/<rest>
    let origin = n.rel.strip_prefix(&format!("{}/", sources::DIR)).and_then(|r| {
        let (name, rest) = r.split_once('/')?;
        let s = a.cfg.sources.iter().find(|s| s.name == name)?;
        Some(format!("{}/{}", s.path.trim_end_matches('/'), rest))
    });
    json!({
        "id": n.id, "title": n.title, "rel": n.rel, "raw": b.raw(i), "body": n.body,
        "tags": n.tags, "tokens": n.tokens, "summary": n.summary, "mtime": n.mtime,
        "by": n.by, "md": n.md, "src": n.src, "origin": origin, "meta": n.meta,
        "out": lst(&b.out[i]), "back": lst(&b.back[i]),
        "suggest": if n.md { lst(&b.suggest(i)) } else { vec![] },
        "broken": b.broken.iter().filter(|x| x.0 == i).map(|x| x.1.clone()).collect::<Vec<_>>(),
    })
}

fn stats(a: &App) -> Value {
    let b = &a.b;
    let src = b.notes.iter().filter(|n| n.src).count();
    json!({
        "notes": b.notes.len() - src, "files": src,
        "links": b.out.iter().map(Vec::len).sum::<usize>(), "tokens": b.total_tokens(),
        "ms": b.build_ms, "root": b.root.to_string_lossy(), "version": b.version,
        "review": crate::inbox::count(&b.root),
    })
}

fn graph_json(a: &App) -> Value {
    let b = &a.b;
    let tier = crate::index::tiers(b);
    let nodes: Vec<Value> = b
        .notes
        .iter()
        .enumerate()
        .map(|(i, n)| json!({"tier": tier[i], "priv": crate::index::private(n),"id": n.id, "t": n.title, "r": n.rel, "n": n.tokens, "d": b.degree(i), "m": n.mtime, "by": n.by, "s": n.src, "md": n.md, "k": n.meta.get("type"), "old": n.meta.contains_key("superseded_by"), "c": crate::index::certainty(n)}))
        .collect();
    let mut links = vec![];
    for (i, o) in b.out.iter().enumerate() {
        for &j in o {
            links.push(json!([b.notes[i].id, b.notes[j].id]));
        }
    }
    let rels: Vec<Value> = crate::relations::all(b).into_iter().map(|r| json!([b.notes[r.from].id, b.notes[r.to].id, r.kind])).collect();
    let tags: Vec<Value> = b.tag_counts().into_iter().take(40).map(|(t, c)| json!([t, c])).collect();
    json!({"nodes": nodes, "links": links, "rels": rels, "tags": tags, "stats": stats(a), "version": b.version})
}

/// Bind 127.0.0.1:port. Returns the server and its URL.
pub fn bind(port: u16) -> Result<(Server, String), String> {
    let addr = format!("127.0.0.1:{port}");
    let server = Server::http(&addr).map_err(|e| format!("{addr}: {e}"))?;
    Ok((server, format!("http://{addr}")))
}

/// Serve in a background thread (used by the desktop window).
pub fn spawn(b: Brain, server: Server, url: String) {
    std::thread::spawn(move || serve_loop(b, server, url));
}

/// Blocking server for the CLI `serve` command.
pub fn run(b: Brain, port: u16, open: bool) {
    let (server, url) = bind(port).unwrap_or_else(|e| {
        eprintln!("cannot bind {e}  (try --port)");
        std::process::exit(1);
    });
    eprintln!("Pirot Brain on {url}  vault: {}  ({} files, {:.1} ms)", b.root.display(), b.notes.len(), b.build_ms);
    if open {
        open_path(&url, false);
    }
    serve_loop(b, server, url);
}

fn ai_state(a: &App) -> Value {
    let mut v = crate::clients::list(&a.b.root, &a.cfg);
    v["shell"] = crate::shell::status(&a.cfg);
    v
}

fn serve_loop(b: Brain, server: Server, url: String) {
    let (tx, rx) = channel();
    let cfg = Config::load(&b.root);
    // connect newly installed AI tools in the background; the app does not wait for it
    {
        let (root, cfg) = (b.root.clone(), cfg.clone());
        std::thread::spawn(move || {
            let added = crate::clients::auto(&root, &cfg);
            if !added.is_empty() {
                eprintln!("connected Pirot to {}", added.join(", "));
            }
            for l in crate::shell::sync(&root, &cfg) {
                eprintln!("terminal: {l}");
            }
        });
    }
    // maintenance and the weekly review run as their own processes, checked every 10 minutes
    {
        let root = b.root.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(600));
            let cfg = Config::load(&root);
            let exe = std::env::current_exe().unwrap_or_default();
            let w = crate::weekly::week(activity::now_ms(), true);
            if !root.join("Reviews").join(format!("{}.md", w.title)).exists() {
                let _ = std::process::Command::new(&exe).arg("--vault").arg(&root).args(["review", "--auto"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
            }
            if crate::maintain::not_now(&root, &cfg).is_none() {
                let _ = std::process::Command::new(&exe).arg("--vault").arg(&root).args(["maintain", "--scheduled"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
            }
        });
    }
    let mut app = App { b, cfg, syncing: HashSet::new(), attempted: HashMap::new(), tx, rx, url };
    loop {
        app.tick();
        let Ok(Some(mut req)) = server.recv_timeout(Duration::from_millis(400)) else { continue };
        let (path, q) = query(req.url());
        let method = req.method().clone();
        let mut body = String::new();
        let head = |k: &'static str| req.headers().iter().find(|h| h.field.equiv(k)).map(|h| h.value.as_str().to_string());
        // opening the app's page from a link elsewhere is fine, its data is not
        let site = head("Sec-Fetch-Site").filter(|_| path != "/");
        let port = app.url.rsplit(':').next().unwrap_or("").to_string();
        if !allowed(head("Host").as_deref(), head("Origin").as_deref(), site.as_deref(), &port) {
            let _ = req.respond(Response::from_string("forbidden").with_status_code(403));
            continue;
        }
        if method == Method::Post {
            let _ = req.as_reader().take(8 << 20).read_to_string(&mut body);
        }
        if path == "/api/pick" {
            // the native folder dialog blocks, so answer it from its own thread
            std::thread::spawn(move || {
                let r = match pick_folder() {
                    Some(p) => json!({"path": p}),
                    None => json!({"cancel": true}),
                };
                let _ = req.respond(jres(r));
            });
            continue;
        }
        let who = req
            .headers()
            .iter()
            .find(|h| h.field.equiv("X-Agent"))
            .map(|h| h.value.as_str().chars().filter(|c| c.is_alphanumeric() || "-_. ".contains(*c)).take(32).collect::<String>())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "http".into());
        app.b.reload(false);
        let resp = route(&mut app, &method, &path, &q, &body, &who);
        let _ = req.respond(resp);
    }
}

type R = Response<std::io::Cursor<Vec<u8>>>;

fn jres(v: Value) -> R {
    Response::from_string(v.to_string()).with_header(hdr("Content-Type", "application/json; charset=utf-8"))
}
fn tres(s: String) -> R {
    Response::from_string(s).with_header(hdr("Content-Type", "text/plain; charset=utf-8"))
}
fn err(code: u16, m: &str) -> R {
    Response::from_string(json!({"error": m}).to_string()).with_status_code(code).with_header(hdr("Content-Type", "application/json"))
}
fn asset(s: &'static str, ty: &str) -> R {
    Response::from_string(s).with_header(hdr("Content-Type", ty)).with_header(hdr("Cache-Control", "no-store"))
}

fn boot(a: &App) -> Value {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "pirot".into());
    json!({"config": a.cfg, "stats": stats(a), "exe": exe, "url": a.url, "syncing": a.syncing, "user": user_name()})
}

/// The display name of whoever is logged in on this computer, read from the system each time:
/// macOS full name (`id -F`), else the GECOS field on Linux, else the login name. Nothing about
/// the person who built the app is stored anywhere.
fn user_name() -> String {
    let clean = |s: &str| s.split(',').next().unwrap_or("").trim().to_string();
    #[cfg(target_os = "macos")]
    if let Some(n) = std::process::Command::new("id").arg("-F").output().ok().map(|o| clean(&String::from_utf8_lossy(&o.stdout))).filter(|n| !n.is_empty()) {
        return n;
    }
    let login = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
    #[cfg(target_os = "linux")]
    if let Some(n) = std::fs::read_to_string("/etc/passwd").ok().and_then(|t| t.lines().find(|l| l.starts_with(&format!("{login}:"))).and_then(|l| l.split(':').nth(4).map(clean))).filter(|n| !n.is_empty()) {
        return n;
    }
    login
}

fn route(a: &mut App, method: &Method, path: &str, q: &HashMap<String, String>, body: &str, who: &str) -> R {
    let qs = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let qn = |k: &str, d: usize| q.get(k).and_then(|v| v.parse().ok()).unwrap_or(d);
    let v: Value = if body.is_empty() { json!({}) } else { serde_json::from_str(body).unwrap_or(json!({})) };
    let vs = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match (method, path) {
        // notes may hold text from anywhere: the page runs only its own scripts and loads nothing from outside
        (Method::Get, "/") => asset(INDEX, "text/html; charset=utf-8")
            .with_header(hdr("Content-Security-Policy", "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'")),
        (Method::Get, "/app.css") => asset(CSS, "text/css; charset=utf-8"),
        (Method::Get, "/app.js") => asset(JS, "text/javascript; charset=utf-8"),
        (Method::Get, "/bird.js") => asset(BIRD, "text/javascript; charset=utf-8"),
        (Method::Get, "/api/boot") => jres(boot(a)),
        (Method::Get, "/api/graph") => jres(graph_json(a)),
        (Method::Get, "/api/pulse") => {
            let since = q.get("since").and_then(|s| s.parse().ok());
            let (events, offset) = activity::read(&a.b.root, since, 200);
            jres(json!({"events": events, "offset": offset, "version": a.b.version, "syncing": a.syncing, "sources": a.cfg.sources}))
        }
        (Method::Get, "/api/search") => {
            let t0 = Instant::now();
            let (hits, fixed) = a.b.find(qs("q"), qn("k", 30));
            let us = t0.elapsed().as_micros();
            let b = &a.b;
            let q = fixed.as_deref().unwrap_or(qs("q"));
            let items: Vec<Value> = hits
                .iter()
                .map(|&(i, _)| json!({"id": b.notes[i].id, "t": b.notes[i].title, "r": b.notes[i].rel, "s": b.notes[i].src, "snip": b.snippet(i, q, 120)}))
                .collect();
            jres(json!({"hits": items, "us": us, "fixed": fixed}))
        }
        (Method::Get, "/api/note") => match a.b.resolve(qs("id")) {
            Some(i) => jres(note_json(a, i)),
            None => err(404, "This memory no longer exists."),
        },
        (Method::Get, "/api/ctx") => {
            let t = agent::context(&a.b, qs("q"), qn("budget", a.cfg.budget));
            jres(json!({"text": t, "tokens": agent::tokens_of(&t)}))
        }
        (Method::Post, "/api/note") => {
            let idx = a.b.by_id.get(&vs("id")).copied();
            // the editor sends the text it started from: if the file changed since (an AI, another
            // editor), say so instead of overwriting it
            if let (Some(i), Some(base)) = (idx, v.get("base").and_then(Value::as_str)) {
                let now = a.b.raw(i);
                if now != base && now != vs("raw") {
                    if v.get("force").and_then(Value::as_bool) != Some(true) {
                        return err(409, "This memory changed while you were editing.");
                    }
                    if let Err(e) = crate::health::backup_note(&a.b.root, &a.b.notes[i].rel) {
                        return err(500, &format!("Could not back up the other version: {e}"));
                    }
                }
            }
            match a.b.save(idx, &vs("title"), &vs("raw")) {
                Ok(id) => {
                    if idx.is_none() {
                        activity::log(&a.b.root, "you", "create", &vs("title"), std::slice::from_ref(&id), 0);
                    }
                    jres(json!({"id": id, "version": a.b.version, "rel": a.b.notes[a.b.by_id[&id]].rel, "raw": a.b.raw(a.b.by_id[&id])}))
                }
                Err(e) => err(400, &e),
            }
        }
        (Method::Post, "/api/delete") => match a.b.by_id.get(&vs("id")).copied() {
            Some(i) => {
                let title = a.b.notes[i].title.clone();
                match a.b.trash(i) {
                    Ok(t) => {
                        activity::log(&a.b.root, "you", "delete", &title, &[], 0);
                        jres(json!({"ok": true, "trash": t}))
                    }
                    Err(e) => err(400, &e),
                }
            }
            None => err(404, "This memory no longer exists."),
        },
        (Method::Post, "/api/restore") => match a.b.restore(&vs("trash")) {
            Ok(id) => {
                let t = a.b.notes[a.b.by_id[&id]].title.clone();
                activity::log(&a.b.root, "you", "restore", &t, std::slice::from_ref(&id), 0);
                jres(json!({"id": id}))
            }
            Err(e) => err(400, &e),
        },
        (Method::Post, "/api/config") => {
            // merge only the fields the app may change; sources have their own routes
            let mut cur = serde_json::to_value(&a.cfg).unwrap();
            cur["maint_last"] = json!(Config::load(&a.b.root).maint_last); // written by the maintenance process
            if let (Some(o), Some(n)) = (cur.as_object_mut(), v.as_object()) {
                for (k, val) in n {
                    if k != "sources" && o.contains_key(k) {
                        o.insert(k.clone(), val.clone());
                    }
                }
            }
            match serde_json::from_value::<Config>(cur) {
                Ok(mut c) => {
                    c.budget = c.budget.clamp(100, 8000);
                    c.max_file_kb = c.max_file_kb.clamp(16, 16_384);
                    let exts_changed = c.exts() != a.cfg.exts();
                    let shell_changed = (c.shell_cmd, c.shell_notes, c.brief_on_start, c.auto_connect) != (a.cfg.shell_cmd, a.cfg.shell_notes, a.cfg.brief_on_start, a.cfg.auto_connect);
                    a.cfg = c;
                    let _ = a.cfg.save(&a.b.root);
                    if shell_changed {
                        crate::shell::sync(&a.b.root, &a.cfg);
                    }
                    if exts_changed {
                        a.b.exts = a.cfg.exts();
                        a.b.reload(true);
                        a.attempted.clear(); // re-sync with the new file types
                    }
                    jres(boot(a))
                }
                Err(e) => err(400, &e.to_string()),
            }
        }
        (Method::Get, "/api/ai") => jres(ai_state(a)),
        (Method::Get, "/api/ai/live") => jres(crate::clients::live(&a.b.root)),
        (Method::Get, "/api/dashboard") => {
            let b = &a.b;
            let is = crate::health::check(b, &a.cfg);
            let mut cert: std::collections::BTreeMap<&str, usize> = Default::default();
            let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
            let (mut ai, mut mem) = (0, 0);
            for n in b.notes.iter().filter(|n| !n.src) {
                mem += 1;
                ai += (!n.by.is_empty()) as usize;
                *cert.entry(crate::index::certainty(n)).or_default() += 1;
                *kinds.entry(n.meta.get("type").cloned().unwrap_or_else(|| "note".into())).or_default() += 1;
            }
            let islands: Vec<Value> = crate::index::islands(b).iter().map(|g| json!({"key": g.key, "name": g.name, "desc": g.desc, "hub": b.notes[g.hub].id, "n": g.members.len()})).collect();
            let gaps: Vec<Value> = crate::negcache::gaps(b).iter().take(12).map(|m| json!({"q": m.q, "n": m.n, "last": m.last})).collect();
            let opens = b.notes.iter().filter(|n| n.meta.get("type").is_some_and(|t| t == "open") && n.meta.get("status").is_none_or(|s| s == "open" || s == "doing")).count();
            let idx = |id: &str| b.by_id.get(id).map(|&i| json!({"id": id, "t": b.notes[i].title}));
            let issues: Vec<Value> = is
                .iter()
                .map(|i| {
                    let mut v = serde_json::to_value(i).unwrap();
                    v["notes"] = json!(i.items.iter().filter_map(|x| idx(x)).collect::<Vec<_>>());
                    v["explain"] = json!(crate::health::explain(i.code));
                    v
                })
                .collect();
            jres(json!({
                "score": crate::health::score(b, &is), "issues": issues, "certainty": cert, "kinds": kinds,
                "notes": mem, "files": b.notes.len() - mem, "ai": ai, "islands": islands, "gaps": gaps,
                "review": crate::inbox::count(&b.root), "open": opens, "embed": a.cfg.embed_model,
                "tiers": crate::index::tiers(b).iter().zip(&b.notes).filter(|(_, n)| !n.src).fold(std::collections::BTreeMap::<&str, usize>::new(), |mut m, (t, _)| { *m.entry(*t).or_default() += 1; m }),
                "private": b.notes.iter().filter(|n| crate::index::private(n)).count(),
            }))
        }
        (Method::Get, "/api/care") => {
            let b = &a.b;
            let cfg = Config::load(&b.root);
            let w = crate::weekly::week(activity::now_ms(), false);
            let lw = crate::weekly::week(activity::now_ms(), true);
            jres(json!({
                "maint": {"on": cfg.maint_on, "tool": cfg.maint_tool, "window": cfg.maint_window, "every": cfg.maint_every_days, "minutes": cfg.maint_minutes,
                          "last": cfg.maint_last, "why_not": crate::maintain::not_now(&b.root, &cfg), "found": crate::maintain::tool(&cfg).map(|t| t.0),
                          "running": activity::read(&b.root, None, 30).0.iter().rev().find(|e| e["op"] == "maintain").is_some_and(|e| e["q"].as_str().is_some_and(|q| q.starts_with("started")) && activity::now_ms().saturating_sub(e["t"].as_u64().unwrap_or(0)) < 7_200_000),
                          "tasks": crate::maintain::tasks(b).len()},
                "runs": crate::maintain::history(b).into_iter().take(5).collect::<Vec<_>>(),
                "selftest": crate::selftest::last(b),
                "snapshots": crate::snapshot::list(b).into_iter().take(8).collect::<Vec<_>>(),
                "week": {"title": w.title, "body": crate::weekly::body(b, &w), "last": lw.title, "last_id": b.resolve_exact(&lw.title).map(|i| b.notes[i].id.clone()), "id": b.resolve_exact(&w.title).map(|i| b.notes[i].id.clone())},
                "eval": crate::selftest::eval(b),
            }))
        }
        (Method::Post, "/api/maintain") => {
            let exe = std::env::current_exe().unwrap_or_default();
            match std::process::Command::new(exe).arg("--vault").arg(&a.b.root).arg("maintain").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
                Ok(_) => jres(json!({"started": true})),
                Err(e) => err(500, &e.to_string()),
            }
        }
        (Method::Post, "/api/snapshot") => match crate::snapshot::take(&a.b, "taken by you") {
            Ok(m) => jres(json!(m)),
            Err(e) => err(500, &e),
        },
        (Method::Post, "/api/rollback") => match crate::snapshot::rollback(&mut a.b, &vs("name")) {
            Ok(t) => {
                crate::selftest::accept_last(&a.b);
                jres(json!({"text": t, "version": a.b.version}))
            }
            Err(e) => err(400, &e),
        },
        (Method::Post, "/api/selftest/keep") => {
            crate::selftest::accept_last(&a.b);
            jres(json!({"ok": true}))
        }
        (Method::Post, "/api/week") => match crate::weekly::write(&mut a.b, false) {
            Ok((t, _)) => jres(json!({"id": a.b.resolve_exact(&t).map(|i| a.b.notes[i].id.clone()), "title": t})),
            Err(e) => err(500, &e),
        },
        (Method::Get, "/api/health") => {
            let is = crate::health::check(&a.b, &a.cfg);
            jres(crate::health::json_report(&a.b, &is))
        }
        (Method::Post, "/api/heal") => {
            let cfg = a.cfg.clone();
            let mut log = crate::health::heal(&mut a.b, &cfg, false);
            let p = crate::health::propose(&a.b);
            if !p.is_empty() {
                log.push(format!("{} fix{} proposed in Review", p.len(), if p.len() == 1 { "" } else { "es" }));
            }
            activity::log(&a.b.root, "you", "heal", "", &[], 0);
            let is = crate::health::check(&a.b, &a.cfg);
            jres(json!({"log": log, "report": crate::health::json_report(&a.b, &is)}))
        }
        (Method::Get, "/api/inbox") => {
            let items: Vec<Value> = crate::inbox::list(&a.b.root)
                .into_iter()
                .map(|p| {
                    // for appends: the note it goes into, so the review can show where it lands
                    let target = (p.mode != "new").then(|| a.b.resolve_exact(&p.target)).flatten().map(|i| json!({"id": a.b.notes[i].id, "t": a.b.notes[i].title}));
                    let conflicts: Vec<Value> = p.report.conflicts.iter().filter_map(|(id, _)| a.b.by_id.get(id)).map(|&i| json!({"id": a.b.notes[i].id, "t": a.b.notes[i].title, "summary": a.b.notes[i].summary})).collect();
                    json!({"pid": p.pid, "created": p.created, "mode": p.mode, "target": target, "draft": p.draft, "flags": p.report.flags, "conflicts": conflicts})
                })
                .collect();
            jres(json!({"items": items, "types": crate::schema::TYPES.iter().map(|t| json!({"id": t.0, "hint": t.1})).collect::<Vec<_>>()}))
        }
        (Method::Post, "/api/inbox/accept") => {
            let e: crate::inbox::Edit = serde_json::from_value(v.get("edit").cloned().unwrap_or(json!({}))).unwrap_or_default();
            match crate::inbox::accept(&mut a.b, &vs("pid"), e) {
                Ok(id) => {
                    activity::log(&a.b.root, "you", "accept", &a.b.notes[a.b.by_id[&id]].title.clone(), std::slice::from_ref(&id), 0);
                    jres(json!({"id": id, "left": crate::inbox::count(&a.b.root)}))
                }
                Err(e) => err(400, &e),
            }
        }
        (Method::Post, "/api/inbox/discard") => match crate::inbox::discard(&a.b.root, &vs("pid")) {
            Ok(()) => jres(json!({"ok": true, "left": crate::inbox::count(&a.b.root)})),
            Err(e) => err(400, &e),
        },
        (Method::Post, "/api/ai/connect") => {
            let (id, on) = (vs("id"), v.get("on").and_then(Value::as_bool).unwrap_or(true));
            let root = a.b.root.clone();
            match crate::clients::set_connected(&root, &id, on) {
                Ok(()) => {
                    a.cfg.ai_off.retain(|x| x != &id);
                    if !on {
                        a.cfg.ai_off.push(id);
                    }
                    let _ = a.cfg.save(&root);
                    crate::shell::sync(&root, &a.cfg);
                    jres(ai_state(a))
                }
                Err(e) => err(400, &e),
            }
        }
        (Method::Post, "/api/ai/model") => match crate::clients::model(&a.b.root, &vs("id"), &vs("model")) {
            Ok(()) => jres(ai_state(a)),
            Err(e) => err(400, &e),
        },
        (Method::Post, "/api/sources/add") => {
            let root = a.b.root.clone();
            match sources::add(&root, &mut a.cfg, &vs("path")) {
                Ok(s) => {
                    let _ = a.cfg.save(&root);
                    activity::log(&root, "you", "link", &s.name, &[], 0);
                    a.start_sync(&s.name);
                    jres(json!({"name": s.name, "boot": boot(a)}))
                }
                Err(e) => err(400, &e),
            }
        }
        (Method::Post, "/api/sources/remove") => {
            let name = vs("name");
            if !a.cfg.sources.iter().any(|s| s.name == name) {
                return err(404, "This folder is not linked.");
            }
            a.cfg.sources.retain(|s| s.name != name);
            let _ = a.cfg.save(&a.b.root);
            sources::remove_copy(&a.b.root, &name);
            a.attempted.remove(&name);
            a.b.reload(true);
            jres(boot(a))
        }
        (Method::Post, "/api/sources/sync") => {
            let name = vs("name");
            let names: Vec<String> = a.cfg.sources.iter().filter(|s| name.is_empty() || s.name == name).map(|s| s.name.clone()).collect();
            for n in names {
                a.start_sync(&n);
            }
            jres(boot(a))
        }
        (Method::Post, "/api/reveal") => {
            let id = vs("id");
            let p = if id.is_empty() { Some(a.b.root.clone()) } else { a.b.by_id.get(&id).map(|&i| a.b.path_of(i)) };
            match p {
                Some(p) => {
                    open_path(&p.to_string_lossy(), !id.is_empty());
                    jres(json!({"ok": true}))
                }
                None => err(404, "not found"),
            }
        }
        (Method::Post, "/api/open") => {
            // a web link from a note, in the default browser
            let url = vs("url");
            if !url.is_empty() {
                if !(url.starts_with("https://") || url.starts_with("http://")) || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
                    return err(400, "Only web links can be opened.");
                }
                open_path(&url, false);
                return jres(json!({"ok": true}));
            }
            // open a file (or a linked file's original) in its default app
            let p = std::fs::canonicalize(vs("path")).unwrap_or_default();
            let within = |d: &std::path::Path| std::fs::canonicalize(d).is_ok_and(|d| p.starts_with(d));
            let known = a.cfg.sources.iter().any(|s| within(std::path::Path::new(&s.path))) || within(&a.b.root);
            if known && p.exists() {
                open_path(&p.to_string_lossy(), false);
                jres(json!({"ok": true}))
            } else {
                err(404, "The original file was not found.")
            }
        }
        // ---- plain-text agent endpoints (curl-friendly, same output as MCP) ----
        (Method::Get, p) | (Method::Post, p) if p.starts_with("/a/") => {
            let tool = &p[3..];
            let mut args = v.clone();
            if let Some(o) = args.as_object_mut() {
                for (k, val) in q {
                    o.entry(k.clone()).or_insert(json!(val));
                }
            }
            if matches!(tool, "write" | "fact" | "handoff" | "heal_apply") && *method != Method::Post {
                return err(405, "use POST for /a/write, /a/fact, /a/handoff and /a/heal_apply");
            }
            match agent::dispatch(&mut a.b, who, tool, &args, a.cfg.budget) {
                Ok(t) => tres(t),
                Err(e) => err(400, &e),
            }
        }
        _ => err(404, "no route"),
    }
}

/// Native folder picker. macOS: Finder dialog via AppleScript; Linux: zenity; Windows: PowerShell.
fn pick_folder() -> Option<String> {
    #[cfg(target_os = "macos")]
    let out = std::process::Command::new("osascript")
        .args(["-e", "POSIX path of (choose folder with prompt \"Choose a folder to link to Pirot Brain\")"])
        .output();
    #[cfg(target_os = "windows")]
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Add-Type -AssemblyName System.Windows.Forms; $d=New-Object System.Windows.Forms.FolderBrowserDialog; if($d.ShowDialog() -eq 'OK'){$d.SelectedPath}"])
        .output();
    #[cfg(all(unix, not(target_os = "macos")))]
    let out = std::process::Command::new("zenity").args(["--file-selection", "--directory"]).output();
    let out = out.ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && !s.is_empty() { Some(s) } else { None }
}

/// Open a URL/file with the default app, or reveal it in the file manager.
pub fn open_path(p: &str, reveal: bool) {
    #[cfg(target_os = "macos")]
    let r = if reveal { std::process::Command::new("open").args(["-R", p]).spawn() } else { std::process::Command::new("open").arg(p).spawn() };
    #[cfg(target_os = "windows")]
    let r = if reveal { std::process::Command::new("explorer").arg(format!("/select,{p}")).spawn() } else { std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", p]).spawn() };
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = {
        let _ = reveal;
        std::process::Command::new("xdg-open").arg(p).spawn()
    };
    let _ = r;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_escapes_never_panic() {
        assert_eq!(decode("%C3%A4+b"), "ä b");
        assert_eq!(decode("100%ä %zz %4"), "100%ä %zz %4");
        assert_eq!(decode("%"), "%");
    }

    #[test]
    fn only_this_computer_may_ask() {
        let ok = |h, o, s| allowed(h, o, s, "7777");
        assert!(ok(Some("127.0.0.1:7777"), None, None)); // curl, an agent
        assert!(ok(Some("localhost:7777"), Some("http://localhost:7777"), Some("same-origin")));
        assert!(!ok(Some("evil.com:7777"), None, None)); // DNS rebinding
        assert!(!ok(Some("127.0.0.1:7777"), Some("http://localhost.evil.com"), None));
        assert!(!ok(Some("127.0.0.1:7777"), Some("http://localhost:3000"), None));
        assert!(!ok(Some("127.0.0.1:7777"), Some("null"), None));
        assert!(!ok(Some("127.0.0.1:7777"), None, Some("cross-site"))); // <img src=…>
        assert!(!ok(None, None, None));
    }
}
