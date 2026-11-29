//! FTPCraft without a window: runs the same engine commands as the GUI.
//!
//! ```text
//! ftpcraft-cli commands                      list all commands as JSON
//! ftpcraft-cli exec <command> [params-json]  run one command, print the JSON result
//! ftpcraft-cli ls [path]                     list a local folder
//! ftpcraft-cli run                           read {"command": …, "params": …} lines from stdin
//! options: --demo (fake servers), --lang de|en
//! ```
//! Each command waits for background work (server connections) before answering; events
//! such as "password required" or "unknown host key" are part of the reply.
//! The MCP server (`ftpcraft-cli mcp`) follows in milestone M6.

use std::io::{BufRead, Write};
use std::process::ExitCode;

use ftpcraft_engine::{COMMANDS, Session, demo};
use ftpcraft_i18n::{Lang, tr};
use serde_json::{Value as Json, json};

const USAGE: &str = "usage: ftpcraft-cli [--demo] [--lang de|en] <commands | exec COMMAND [PARAMS] | ls [PATH] | run>";
/// Longest line accepted on stdin by `run`.
const MAX_LINE: usize = 1 << 20;
/// Longest wait for background work after a command.
const WAIT: std::time::Duration = std::time::Duration::from_secs(60);

fn main() -> ExitCode {
    let mut demo_mode = false;
    let mut lang = Lang::from_env();
    let mut rest = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--demo" => demo_mode = true,
            "--lang" => {
                lang = match args.next().as_deref() {
                    Some("de") => Lang::De,
                    _ => Lang::En,
                }
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            _ => rest.push(a),
        }
    }
    ftpcraft_i18n::set_lang(lang);
    let mut session = if demo_mode { demo::session() } else { Session::new() };

    match rest.first().map(String::as_str) {
        Some("commands") => {
            let list: Vec<_> = COMMANDS.iter().map(|c| c.info(&session)).collect();
            print_json(&json!(list));
            ExitCode::SUCCESS
        }
        Some("exec") => {
            let Some(id) = rest.get(1) else { return usage() };
            let params = match rest.get(2).map(|p| serde_json::from_str::<Json>(p)) {
                None => json!({}),
                Some(Ok(v)) => v,
                Some(Err(e)) => {
                    eprintln!("{}: {e}", tr("Invalid JSON"));
                    return ExitCode::from(2);
                }
            };
            let r = session.execute(id, &params);
            session.wait_idle(WAIT);
            for e in session.take_events() {
                eprintln!("{}", serde_json::to_string(&e).unwrap_or_default());
            }
            report(r)
        }
        Some("ls") => {
            if let Some(path) = rest.get(1)
                && let Err(e) = session.execute("pane.open", &json!({"side": "local", "path": path}))
            {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
            report(session.execute("pane.list", &json!({"side": "local"})))
        }
        Some("run") => run_lines(&mut session),
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn print_json(v: &Json) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn report(r: ftpcraft_engine::Result<Json>) -> ExitCode {
    match r {
        Ok(v) => {
            print_json(&v);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// One JSON request per line in, one JSON reply per line out. Demo time advances by
/// `{"command": "tick", "params": {"seconds": 1}}`.
fn run_lines(session: &mut Session) -> ExitCode {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = if line.len() > MAX_LINE {
            json!({"ok": false, "error": tr("Line too long")})
        } else {
            match serde_json::from_str::<Json>(&line) {
                Err(e) => json!({"ok": false, "error": format!("{}: {e}", tr("Invalid JSON"))}),
                Ok(req) => {
                    let id = req.get("command").and_then(Json::as_str).unwrap_or_default();
                    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
                    if id == "tick" {
                        let secs = params
                            .get("seconds")
                            .and_then(Json::as_f64)
                            .unwrap_or(1.0)
                            .clamp(0.0, 3600.0);
                        let mut left = secs;
                        while left > 0.0 {
                            session.tick(left.min(0.1));
                            left -= 0.1;
                        }
                        json!({"ok": true, "result": {}})
                    } else {
                        let r = session.execute(id, &params);
                        // Background work (server connections) finishes before we answer.
                        session.wait_idle(WAIT);
                        let events = session.take_events();
                        match r {
                            Ok(v) => json!({"ok": true, "result": v, "events": events}),
                            Err(e) => json!({"ok": false, "error": e.0, "events": events}),
                        }
                    }
                }
            }
        };
        if writeln!(out, "{reply}").is_err() {
            break;
        }
    }
    ExitCode::SUCCESS
}
