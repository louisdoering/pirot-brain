//! What a memory written by an AI looks like: one of a few fixed types, a one-sentence summary,
//! where it came from, since when it holds, what it replaces and how sure the writer was.
//!
//! Everything is plain YAML-ish frontmatter on top of the Markdown, so the files stay readable
//! and editable by hand. Notes without these fields (older ones, your own) keep working.

use crate::text::fold;

/// (type, what belongs in it, token limit for the body)
pub const TYPES: &[(&str, &str, usize)] = &[
    ("fact", "one durable statement that is true now", 350),
    ("decision", "what was decided, why, and what was rejected", 450),
    ("entity", "a person, tool, service or project and what matters about it", 450),
    ("problem", "a problem and how it was solved", 650),
    ("lesson", "something learned the hard way, phrased as advice", 350),
    ("source", "a document, page or file and what it says", 1200),
    ("overview", "a map of a topic that links to the notes about it", 1200),
    ("term", "a word used in this brain: what it means (summary) and one example", 250),
    ("open", "a question or task that is not settled yet", 250),
    ("review", "a weekly look back, written by Pirot", 2500),
];

/// Extra frontmatter fields per type: (type, field, required, allowed values or "" for free text).
pub const FIELDS: &[(&str, &str, bool, &str)] = &[
    ("term", "aliases", false, ""),
    ("term", "example", false, ""),
    ("open", "status", false, "open|doing|done|dropped"),
    ("open", "priority", false, "high|normal|low"),
    ("open", "due", false, ""),
    ("lesson", "rule", true, ""),
    ("lesson", "applies_to", true, ""),
    ("lesson", "situation", false, ""),
    ("lesson", "evidence", false, ""),
];

/// How sure the brain is, in words. The number (confidence) ranks; the label is what an AI reads.
pub const CERTAINTY: &[&str] = &["confirmed", "likely", "assumed", "maybe-stale", "conflicting"];

/// The label for a memory: a person confirmed it or it is very sure -> confirmed; only an AI's
/// unchecked claim -> assumed; a known conflict wins over everything.
pub fn certainty_of(confidence: f32, conflict: bool, confirmations: u32) -> &'static str {
    if conflict {
        "conflicting"
    } else if confidence >= 0.9 || confirmations >= 2 {
        "confirmed"
    } else if confidence >= 0.75 {
        "likely"
    } else {
        "assumed"
    }
}

pub fn limit_of(t: &str) -> Option<usize> {
    TYPES.iter().find(|x| x.0 == t).map(|x| x.2)
}

pub fn type_list() -> String {
    TYPES.iter().map(|t| t.0).collect::<Vec<_>>().join(", ")
}

/// Where a memory came from.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Origin {
    /// The AI that wrote it (claude-code, codex, …).
    pub by: String,
    /// The session it was written in, when the tool tells us.
    pub session: String,
    /// The folder or file it was about / taken from.
    pub from: String,
    /// YYYY-MM-DD
    pub date: String,
}

/// A memory before it is saved.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Draft {
    pub title: String,
    pub body: String,
    pub kind: String,
    pub summary: String,
    pub tags: Vec<String>,
    pub project: String,
    /// 0.0 – 1.0, how sure the writer is.
    pub confidence: f32,
    /// YYYY-MM-DD, defaults to the day it was written.
    pub valid_from: String,
    /// Titles or ids of notes this one replaces. They are kept, only marked as replaced.
    pub supersedes: Vec<String>,
    /// Content from outside (web page, PDF, mail): may not replace or extend trusted notes.
    pub untrusted: bool,
    pub origin: Origin,
    /// confirmed | likely | assumed | maybe-stale | conflicting (see CERTAINTY)
    pub certainty: String,
    /// Type-specific fields (see FIELDS), e.g. rule and applies_to for a lesson.
    pub extra: std::collections::BTreeMap<String, String>,
}

fn yaml_str(s: &str) -> String {
    let s = s.replace('\n', " ");
    let risky = s.is_empty() || s.contains(": ") || s.contains(" #") || s.starts_with(['[', '{', '"', '\'', '-', '#', '>', '|', '*', '&', '!', '%', '@', '`']);
    if risky { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) } else { s }
}

/// Undo `yaml_str` (and accept plain values written by hand).
pub fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\''))) {
        v[1..v.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        v.to_string()
    }
}

/// `[a, b]` or `a, b` -> items
pub fn list(v: &str) -> Vec<String> {
    v.trim().trim_matches(['[', ']']).split(',').map(|x| unquote(x).trim_matches(['#']).trim().to_string()).filter(|x| !x.is_empty()).collect()
}

