//! `picrg --mcp`: lets AI apps that can't run commands search images.
//!
//! MCP is one JSON message per line: requests on stdin, answers on stdout.
//! Each search runs picrg itself, so it behaves exactly like the command line.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Apps give up on a tool after about a minute. Stop before that: what has been read
/// is saved, so the next call continues.
const TIME_LIMIT: Duration = Duration::from_secs(45);
/// Longer answers would crowd out the rest of the conversation.
const MAX_BYTES: usize = 30_000;

pub fn serve() -> Result<()> {
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => answer(&message),
            Err(e) => Some(error(Value::Null, -32700, &e.to_string())),
        };
        if let Some(reply) = reply {
            let mut out = io::stdout().lock();
            writeln!(out, "{reply}")?;
            out.flush()?;
        }
    }
    Ok(())
}

/// Notifications have no id and get no answer.
fn answer(message: &Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    let params = &message["params"];
    let result = match message["method"].as_str()? {
        "initialize" => json!({
            // The parts used here are the same in every version, so agree to any.
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "picrg", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": [tool()] }),
        "tools/call" if params["name"] == "search_images" => {
            let (text, failed) = match search(&params["arguments"]) {
                Ok(found) => found,
                Err(e) => (format!("{e:#}"), true),
            };
            json!({ "content": [{ "type": "text", "text": text }], "isError": failed })
        }
        "tools/call" => return Some(error(id, -32602, "unknown tool")),
        _ => return Some(error(id, -32601, "method not found")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tool() -> Value {
    json!({
        "name": "search_images",
        "description": "Search the text inside images on this computer: screenshots, photos, \
            scans, receipts. Use it to find which image contains some words, before opening \
            images one by one. Returns path:line for each match. OCR can misread, so finding \
            nothing does not prove the text is absent.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Words or regular expression. Lowercase ignores case. \
                        Empty returns all the text.",
                },
                "path": {
                    "type": "string",
                    "description": "Full path of a folder or image to search",
                },
                "context": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Also return this many lines above and below each match",
                },
            },
            "required": ["pattern", "path"],
        },
        "annotations": { "readOnlyHint": true, "openWorldHint": false },
    })
}

/// Returns the text for the agent, and whether the search failed.
fn search(arguments: &Value) -> Result<(String, bool)> {
    let text = |name: &str| {
        arguments[name]
            .as_str()
            .with_context(|| format!("{name} is missing"))
    };
    let (pattern, path) = (text("pattern")?, text("path")?);
    let path = match (path.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => path.into(),
    };
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--smart-case")
        .arg(format!(
            "--context={}",
            arguments["context"].as_u64().unwrap_or(0)
        ))
        .arg(format!("--regexp={pattern}"))
        .arg("--")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // Read both while it runs: a full pipe would make it wait forever.
    let (stdout, stderr) = (collect(child.stdout.take()), collect(child.stderr.take()));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if started.elapsed() > TIME_LIMIT {
            child.kill()?;
            child.wait()?;
            break None;
        }
        thread::sleep(Duration::from_millis(10));
    };
    let mut found = stdout.join().unwrap_or_default();
    let notes = stderr.join().unwrap_or_default();

    if found.len() > MAX_BYTES {
        let end = found.floor_char_boundary(MAX_BYTES);
        found.truncate(found[..end].rfind('\n').map_or(end, |at| at + 1));
        found.push_str("(More matches left out. Use a narrower pattern or path.)\n");
    }
    let code = status.map(|status| status.code());
    if code == Some(Some(1)) {
        found.push_str("No match.\n");
    }
    found.push_str(&notes);
    if code.is_none() {
        found
            .push_str("Not finished: some images are still unread. Call this again to continue.\n");
    }
    Ok((found, !matches!(code, None | Some(Some(0 | 1)))))
}

fn collect(pipe: Option<impl Read + Send + 'static>) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            // If this fails midway, what was read so far is still useful.
            let _ = pipe.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_requests_and_ignores_notifications() {
        let ask = |method: &str| answer(&json!({ "id": 7, "method": method, "params": {} }));
        assert_eq!(ask("ping").unwrap()["id"], 7);
        assert_eq!(ask("nonsense").unwrap()["error"]["code"], -32601);
        let tools = ask("tools/list").unwrap();
        assert_eq!(tools["result"]["tools"][0]["name"], "search_images");
        assert!(answer(&json!({ "method": "notifications/initialized" })).is_none());
    }
}
