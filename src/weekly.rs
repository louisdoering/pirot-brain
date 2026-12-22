//! Weekly review: one note per ISO week in `Reviews/`, made from what happened (activity log,
//! notes, open items, Review, health). Written by Pirot, never overwritten: a week that already has
//! its note is left alone.

use crate::brain::Brain;
use std::collections::BTreeMap;
use std::fs;

const DAY: u64 = 86_400_000;

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// ISO week of a day (days since 1970-01-01): (year, week, monday).
pub fn iso_week(day: i64) -> (i64, i64, i64) {
    let wd = (day + 3).rem_euclid(7); // 0 = Monday
    let thu = day - wd + 3;
    let y: i64 = crate::schema::date_of(thu as u64)[..4].parse().unwrap();
    let week = (thu - days_from_civil(y, 1, 1)) / 7 + 1;
    (y, week, day - wd)
}

pub struct Week {
    pub title: String,
    pub from: u64,
    pub to: u64,
}

/// The week before `now` (the one a review on Monday looks back on) or the current one.
pub fn week(now: u64, previous: bool) -> Week {
    let today = (now / DAY) as i64;
    let (_, _, mon) = iso_week(today);
    let mon = if previous { mon - 7 } else { mon };
    let (y, w, _) = iso_week(mon);
    Week { title: format!("Week {y}-W{w:02}"), from: mon as u64 * DAY, to: (mon as u64 + 7) * DAY }
}

fn in_week(w: &Week, t: u64) -> bool {
    t >= w.from && t < w.to
}

fn date_in(w: &Week, d: Option<&String>) -> bool {
    d.is_some_and(|d| d.as_str() >= crate::schema::date_of(w.from / DAY).as_str() && d.as_str() < crate::schema::date_of(w.to / DAY).as_str())
}

/// The review's text (markdown body without frontmatter).
pub fn body(b: &Brain, w: &Week) -> String {
    let link = |i: usize| format!("[[{}]]", b.notes[i].title);
    let (ev, _) = crate::activity::read(&b.root, None, 5000);
    let ev: Vec<&serde_json::Value> = ev.iter().filter(|e| in_week(w, e["t"].as_u64().unwrap_or(0))).collect();
    let mut by_ai: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new(); // reads, writes, tokens
    for e in &ev {
        let who = e["who"].as_str().unwrap_or("").to_string();
        if who == "you" || who == "terminal" || who == "pirot" {
            continue;
        }
        let x = by_ai.entry(who).or_default();
        match e["op"].as_str().unwrap_or("") {
            "write" | "propose" => x.1 += 1,
            _ => x.0 += 1,
        }
        x.2 += e["tok"].as_u64().unwrap_or(0) as usize;
    }
    let mut s = String::new();
    let new: Vec<usize> = (0..b.notes.len()).filter(|&i| !b.notes[i].src && !b.notes[i].rel.starts_with("Reviews/") && (date_in(w, b.notes[i].meta.get("created")) || (b.notes[i].meta.get("created").is_none() && in_week(w, b.notes[i].mtime)))).collect();
    let kind = |i: usize| b.notes[i].meta.get("type").cloned().unwrap_or_default();
    let decisions: Vec<usize> = new.iter().copied().filter(|&i| kind(i) == "decision").collect();
    let lessons: Vec<usize> = new.iter().copied().filter(|&i| kind(i) == "lesson").collect();
    let replaced: Vec<usize> = (0..b.notes.len()).filter(|&i| date_in(w, b.notes[i].meta.get("valid_until"))).collect();
    let closed: Vec<usize> = (0..b.notes.len()).filter(|&i| kind(i) == "open" && date_in(w, b.notes[i].meta.get("closed"))).collect();
    let opened: Vec<usize> = new.iter().copied().filter(|&i| kind(i) == "open").collect();
    let still: Vec<usize> = crate::worklist::open_items(b, "", false).into_iter().filter(|&i| b.notes[i].meta.get("priority").is_some_and(|p| p == "high")).collect();

    s.push_str(&format!("{} new or changed {} this week", new.len(), if new.len() == 1 { "memory" } else { "memories" }));
    if !by_ai.is_empty() {
        let parts: Vec<String> = by_ai.iter().map(|(k, (r, wr, t))| format!("{k} read {r}× and saved {wr}× ({} served)", if *t >= 1000 { format!("~{}k tokens", (t + 500) / 1000) } else { format!("~{t} tokens") })).collect();
        s.push_str(&format!("; {}", parts.join(", ")));
    }
    s.push_str(".\n");
    let list = |s: &mut String, h: &str, v: &[usize], f: &dyn Fn(usize) -> String| {
        if !v.is_empty() {
            s.push_str(&format!("\n## {h}\n"));
            for &i in v.iter().take(15) {
                s.push_str(&format!("- {}\n", f(i)));
            }
            if v.len() > 15 {
                s.push_str(&format!("- and {} more\n", v.len() - 15));
            }
        }
    };
    list(&mut s, "Decided", &decisions, &|i| if b.notes[i].summary.is_empty() { link(i) } else { format!("{}: {}", link(i), b.notes[i].summary) });
    list(&mut s, "Replaced", &replaced, &|i| format!("{} by {}", link(i), b.notes[i].meta.get("superseded_by").cloned().unwrap_or_default()));
    list(&mut s, "Learned", &lessons, &|i| format!("{}: {}", link(i), b.notes[i].meta.get("rule").cloned().unwrap_or_default()));
    list(&mut s, "Closed", &closed, &|i| link(i));
    list(&mut s, "Opened", &opened, &|i| link(i));
    list(&mut s, "Still open, high priority", &still, &|i| link(i));
    let waiting = crate::inbox::count(&b.root);
    let cfg = crate::config::Config::load(&b.root);
    let score = crate::health::score(b, &crate::health::check(b, &cfg));
    let gaps = crate::negcache::gaps(b);
    s.push_str("\n## For you\n");
    s.push_str(&format!("- Health {score} of 100.\n"));
    if waiting > 0 {
        s.push_str(&format!("- {waiting} {} in Review.\n", if waiting == 1 { "proposal waits" } else { "proposals wait" }));
    }
    for g in gaps.iter().take(5) {
        s.push_str(&format!("- Asked {}× with no answer: \"{}\"\n", g.n, g.q));
    }
    let runs: Vec<crate::maintain::Run> = crate::maintain::history(b).into_iter().filter(|r| in_week(w, r.t)).collect();
    for r in runs {
        s.push_str(&format!("- Maintenance by {}: {}, {} proposal(s).\n", r.tool, r.status, r.proposals));
    }
    s
}

