//! Starter memories for a fresh brain (only written if the files don't exist).

use std::fs;
use std::path::Path;

const NOTES: &[(&str, &str)] = &[
    (
        "Welcome to Pirot.md",
        "---\ntags: [start]\nsummary: What Pirot Brain is and how to use it.\n---\n# Welcome to Pirot\n\nPirot Brain is a second brain that you and your AI share. Everything is plain Markdown on this computer, indexed in milliseconds.\n\n## How it works\n- Your AI saves what it learns here, so the next conversation, or a different AI, already knows it. See [[How AI uses Pirot]].\n- Link folders you already have, and Pirot keeps a searchable copy. See [[Linked folders]].\n- Every dot in the graph is a memory or a file. Lines are `[[links]]` between them.\n- Watch reads and writes live in Activity. Pirot the bird reacts when an agent touches your brain.\n\n## Keys\n- `⌘K` search and commands\n- `⌘N` new memory\n- `⌘E` edit the open memory\n- `⌘,` settings\n- `Esc` close\n",
    ),
    (
        "How AI uses Pirot.md",
        "---\ntags: [ai, start]\nsummary: Connecting Claude, Codex or any MCP client, and the tools they get.\n---\n# How AI uses Pirot\n\nPirot speaks the Model Context Protocol (MCP). Open Settings, then AI access, for the exact command for your machine.\n\n## Tools\n- `brain_context` returns the most relevant sections that fit a token budget. Agents call this first.\n- `brain_search` returns ranked hits as `id title · snippet`.\n- `brain_read` returns an outline first, then single sections on request.\n- `brain_links` returns neighbours in the graph.\n- `brain_write` saves a memory (create, append or replace).\n- `brain_overview` returns hubs, tags and counts.\n\n## Why it is cheap\nAnswers are plain text with 5-character ids and hard token budgets. An agent reads a 300-token pack instead of whole files. More in [[Writing good memories]].\n",
    ),
    (
        "Linked folders.md",
        "---\ntags: [start]\nsummary: Mirror folders from your computer into the brain.\n---\n# Linked folders\n\nDrop a folder onto the window, or open Settings, then Linked folders, then Link a folder.\n\n- Pirot copies text files (Markdown, notes, code, data) into `Sources/<folder>`.\n- The copy stays in sync. Changed files are copied again, deleted files disappear.\n- Your originals are only read, never changed.\n- Copies are read-only here. To change a file, open the original.\n- Agents search copies just like memories, without walking your disk every time.\n\nSee also [[Welcome to Pirot]].\n",
    ),
    (
        "Writing good memories.md",
        "---\ntags: [ai]\nsummary: Conventions that keep the brain useful for both humans and agents.\n---\n# Writing good memories\n\n## One idea per memory\nShort memories rank better and cost fewer tokens to read.\n\n## Link generously\nWrite `[[Title]]` whenever you mention another memory. Links pull neighbours into an agent's context automatically.\n\n## Tag what matters\nUse `#project`, `#decision`, `#person` or anything you like. Search with `#tag` to filter.\n\n## Let the AI append\nAgents use `brain_write` with `mode: append`, so facts pile up in the right memory instead of scattering.\n\nRelated: [[How AI uses Pirot]], [[Inbox]].\n",
    ),
    (
        "Inbox.md",
        "---\ntags: [inbox]\nsummary: Quick captures, to be linked later.\n---\n# Inbox\n\nDrop quick thoughts here. Ask your AI to file them into the right memories later.\n\n- Try asking your AI: \"remember that I prefer short answers\"\n",
    ),
];

pub fn write(dir: &Path) {
    for (rel, body) in NOTES {
        let p = dir.join(rel);
        if p.exists() {
            continue;
        }
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&p, body);
    }
}
