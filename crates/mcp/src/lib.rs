//! FTPCraft's MCP server: [Model Context Protocol](https://modelcontextprotocol.io) over stdio,
//! newline-delimited JSON-RPC 2.0. It runs its own headless engine session and exposes a
//! small set of tools. Every tool checks the [`Policy`] first.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod policy;
mod tools;

use std::io::{BufRead, Write};

use ftpcraft_engine::Session;
use serde_json::{Value as Json, json};

pub use policy::Policy;

/// Protocol versions we speak, newest first.
pub const SUPPORTED_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// Longest request line we accept.
const MAX_LINE: usize = 1 << 20;

pub struct Server {
    pub session: Session,
    pub policy: Policy,
}

fn reply(id: &Json, result: Json) -> Json {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: &Json, code: i64, message: &str) -> Json {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

impl Server {
    pub fn new(session: Session, policy: Policy) -> Self {
        Self { session, policy }
    }

    /// Handle one JSON-RPC line; `None` for notifications (no reply).
    pub fn handle_line(&mut self, line: &str) -> Option<Json> {
        if line.len() > MAX_LINE {
            return Some(error(&Json::Null, -32600, "request too large"));
        }
        let req: Json = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => return Some(error(&Json::Null, -32700, &format!("parse error: {e}"))),
        };
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Json::as_str).unwrap_or_default();
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
        // Notifications carry no id and get no answer.
        let id = id?;
        Some(match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Json::as_str).unwrap_or_default();
                let version = SUPPORTED_VERSIONS
                    .iter()
                    .find(|v| **v == asked)
                    .unwrap_or(&SUPPORTED_VERSIONS[0]);
                reply(
                    &id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": {"tools": {"listChanged": false}},
                        "serverInfo": {"name": "ftpcraft", "title": "FTPCraft", "version": env!("CARGO_PKG_VERSION")},
                        "instructions": "FTPCraft transfers files between this computer and SFTP/FTP/FTPS servers. \
                            Call list_servers, then connect. Local paths must be inside the folders the user allowed; \
                            some tools may be unavailable because of the user's safety settings.",
                    }),
                )
            }
            "ping" => reply(&id, json!({})),
            "tools/list" => reply(
                &id,
                json!({"tools": tools::definitions(&self.policy, self.session.settings.mcp_sync_run)}),
            ),
            "tools/call" => {
                let name = params.get("name").and_then(Json::as_str).unwrap_or_default();
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let result = match tools::call(self, name, &args) {
                    Ok(v) => json!({
                        "content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default()}],
                        "structuredContent": v,
                        "isError": false,
                    }),
                    // Tool failures are results the agent can read, not protocol errors.
                    Err(msg) => json!({"content": [{"type": "text", "text": msg}], "isError": true}),
                };
                reply(&id, result)
            }
            _ => error(&id, -32601, &format!("method not found: {method}")),
        })
    }

    /// Serve until stdin closes.
    pub fn serve(&mut self, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
        for line in input.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            if let Some(answer) = self.handle_line(&line) {
                writeln!(output, "{answer}")?;
                output.flush()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
