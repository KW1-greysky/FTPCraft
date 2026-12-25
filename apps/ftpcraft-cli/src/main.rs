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
//! ftpcraft-cli mcp …                       MCP server for AI agents (see --help)

use std::io::{BufRead, Write};
use std::process::ExitCode;

use ftpcraft_engine::{COMMANDS, Session, demo};
use ftpcraft_i18n::{Lang, tr};
use serde_json::{Value as Json, json};

const USAGE: &str =
    "usage: ftpcraft-cli [--demo] [--lang de|en] <commands | exec COMMAND [PARAMS] | ls [PATH] | run | mcp OPTIONS | control PORT METHOD [PARAMS]>

mcp options (MCP server on stdin/stdout for AI agents):
  --automation-read-root DIR    local folder the agent may read (required, repeatable)
  --automation-write-root DIR   local folder the agent may write to (required, repeatable)
  --allow-site ID|NAME          saved server the agent may use (repeatable)
  --remote-root PATH            keep the agent below this server folder (default /)
  --read-only                   no uploads or changes on the server
  --allow-destructive           allow deleting and overwriting
  --password-env VAR            take the server password from this environment variable
  --vault-password-env VAR      unlock the FTPCraft password vault with the master password in VAR";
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
            report(job_result(&session, id, r))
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
        Some("mcp") => mcp(session, &rest[1..]),
        Some("control") => control(&rest[1..]),
        _ => usage(),
    }
}

/// `ftpcraft-cli mcp …`: refuses to start without both automation roots.
fn mcp(session: Session, args: &[String]) -> ExitCode {
    let mut read = Vec::new();
    let mut write = Vec::new();
    let mut policy = ftpcraft_mcp::Policy::default();
    let mut vault_env: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().unwrap_or_default();
        match a.as_str() {
            "--automation-read-root" => read.push(std::path::PathBuf::from(value())),
            "--automation-write-root" => write.push(std::path::PathBuf::from(value())),
            "--allow-site" => policy.allowed_sites.push(value()),
            "--remote-root" => match ftpcraft_core::VPath::parse(&value()) {
                Ok(p) => policy.remote_root = p,
                Err(e) => {
                    eprintln!("--remote-root: {e}");
                    return ExitCode::from(2);
                }
            },
            "--read-only" => policy.read_only = true,
            "--allow-destructive" => policy.allow_destructive = true,
            "--password-env" => policy.password_env = Some(value()),
            "--vault-password-env" => vault_env = Some(value()),
            other => {
                eprintln!("unknown mcp option: {other}\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let policy = match policy.with_roots(&read, &write) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ftpcraft-cli mcp: {e}");
            return ExitCode::from(2);
        }
    };
    let mut session = session;
    if let Some(var) = vault_env {
        let Ok(pw) = std::env::var(&var) else {
            eprintln!("ftpcraft-cli mcp: {var} is not set");
            return ExitCode::from(2);
        };
        if let Err(e) = session.execute("vault.unlock", &json!({"password": pw})) {
            eprintln!("ftpcraft-cli mcp: {e}");
            return ExitCode::from(2);
        }
    }
    let mut server = ftpcraft_mcp::Server::new(session, policy);
    match server.serve(std::io::stdin().lock(), std::io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Talk to a running `ftpcraft --control PORT`. The token comes from
/// `FTPCRAFT_CONTROL_TOKEN` or the app's token file.
fn control(args: &[String]) -> ExitCode {
    use std::io::{BufRead, BufReader};
    let (Some(port), Some(method)) = (args.first().and_then(|p| p.parse::<u16>().ok()), args.get(1)) else {
        return usage();
    };
    let params: Json = match args.get(2).map(|p| serde_json::from_str(p)) {
        None => json!({}),
        Some(Ok(v)) => v,
        Some(Err(e)) => {
            eprintln!("{}: {e}", tr("Invalid JSON"));
            return ExitCode::from(2);
        }
    };
    let token = std::env::var("FTPCRAFT_CONTROL_TOKEN").ok().or_else(|| {
        ftpcraft_protocol::config_dir()
            .and_then(|d| std::fs::read_to_string(d.join(format!("control-{port}.token"))).ok())
            .map(|t| t.trim().to_string())
    });
    let Some(token) = token else {
        eprintln!("no control token: is `ftpcraft --control {port}` running?");
        return ExitCode::FAILURE;
    };
    let run = || -> std::io::Result<Json> {
        let conn = std::net::TcpStream::connect(("127.0.0.1", port))?;
        let mut out = conn.try_clone()?;
        let mut reader = BufReader::new(conn);
        let mut line = String::new();
        writeln!(
            out,
            "{}",
            json!({"id": 0, "method": "auth", "params": {"token": token}})
        )?;
        reader.read_line(&mut line)?;
        let auth: Json = serde_json::from_str(&line).unwrap_or(Json::Null);
        if auth["ok"] != json!(true) {
            return Ok(auth);
        }
        writeln!(out, "{}", json!({"id": 1, "method": method, "params": params}))?;
        line.clear();
        reader.read_line(&mut line)?;
        Ok(serde_json::from_str(&line).unwrap_or(Json::Null))
    };
    match run() {
        Ok(v) => {
            print_json(&v);
            if v["ok"] == json!(true) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("127.0.0.1:{port}: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn print_json(v: &Json) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

/// A deletion is a job in the queue: only its end says whether it worked.
fn job_result(session: &Session, command: &str, r: ftpcraft_engine::Result<Json>) -> ftpcraft_engine::Result<Json> {
    let r = r?;
    if command == "update.check" {
        return match &session.update.status {
            ftpcraft_engine::UpdateStatus::Failed { message } => Err(ftpcraft_engine::EngineError(message.clone())),
            status => Ok(json!({"current": ftpcraft_engine::Session::VERSION, "status": status})),
        };
    }
    if command != "file.delete" {
        return Ok(r);
    }
    let Some(t) = session.transfers.iter().find(|t| Some(t.id) == r["id"].as_u64()) else {
        return Ok(r);
    };
    match &t.state {
        ftpcraft_engine::TState::Failed(e) => Err(ftpcraft_engine::EngineError(e.clone())),
        _ => Ok(t.to_json()),
    }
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
                        let r = job_result(session, id, r);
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
