# Pirot Brain

[![CI](https://github.com/louisdoering/pirot-brain/actions/workflows/ci.yml/badge.svg)](https://github.com/louisdoering/pirot-brain/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A local second brain for you and your AI. Your AI saves what it learns here, and any AI you use later can read all of it. Folders you already have on your computer can be linked in as synced copies, so an agent can search them in microseconds instead of crawling your disk.

Everything stays on your machine. One Rust binary, a native desktop window, no cloud, no telemetry.

![The graph view: notes as coloured dots, grouped by topic, with Pirot the parrot in the corner](docs/graph.jpg)

## What makes it different

- **Built for agents first.** Answers are plain text with 5-character ids and hard token budgets. `brain_context` returns the best sections that fit the budget, then says how much more there is (`…[+120t]`), so the agent only pays for what it needs.
- **You see your AI think.** When an agent reads or writes, the dots it touches pulse in the graph, Pirot the bird reacts, and the Activity view logs every read and write with the tokens it served.
- **Linked folders.** Drop a folder onto the window. Pirot keeps a read-only, synced copy in `Sources/` (Markdown, notes, code, data), skipping `node_modules`, build output and large files. Originals are never touched.
- **Memories know who wrote them.** Notes saved by an AI carry `by: <agent>` and show up highlighted in the graph and the sidebar.
- **Fast, also when it grows.** With 10,000 notes a search takes about 1 ms and saving a note about 10 ms (measured on an Apple silicon Mac).
- **Plain files.** The brain is a folder of Markdown files. Open it in any editor, back it up, sync it.

## Install on a Mac

**Download** (Apple silicon, macOS 11 or later): get the zip from the [latest release](https://github.com/louisdoering/pirot-brain/releases/latest), unzip it and move `Pirot Brain.app` to your Applications folder.

The app is not notarized by Apple, so macOS blocks it the first time. Try to open it once, then go to System Settings → Privacy & Security and click **Open Anyway**.

On first start Pirot connects Claude Code and Codex if they are installed (see [Connect an AI](#connect-an-ai)). You can turn that off in Settings → AI access.

**Build it yourself** (needs [Rust](https://rustup.rs)):

```bash
./scripts/build-mac.sh
```

This closes a running copy, deletes the old app, builds a release and installs `~/Applications/Pirot Brain.app`. Run it again after every change.

On Linux or Windows, `cargo build --release` gives you `target/release/pirot`. `pirot app` opens the window.

## The app

- **Graph**: every memory and linked file as a dot, coloured by island. Typed relations (`depends_on:: [[X]]`, replacements) as labelled arrows. Focus modes: All, Recent, By AI, Needs care, Archive.
- **Document**: side peek or full page, with properties (type, certainty, confidence, project, valid since/until, replaced by, rule, aliases, private), backlinks and unlinked mentions. Checkboxes can be ticked in place. Renaming a memory updates the links to it. If an AI changes a memory while you edit it, you choose which version stays. Right-click a memory to open, copy, reveal or delete it (with Undo).
- **Review**: what an AI wanted to save and Pirot held back, side by side with what it may contradict. Accept, replace, edit or discard. Pirot's own repair proposals show as a diff.
- **Health**: a score, what needs care with one-click repair, how sure the brain is, islands, questions nobody could answer, this week, maintenance and snapshots with roll back.
- **Activity**: what each AI read and saved, with the tokens it was served.
- **Search** (`⌘K`), which also finds notes when you mistype a word, and **Settings** (`⌘,`).

## How the brain stays good

- **Write gate.** AI writes need a type, a one-sentence summary and tags; links must resolve; duplicates, contradictions, outside (untrusted) text and over-long notes are caught. Clean, confident writes go in; the rest wait in Review. Nothing is overwritten: a change is a new note that `supersedes` the old one, which stays, marked.
- **Certainty.** Every note is confirmed, likely, assumed, maybe-stale (unconfirmed and untouched for half a year), conflicting or replaced. Answers say which.
- **Overview first.** `pirot map` shows the islands, `open` an island's notes, `peek` a note's outline with tokens per section, `read -s` one section. `pirot ask` packs the best sections into a budget and says why each was picked.
- **Answer packs and gaps.** Questions asked three times get a cached answer that rebuilds when its notes change. Questions nothing answers are remembered as gaps.
- **Tiers.** fresh (14 days), in use (90 days or read by an AI), archive. Archive stays searchable and ranks lower.
- **Private.** Notes under `Private/` or with `private: true` are never shown to an AI.
- **Maintenance.** Optional: your own Claude Code or Codex tidies the brain at night (links, fields, duplicates, island descriptions, gaps). It can only propose; Pirot snapshots first, self-tests after, and asks you to keep or roll back if it got worse.
- **Weekly review.** A note per week in `Reviews/`: decided, replaced, learned, opened, closed, what needs you.
- **Health.** `pirot doctor [--json]` with stable error codes, `pirot heal` for the safe fixes (backups first), `heal --propose` for the rest.
- **Meaning search** (optional): set a local Ollama embedding model in `.pirot/config.json` (`embed_model`) and run `pirot index`. Nothing leaves the computer.

## Connect an AI

When the app starts, Pirot connects Claude Code and Codex: an MCP server entry, a short block in `~/.claude/CLAUDE.md` / `~/.codex/AGENTS.md`, a `pirot` command in `~/.local/bin`, and for Claude Code a briefing at session start. An AI can also connect itself: tell it to run `pirot connect`. In Settings, AI access you can switch each tool on or off and pick the model it starts with. Pirot backs up every config file into `.pirot/backups/` before it first changes it, and only touches its own entry and the model line.

Manual setup, for anything else:

### Claude Code

```bash
claude mcp add pirot -s user -- "$HOME/Applications/Pirot Brain.app/Contents/MacOS/pirot" mcp
```

### Other MCP apps

```json
{ "mcpServers": { "pirot": { "command": "/Users/you/Applications/Pirot Brain.app/Contents/MacOS/pirot", "args": ["mcp"] } } }
```

Settings → AI access shows both with your real path, plus a preview of exactly what an agent receives for a question.

Tools: `brain_start`, `brain_context`, `brain_map`, `brain_open`, `brain_peek`, `brain_read`, `brain_search`, `brain_links`, `brain_rel`, `brain_timeline`, `brain_terms`, `brain_todo`, `brain_lessons`, `brain_pack`, `brain_write`, `brain_fact`, `brain_handoff`, `brain_health`, `brain_heal_plan`, `brain_heal_apply`, `brain_overview`. Paste [AGENTS.md](AGENTS.md) into your project's `CLAUDE.md` or `AGENTS.md`.

### Without MCP

While the app is open: `curl "http://127.0.0.1:7777/a/context?q=your+question&budget=400"` (also `search`, `read`, `links`, `overview`; `write` via POST). Set `X-Agent: name` so the activity log knows who asked.

CLI (`pirot help` for all):

```
pirot ask how do we release -b 400
pirot map · pirot open iab · pirot peek wnmil · pirot read wnmil -s Tools
pirot save "Use Postgres" "Because …" --type decision -s "We use Postgres for the API." -t db,api
pirot todo add "Notarize the DMG" --priority high · pirot lesson add "Run tests before release." --applies-to "release"
pirot rel wnmil · pirot timeline release · pirot terms
pirot doctor --json · pirot heal --propose · pirot snapshot take · pirot review
pirot maintain --plan · pirot eval add "how do we release" "Release checklist"
```

## Layout

```
src/
  main.rs      CLI                         schema.rs   note types, fields, certainty
  gui.rs       native window (tao + wry)   gate.rs     write gate
  server.rs    local HTTP API + UI         inbox.rs    review inbox, accept/discard
  brain.rs     notes, links, BM25 index    health.rs   doctor codes, heal 1–3
  index.rs     islands, map/open/peek/ask  relations.rs typed relations, timeline
  agent.rs     answers for CLI/MCP/HTTP    worklist.rs open items, lessons
  mcp.rs       MCP over stdio              glossary.rs terms
  packs.rs     answer packs                negcache.rs unanswered questions
  snapshot.rs  snapshots, rollback         selftest.rs self-test, eval
  maintain.rs  maintenance by your AI      weekly.rs   weekly review
  embed.rs     optional local embeddings   project.rs  briefing, facts, handoffs
  clients.rs / shell.rs  AI connections    sources.rs linked folders
ui/            index.html, app.css, app.js, bird.js (embedded in the binary)
```

Everything under `.pirot/` except `config.json`, `inbox/`, `trash/`, `backups/` and `snapshots/` is derived and rebuilds from the notes. Deleted memories go to `.pirot/trash`, replaced versions to `.pirot/backups/notes`.

## Security

- The server listens on `127.0.0.1` only and rejects requests from other web origins and other host names, so a website you visit can't read your notes.
- No network access, no telemetry.

## Tests

```bash
cargo test
```

## Contributing

Issues and pull requests are welcome – see [CONTRIBUTING.md](CONTRIBUTING.md). Please read the
[Code of Conduct](CODE_OF_CONDUCT.md) first. Security problems: see [SECURITY.md](SECURITY.md).

## License

MIT – see [LICENSE](LICENSE).
