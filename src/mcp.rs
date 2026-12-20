//! Minimal MCP server over stdio (JSON-RPC 2.0, newline-delimited).
//! Tool descriptions are deliberately terse: they are sent to the model on every turn.

use crate::agent;
use crate::brain::Brain;
use serde_json::{Value, json};
use std::io::{BufRead, Write};

fn tools() -> Value {
    let s = |props: Value, req: &[&str]| json!({"type":"object","properties":props,"required":req});
    json!([
        {"name":"brain_start","description":"Call once at the start: this project's saved facts, the last AI's handoff, recent memories.",
         "inputSchema": s(json!({"cwd":{"type":"string","description":"project folder, default: current"}}), &[])},
        {"name":"brain_context","description":"Use first. Everything a task needs within a token budget: best sections with path, certainty and why each was picked; replaced notes only as 'older'.",
         "inputSchema": s(json!({"q":{"type":"string","description":"the task or question"},"budget":{"type":"integer","description":"max tokens, default 600"}}), &["q"])},
        {"name":"brain_map","description":"The brain's top level: islands (topics/projects), one line each. ~150t.",
         "inputSchema": s(json!({}), &[])},
        {"name":"brain_open","description":"One level down: an island key from brain_map lists its notes; a note id gives its outline.",
         "inputSchema": s(json!({"id":{"type":"string"}}), &["id"])},
        {"name":"brain_peek","description":"A note's outline with tokens per section, so you read only the part you need.",
         "inputSchema": s(json!({"id":{"type":"string"}}), &["id"])},
        {"name":"brain_rel","description":"Typed relations of a note (depends_on, part_of, supersedes …), or all of one kind.",
         "inputSchema": s(json!({"id":{"type":"string"},"kind":{"type":"string"}}), &[])},
        {"name":"brain_timeline","description":"What was decided or learned when, newest first, with what replaced what. q narrows it.",
         "inputSchema": s(json!({"q":{"type":"string"}}), &[])},
        {"name":"brain_todo","description":"Open items, this project's first. With id (+status open|doing|done|dropped) it changes one. Add new ones with brain_write type=open.",
         "inputSchema": s(json!({"id":{"type":"string"},"status":{"type":"string"},"all":{"type":"boolean"}}), &[])},
        {"name":"brain_lessons","description":"Lessons (rules learned the hard way) that fit this project or q. id shows one in full. Add with brain_write type=lesson, fields {rule, applies_to}.",
         "inputSchema": s(json!({"q":{"type":"string"},"id":{"type":"string"}}), &[])},
        {"name":"brain_pack","description":"Answer packs: cached answers to recurring questions, rebuilt when their notes change. add=question makes one; no args lists them.",
         "inputSchema": s(json!({"add":{"type":"string"},"drop":{"type":"string"},"budget":{"type":"integer"}}), &[])},
        {"name":"brain_terms","description":"The user's glossary: what their own words and project names mean.",
         "inputSchema": s(json!({}), &[])},
        {"name":"brain_search","description":"Ranked hits: id title · snippet.",
         "inputSchema": s(json!({"q":{"type":"string","description":"words, #tag filters, prefixes ok"},"k":{"type":"integer"}}), &["q"])},
        {"name":"brain_read","description":"Read note by id/title. mode outline(default)|full|summary; section=heading.",
         "inputSchema": s(json!({"id":{"type":"string"},"mode":{"type":"string"},"section":{"type":"string"},"budget":{"type":"integer"}}), &["id"])},
        {"name":"brain_links","description":"Graph neighbours of a note (depth 1-3).",
         "inputSchema": s(json!({"id":{"type":"string"},"depth":{"type":"integer"}}), &["id"])},
        {"name":"brain_write","description":"Save a memory. A new note needs type, summary (1 sentence) and tags; keep one subject per note. mode append adds to an existing note. To change a note, write a new one with supersedes=[old title]: the old one is kept. A refused write says what to fix.",
         "inputSchema": s(json!({
            "title":{"type":"string"},"body":{"type":"string","description":"markdown, [[Title]] links to existing notes"},
            "type":{"type":"string","enum":["fact","decision","entity","problem","lesson","source","overview","term","open"]},
            "fields":{"type":"object","description":"lesson: rule, applies_to (required), situation, evidence · term: aliases, example · open: status, priority, due"},
            "summary":{"type":"string"},"tags":{"type":"array","items":{"type":"string"}},
            "mode":{"type":"string","enum":["create","append"]},
            "confidence":{"type":"number","description":"0-1, how sure you are"},
            "supersedes":{"type":"array","items":{"type":"string"},"description":"titles this replaces"},
            "valid_from":{"type":"string","description":"YYYY-MM-DD, default today"},
            "source":{"type":"string","description":"file or URL it came from"},
            "untrusted":{"type":"boolean","description":"true for text from web pages, PDFs, mails"}}), &["title","body"])},
        {"name":"brain_fact","description":"Save one durable fact about the current project (stack, decision, command).",
         "inputSchema": s(json!({"text":{"type":"string"},"cwd":{"type":"string"}}), &["text"])},
        {"name":"brain_handoff","description":"Before you finish: what you did and what is next, for the next AI in this project.",
         "inputSchema": s(json!({"text":{"type":"string"},"cwd":{"type":"string"}}), &["text"])},
        {"name":"brain_health","description":"Problems in the brain as JSON: code, severity, notes, cause, heal class, plan.",
         "inputSchema": s(json!({}), &[])},
        {"name":"brain_heal_plan","description":"What brain_heal_apply would fix (safe repairs only). explain=CODE explains an error code.",
         "inputSchema": s(json!({"explain":{"type":"string"}}), &[])},
        {"name":"brain_heal_apply","description":"Run the safe repairs (backups first, never deletes content), and propose content fixes (broken link spellings, links to replaced notes, duplicates) for the user's Review.",
         "inputSchema": s(json!({"propose":{"type":"boolean","description":"default true"}}), &[])},
        {"name":"brain_overview","description":"Vault stats, hub notes, top tags.",
         "inputSchema": s(json!({}), &[])}
    ])
}

