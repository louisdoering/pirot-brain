//! Self-test: after a maintenance run (or `pirot selftest`), check that the brain still works.
//!   - every memory parses and the index builds
//!   - health score did not drop
//!   - eval questions in `.pirot/eval.json` still find their expected notes
//!     [{"q": "how do we release", "expect": "Release checklist"}, …]
//! The result is compared with the snapshot taken before the run; a worse result is shown to the
//! user with Keep / Roll back. Nothing is rolled back by itself.

use crate::brain::Brain;
use serde::{Deserialize, Serialize};
use std::fs;

#[derive(Serialize, Deserialize, Clone)]
pub struct Case {
    pub q: String,
    pub expect: String,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Eval {
    pub passed: usize,
    pub total: usize,
    pub failed: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Report {
    pub t: u64,
    pub notes: usize,
    pub score: u32,
    pub score_before: Option<u32>,
    pub eval: Option<Eval>,
    pub eval_before: Option<(usize, usize)>,
    pub problems: Vec<String>,
    pub worse: bool,
    pub snapshot: String,
}

pub fn cases(b: &Brain) -> Vec<Case> {
    fs::read_to_string(b.root.join(".pirot/eval.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Eval: each question must bring its expected note into the top 3. None when there are no cases.
pub fn eval(b: &Brain) -> Option<Eval> {
    let cs = cases(b);
    if cs.is_empty() {
        return None;
    }
    let mut e = Eval { total: cs.len(), ..Default::default() };
    for c in &cs {
        let want = b.resolve(&c.expect);
        let hits = b.search(&crate::index::topic(&c.q), 3);
        if want.is_some_and(|w| hits.iter().any(|h| h.0 == w)) {
            e.passed += 1;
        } else {
            e.failed.push(format!("\"{}\" no longer finds {}", c.q, c.expect));
        }
    }
    Some(e)
}

pub fn add_case(b: &Brain, q: &str, expect: &str) -> Result<String, String> {
    let i = b.resolve(expect).ok_or_else(|| format!("no note {expect}"))?;
    let mut cs = cases(b);
    cs.retain(|c| c.q != q);
    cs.push(Case { q: q.into(), expect: b.notes[i].title.clone() });
    fs::create_dir_all(b.root.join(".pirot")).map_err(|e| e.to_string())?;
    crate::text::write_atomic(&b.root.join(".pirot/eval.json"), serde_json::to_string_pretty(&cs).unwrap()).map_err(|e| e.to_string())?;
    Ok(format!("eval case added ({} in all): \"{q}\" must find {}", cs.len(), b.notes[i].title))
}

/// Run the self-test, compare with `before` (a snapshot's meta) and store the report.
pub fn run(b: &mut Brain, before: Option<&crate::snapshot::Meta>) -> Report {
    b.reload(true);
    let cfg = crate::config::Config::load(&b.root);
    let is = crate::health::check(b, &cfg);
    let mut r = Report { t: crate::activity::now_ms(), notes: b.notes.len(), score: crate::health::score(b, &is), ..Default::default() };
    for i in is.iter().filter(|i| i.severity == "error") {
        r.problems.push(format!("{}: {}", i.code, i.cause));
    }
    r.eval = eval(b);
    if let Some(m) = before {
        r.snapshot = m.name.clone();
        r.score_before = Some(m.score);
        r.eval_before = m.eval;
        if r.score + 5 < m.score {
            r.problems.push(format!("health went from {} to {}", m.score, r.score));
        }
        if let (Some(e), Some((p, _))) = (&r.eval, m.eval) {
            if e.passed < p {
                r.problems.push(format!("eval went from {p} to {} passed", e.passed));
            }
        }
    }
    if let Some(e) = &r.eval {
        r.problems.extend(e.failed.iter().cloned());
    }
    r.worse = !r.problems.is_empty() && before.is_some();
    let d = b.root.join(".pirot/selftest");
    let _ = fs::create_dir_all(&d);
    let _ = crate::text::write_atomic(&d.join("last.json"), serde_json::to_string_pretty(&r).unwrap());
    r
}

pub fn last(b: &Brain) -> Option<Report> {
    fs::read_to_string(b.root.join(".pirot/selftest/last.json")).ok().and_then(|t| serde_json::from_str(&t).ok())
}

/// The user looked at a worse result and kept it.
pub fn accept_last(b: &Brain) {
    if let Some(mut r) = last(b) {
        r.worse = false;
        let _ = crate::text::write_atomic(&b.root.join(".pirot/selftest/last.json"), serde_json::to_string_pretty(&r).unwrap());
    }
}

pub fn text(r: &Report) -> String {
    let mut s = format!("self-test: {} notes, health {}", r.notes, r.score);
    if let Some(b) = r.score_before {
        s.push_str(&format!(" (before {b})"));
    }
    if let Some(e) = &r.eval {
        s.push_str(&format!(", eval {}/{}", e.passed, e.total));
    }
    if r.problems.is_empty() {
        s.push_str(", ok");
    } else {
        s.push_str(&format!("\n{}", r.problems.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n")));
        if r.worse {
            s.push_str(&format!("\nworse than before. Keep it, or roll back: pirot snapshot rollback {}", r.snapshot));
        }
    }
    s
}
