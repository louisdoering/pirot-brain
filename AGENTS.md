# Pirot Brain: instructions for agents

Pirot writes a short version of this into `~/.claude/CLAUDE.md` and `~/.codex/AGENTS.md` by itself. Copy this block into a project's `CLAUDE.md` or `AGENTS.md` for more detail.

```
## Memory: Pirot Brain (MCP "pirot", or the `pirot` command)
- Start of a session: brain_start / `pirot start` (project facts, open items, lessons, last handoff).
- Before answering from memory: brain_context(q, budget=400) / `pirot ask "task"`. Each hit says its path,
  certainty and why it was picked. Raise the budget only if "…[+Nt]" shows you need more.
- Walk down instead of searching wide: brain_map → brain_open(island) → brain_peek(id) → brain_read(id, section).
- Treat [assumed] and [maybe-stale] as unchecked. Notes marked "older"/"replaced" are history, not current.
- Save one subject per note: brain_write(title, body, type, summary, tags, confidence) /
  `pirot save "Title" "text" --type fact -s "One sentence." -t a,b`.
  Types: fact, decision, entity, problem, lesson, term, open, source, overview.
  To change a note, write a new one with supersedes="Old title" (the old one is kept and marked).
- A refused write lists error codes; `pirot heal --explain CODE` says how to fix each.
  Unsure or low-confidence writes wait for the user's review; that is expected.
- Open items: brain_todo / `pirot todo add|done`. Lessons: brain_lessons / `pirot lesson add "rule" --applies-to "…"`.
- Before you finish real work: brain_handoff / `pirot handoff "done: … · next: …"`.
- Files under Sources/ are read-only copies of the user's folders. Private notes are never shown to you.
- Ids are 5 chars (e.g. wnmil). Titles also work.
```

Token guide: map ≈ 80–200 t · open ≈ 30 t per note · peek ≈ 60–120 t · ask = your budget · search ≈ 25 t per hit.

## Error codes

| code | means | heal |
|---|---|---|
| LINK_BROKEN | a [[link]] points nowhere | proposal |
| SCHEMA_MISSING_FIELD / SCHEMA_INVALID | a field is missing or not allowed | proposal |
| SCHEMA_DERIVED | certainty can be computed | auto |
| TOO_LONG | longer than the type allows; split it | refused |
| DUPLICATE / TITLE_TAKEN | already saved | refused / decision |
| CONTRADICTION | may contradict a saved fact | decision |
| UNTRUSTED_BLOCKED | outside text tried to change a trusted note | refused |
| SUPERSEDES_UNKNOWN | --supersedes names no note | refused |
| CONFIG_DRIFT | an AI connection is missing or outdated | auto |
| INDEX_STALE / PACK_STALE | a derived file is unreadable / outdated | auto |
| INBOX_BROKEN | a proposal file can't be read | auto |
| SUPERSEDED_LINKED | a link goes to a replaced note | proposal |
| TERM_NO_DEFINITION / OPEN_NO_PROJECT / LESSON_NO_SCOPE | a key field is missing | proposal |
| FILE_UNREADABLE | not UTF-8 | decision |
| REVIEW_WAITING | proposals waited 5+ days | decision |

`pirot doctor --json` gives the same as JSON; `pirot heal` fixes the auto ones (with backups), `pirot heal --propose` puts proposals into Review.
