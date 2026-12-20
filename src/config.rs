//! Settings, stored as JSON in `<vault>/.pirot/config.json`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Source {
    /// Folder name inside `Sources/` (unique).
    pub name: String,
    /// Absolute path of the original folder.
    pub path: String,
    pub enabled: bool,
    /// Unix ms of the last finished sync (0 = never).
    pub last_sync: u64,
    pub files: usize,
    pub bytes: u64,
    /// Last sync error, empty when fine.
    pub error: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    /// dark | light | system
    pub theme: String,
    /// sans | serif | mono  (document font)
    pub font: String,
    /// peek | page  (how a memory opens from the graph)
    pub open_mode: String,
    pub companion: bool,
    pub motion: bool,
    /// Always show node labels in the graph.
    pub labels: bool,
    /// Show linked-folder files as nodes in the graph.
    pub graph_sources: bool,
    /// Default token budget for brain_context.
    pub budget: usize,
    /// Minutes between automatic folder syncs (0 = only manual).
    pub sync_minutes: u64,
    /// Files larger than this are skipped when syncing.
    pub max_file_kb: u64,
    /// File extensions that are copied and indexed.
    pub extensions: Vec<String>,
    /// Folder names that are never copied.
    pub exclude: Vec<String>,
    pub sources: Vec<Source>,
    /// Register Pirot with newly found AI tools on start.
    pub auto_connect: bool,
    /// AI tools the user disconnected; auto-connect leaves them alone.
    pub ai_off: Vec<String>,
    /// Put a `pirot` command on the PATH (~/.local/bin).
    pub shell_cmd: bool,
    /// Write a short "how to use the brain" block into each AI's global instruction file.
    pub shell_notes: bool,
    /// Claude Code: print the project briefing when a session starts.
    pub brief_on_start: bool,
    /// AI writes: auto (clean + confident are saved, the rest waits for review) | all (everything waits) | off.
    pub review: String,
    /// Confidence an AI write needs to skip review in `auto` mode.
    pub auto_accept: f32,
    /// Local embedding model for meaning search (Ollama), empty = off.
    pub embed_model: String,
    /// Maintenance by the user's own AI (Claude Code or Codex), off by default.
    pub maint_on: bool,
    /// claude-code | codex | "" (the first one installed)
    pub maint_tool: String,
    /// Local hours a scheduled run may start in, e.g. "1-6".
    pub maint_window: String,
    pub maint_every_days: u64,
    pub maint_minutes: u64,
    /// Unix ms of the last run (scheduled or by hand).
    pub maint_last: u64,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            theme: "light".into(),
            font: "serif".into(),
            open_mode: "peek".into(),
            companion: true,
            motion: true,
            labels: false,
            graph_sources: true,
            budget: 600,
            sync_minutes: 15,
            max_file_kb: 512,
            extensions: [
                "md", "markdown", "txt", "rst", "org", "csv", "json", "yaml", "yml", "toml", "xml", "html", "css", "js", "jsx", "ts", "tsx",
                "py", "rs", "go", "java", "kt", "swift", "c", "h", "cpp", "hpp", "cs", "rb", "php", "sh", "sql", "lua", "tex",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            exclude: ["node_modules", "target", "dist", "build", ".git", "__pycache__", "venv", ".venv", "Library"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            sources: vec![],
            auto_connect: true,
            shell_cmd: true,
            shell_notes: true,
            brief_on_start: true,
            review: "auto".into(),
            embed_model: String::new(),
            maint_on: false,
            maint_tool: String::new(),
            maint_window: "1-6".into(),
            maint_every_days: 7,
            maint_minutes: 15,
            maint_last: 0,
            auto_accept: 0.8,
            ai_off: vec![],
        }
    }
}

pub fn path(vault: &Path) -> PathBuf {
    vault.join(".pirot/config.json")
}

impl Config {
    pub fn load(vault: &Path) -> Config {
        fs::read_to_string(path(vault)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self, vault: &Path) -> Result<(), String> {
        let p = path(vault);
        if let Some(d) = p.parent() {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let tmp = p.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self).unwrap()).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }

    /// Lower-cased extensions without dots.
    pub fn exts(&self) -> Vec<String> {
        self.extensions.iter().map(|e| e.trim().trim_start_matches('.').to_lowercase()).filter(|e| !e.is_empty()).collect()
    }
}