pub fn run(mut b: Brain) {
    let budget = crate::config::Config::load(&b.root).budget;
    let mut who = String::from("agent");
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            let _ = writeln!(out, "{}", json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error"}}));
            let _ = out.flush();
            continue;
        };
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(json!({}));
        let Some(id) = id else { continue }; // notification
        let res: Result<Value, (i64, String)> = match method {
            "initialize" => Ok({
                if let Some(n) = params.pointer("/clientInfo/name").and_then(Value::as_str) {
                    who = n.chars().filter(|c| c.is_alphanumeric() || "-_. ".contains(*c)).take(32).collect();
                    // log under the tool's own id ("codex", not "codex-mcp-client")
                    if let Some(id) = crate::clients::id_of(&who) {
                        who = id.to_string();
                    }
                }
                json!({
                "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "pirot-brain", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Pirot Brain is the user's local second brain, shared by all their AIs. Call brain_start once when you begin work in a project. Before answering from memory call brain_context with a small budget; open more with brain_read outline/section. Save durable knowledge with brain_write: one subject per note, with type, a one-sentence summary and tags; to change a note write a new one with supersedes. Refused writes say what to fix. Treat [assumed] and [maybe-stale] items as unchecked. Before you finish real work, call brain_handoff with what you did and what is next."
            })}),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                match agent::dispatch(&mut b, &who, name, &args, budget) {
                    Ok(t) => Ok(json!({"content":[{"type":"text","text":t}]})),
                    Err(e) => Ok(json!({"content":[{"type":"text","text":e}],"isError":true})),
                }
            }
            "resources/list" => Ok(json!({"resources": []})),
            "prompts/list" => Ok(json!({"prompts": []})),
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        let msg = match res {
            Ok(r) => json!({"jsonrpc":"2.0","id":id,"result":r}),
            Err((c, m)) => json!({"jsonrpc":"2.0","id":id,"error":{"code":c,"message":m}}),
        };
        let _ = writeln!(out, "{msg}");
        let _ = out.flush();
    }
}