/// Write the note for the previous week (or the current one) unless it exists. Returns its title.
pub fn write(b: &mut Brain, previous: bool) -> Result<(String, bool), String> {
    let w = week(crate::activity::now_ms(), previous);
    if b.resolve_exact(&w.title).is_some() {
        return Ok((w.title, false));
    }
    let today = crate::schema::today();
    let summary = format!("What happened in the brain from {} to {}.", crate::schema::date_of(w.from / DAY), crate::schema::date_of(w.to / DAY - 1));
    let text = format!("---\ntype: review\ntitle: {}\nsummary: {summary}\ntags: [review]\nby: pirot\ncreated: {today}\n---\n# {}\n\n{}", w.title, w.title, body(b, &w));
    let dir = b.root.join("Reviews");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let p = dir.join(format!("{}.md", w.title));
    if p.exists() {
        return Ok((w.title, false));
    }
    crate::text::write_atomic(&p, text).map_err(|e| e.to_string())?;
    b.reload(true);
    crate::activity::log(&b.root, "pirot", "review", &w.title, &[], 0);
    Ok((w.title, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_weeks() {
        let d = |y, m, dd| days_from_civil(y, m, dd);
        assert_eq!(iso_week(d(2026, 12, 20)).1, 51);
        assert_eq!(iso_week(d(2027, 1, 1)), (2026, 53, d(2026, 12, 28)));
        assert_eq!(iso_week(d(2025, 12, 29)).0, 2026);
        assert_eq!(iso_week(d(2025, 12, 29)).1, 1);
        let w = week(d(2026, 12, 23) as u64 * DAY + 5, true);
        assert_eq!(w.title, "Week 2026-W51");
    }

    #[test]
    fn review_is_written_once() {
        let dir = std::env::temp_dir().join(format!("pirot-week-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let t = crate::schema::today();
        fs::write(dir.join("D.md"), format!("---\ntype: decision\ncreated: {t}\nsummary: Ship on Fridays.\n---\n# Release day\n\nFriday.\n")).unwrap();
        let mut b = Brain::open(&dir).unwrap();
        let (title, made) = write(&mut b, false).unwrap();
        assert!(made);
        let raw = fs::read_to_string(dir.join("Reviews").join(format!("{title}.md"))).unwrap();
        assert!(raw.contains("## Decided\n- [[Release day]]: Ship on Fridays.") && raw.contains("type: review"), "{raw}");
        assert!(!write(&mut b, false).unwrap().1, "never written twice");
        let _ = fs::remove_dir_all(dir);
    }
}