impl Draft {
    /// The file as it will be written: frontmatter, `# Title`, body.
    pub fn render(&self) -> String {
        let mut s = String::from("---\n");
        let mut kv = |k: &str, v: String| {
            if !v.is_empty() {
                s.push_str(&format!("{k}: {v}\n"));
            }
        };
        kv("type", self.kind.clone());
        kv("title", yaml_str(&self.title));
        kv("summary", yaml_str(&self.summary));
        kv("tags", format!("[{}]", self.tags.join(", ")));
        kv("project", yaml_str(&self.project));
        kv("by", self.origin.by.clone());
        kv("session", yaml_str(&self.origin.session));
        kv("from", yaml_str(&self.origin.from));
        kv("created", self.origin.date.clone());
        kv("valid_from", self.valid_from.clone());
        if !self.supersedes.is_empty() {
            kv("supersedes", format!("[{}]", self.supersedes.iter().map(|x| yaml_str(x)).collect::<Vec<_>>().join(", ")));
        }
        for (k, v) in &self.extra {
            kv(k, yaml_str(v));
        }
        kv("confidence", format!("{:.2}", self.confidence.clamp(0.0, 1.0)));
        kv("certainty", self.certainty.clone());
        if self.untrusted {
            kv("trust", "untrusted".into());
        }
        s.push_str("---\n");
        let body = self.body.trim();
        // a leading "# Title" in the body is the same title: don't write it twice
        let body = body.strip_prefix(&format!("# {}", self.title)).map(str::trim_start).unwrap_or(body);
        s.push_str(&format!("# {}\n\n{}\n", self.title.trim(), body));
        s
    }

    /// Fill what the writer may leave out. Never invents content, only bookkeeping.
    pub fn complete(&mut self, today: &str) {
        self.title = self.title.trim().to_string();
        self.kind = self.kind.trim().to_lowercase();
        self.summary = self.summary.trim().to_string();
        if self.confidence <= 0.0 {
            self.confidence = 0.7;
        }
        if self.origin.date.is_empty() {
            self.origin.date = today.to_string();
        }
        if self.valid_from.is_empty() {
            self.valid_from = today.to_string();
        }
        if self.kind == "open" {
            self.extra.entry("status".into()).or_insert_with(|| "open".into());
            self.extra.entry("priority".into()).or_insert_with(|| "normal".into());
        }
        self.extra.retain(|_, v| !v.trim().is_empty());
        if self.certainty.is_empty() {
            self.certainty = certainty_of(self.confidence, false, 0).into();
        }
        let mut seen = vec![];
        self.tags = self
            .tags
            .iter()
            .map(|t| t.trim().trim_start_matches('#').to_lowercase().replace(' ', "-"))
            .filter(|t| !t.is_empty() && !seen.contains(&fold(t)) && {
                seen.push(fold(t));
                true
            })
            .collect();
    }
}

/// Today as YYYY-MM-DD in local time.
pub fn today() -> String {
    std::process::Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| s.len() == 10)
        .unwrap_or_else(|| {
            // fallback: UTC from the clock
            let d = crate::activity::now_ms() / 86_400_000;
            let (y, m, dd) = civil(d as i64);
            format!("{y:04}-{m:02}-{dd:02}")
        })
}

/// Days since 1970-01-01 as YYYY-MM-DD.
pub fn date_of(days: u64) -> String {
    let (y, m, d) = civil(days as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970-01-01 -> (year, month, day). Howard Hinnant's algorithm.
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_round_trips_through_the_parser() {
        let mut d = Draft {
            title: "Deploy: use the release script".into(),
            body: "Run `./scripts/build-mac.sh`. It deletes the old app first.".into(),
            kind: "fact".into(),
            summary: "Deploys go through build-mac.sh, which replaces the old app.".into(),
            tags: vec!["#Deploy".into(), "mac".into(), "deploy".into()],
            project: "xyz_brain".into(),
            supersedes: vec!["Old deploy".into()],
            origin: Origin { by: "codex".into(), session: "s1".into(), from: "/p".into(), date: String::new() },
            ..Default::default()
        };
        d.complete("2026-12-20");
        assert_eq!(d.tags, vec!["deploy", "mac"]);
        let n = crate::brain::parse_note("Deploy.md", &d.render(), 0);
        assert_eq!(n.title, "Deploy: use the release script");
        assert_eq!(n.summary, d.summary);
        assert_eq!(n.meta.get("type").map(String::as_str), Some("fact"));
        assert_eq!(n.meta.get("confidence").map(String::as_str), Some("0.70"));
        assert_eq!(list(&n.meta["supersedes"]), vec!["Old deploy"]);
        assert_eq!(n.by, "codex");
        assert_eq!(n.meta.get("certainty").map(String::as_str), Some("assumed"));
        assert_eq!(n.heads.first().map(|h| h.1.as_str()), Some("Deploy: use the release script"));
    }

    #[test]
    fn certainty_labels() {
        assert_eq!(certainty_of(0.95, false, 0), "confirmed");
        assert_eq!(certainty_of(0.6, false, 2), "confirmed");
        assert_eq!(certainty_of(0.8, false, 0), "likely");
        assert_eq!(certainty_of(0.5, false, 0), "assumed");
        assert_eq!(certainty_of(0.99, true, 5), "conflicting");
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_807), (2026, 12, 20));
    }
}
