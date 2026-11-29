//! Control channel: lets scripts and agents drive the *running* app over loopback TCP.
//!
//! `ftpcraft --control 7979` listens on 127.0.0.1:7979. Every connection must first prove it
//! knows the token: `{"id":0,"method":"auth","params":{"token":"…"}}`. The token is 256
//! random bits, written to `<config>/control-<port>.token` (readable by the user only) or
//! taken from `FTPCRAFT_CONTROL_TOKEN`. Then one JSON request per line, one reply per line:
//! `{"id":1,"method":"engine.execute","params":{"command":"pane.refresh","params":{}}}`.
//! Requests are handed to the UI thread, which runs them between frames.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use serde_json::{Value as Json, json};

/// Longest request line.
const MAX_LINE: u64 = 1 << 20;
/// Most connections at the same time.
const MAX_CONNECTIONS: usize = 16;
/// Time to send the token.
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);

/// One request for the UI thread; answer through `reply`.
pub struct Request {
    pub method: String,
    pub params: Json,
    pub reply: Sender<Json>,
}

pub struct Control {
    pub port: u16,
    pub token_file: Option<PathBuf>,
    pub requests: Receiver<Request>,
}

impl Drop for Control {
    /// The token is only valid while the app runs.
    fn drop(&mut self) {
        if let Some(f) = &self.token_file {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// 256 random bits as hex.
pub fn new_token() -> Option<String> {
    let mut buf = [0u8; 32];
    getrandom::fill(&mut buf).ok()?;
    Some(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// Compare without leaking where the first difference is.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn write_token_file(port: u16, token: &str) -> std::io::Result<PathBuf> {
    let dir = ftpcraft_protocol::config_dir().ok_or_else(|| std::io::Error::other("no config folder"))?;
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("control-{port}.token"));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&path)?;
    f.write_all(token.as_bytes())?;
    Ok(path)
}

/// Path of the token file for `port` (for clients).
pub fn token_path(port: u16) -> Option<PathBuf> {
    ftpcraft_protocol::config_dir().map(|d| d.join(format!("control-{port}.token")))
}

/// Start listening. `wake` is called whenever a request arrives (e.g. to repaint).
pub fn start(port: u16, token: Option<String>, wake: impl Fn() + Send + Sync + 'static) -> Result<Control, String> {
    let (token, token_file) = match token {
        Some(t) if t.len() >= 16 => (t, None),
        Some(_) => return Err("the control token must have at least 16 characters".into()),
        None => {
            let t = new_token().ok_or("could not create a random token")?;
            let file = write_token_file(port, &t).map_err(|e| format!("token file: {e}"))?;
            (t, Some(file))
        }
    };
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("127.0.0.1:{port}: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let (tx, rx) = channel::<Request>();
    let token = Arc::new(token);
    let wake = Arc::new(wake);
    let open = Arc::new(AtomicUsize::new(0));
    std::thread::Builder::new()
        .name("ftpcraft-control".into())
        .spawn(move || {
            for conn in listener.incoming().flatten() {
                if open.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    continue; // dropped = closed
                }
                open.fetch_add(1, Ordering::SeqCst);
                let (tx, token, wake, open) = (tx.clone(), token.clone(), wake.clone(), open.clone());
                let _ = std::thread::Builder::new()
                    .name("ftpcraft-control-conn".into())
                    .spawn(move || {
                        let _ = serve(conn, &token, &tx, &*wake);
                        open.fetch_sub(1, Ordering::SeqCst);
                    });
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Control {
        port,
        token_file,
        requests: rx,
    })
}

fn serve(conn: TcpStream, token: &str, tx: &Sender<Request>, wake: &(dyn Fn() + Send + Sync)) -> std::io::Result<()> {
    let mut out = conn.try_clone()?;
    conn.set_read_timeout(Some(AUTH_TIMEOUT))?;
    let mut reader = BufReader::new(conn.try_clone()?);
    let mut line = String::new();
    // First line: the token, nothing else. Lines are length-limited.
    (&mut reader).take(MAX_LINE).read_line(&mut line)?;
    let first: Json = serde_json::from_str(&line).unwrap_or(Json::Null);
    let ok = first["method"] == "auth" && first["params"]["token"].as_str().is_some_and(|t| same(t, token));
    if !ok {
        writeln!(
            out,
            "{}",
            json!({"id": first["id"], "ok": false, "error": "authentication required"})
        )?;
        return Ok(());
    }
    writeln!(
        out,
        "{}",
        json!({"id": first["id"], "ok": true, "result": {"authenticated": true}})
    )?;
    conn.set_read_timeout(None)?;
    loop {
        line.clear();
        if (&mut reader).take(MAX_LINE).read_line(&mut line)? == 0 {
            return Ok(());
        }
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Json>(&line) else {
            return Ok(());
        };
        let id = req["id"].clone();
        let (reply_tx, reply_rx) = channel();
        let request = Request {
            method: req["method"].as_str().unwrap_or_default().to_string(),
            params: req.get("params").cloned().unwrap_or_else(|| json!({})),
            reply: reply_tx,
        };
        if tx.send(request).is_err() {
            return Ok(());
        }
        wake();
        let answer = match reply_rx.recv_timeout(Duration::from_secs(600)) {
            Ok(v) if v.get("error").is_some() => json!({"id": id, "ok": false, "error": v["error"]}),
            Ok(v) => json!({"id": id, "ok": true, "result": v}),
            Err(_) => json!({"id": id, "ok": false, "error": "the app did not answer"}),
        };
        writeln!(out, "{answer}")?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(port: u16, lines: &[Json]) -> Vec<Json> {
        let Ok(conn) = TcpStream::connect(("127.0.0.1", port)) else {
            return vec![];
        };
        let mut out = match conn.try_clone() {
            Ok(c) => c,
            Err(_) => return vec![],
        };
        let mut reader = BufReader::new(conn);
        let mut replies = Vec::new();
        for l in lines {
            if writeln!(out, "{l}").is_err() {
                break;
            }
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            replies.push(serde_json::from_str(&line).unwrap_or(Json::Null));
        }
        replies
    }

    #[test]
    fn wrong_or_missing_token_is_refused() {
        let token = "0123456789abcdef0123".to_string();
        let Ok(ctl) = start(0, Some(token), || {}) else { return };
        let r = roundtrip(
            ctl.port,
            &[json!({"id": 0, "method": "auth", "params": {"token": "nope-nope-nope-nope"}})],
        );
        assert_eq!(r.first().map(|v| v["ok"].clone()), Some(json!(false)));
        let r = roundtrip(ctl.port, &[json!({"id": 1, "method": "engine.execute", "params": {}})]);
        assert_eq!(
            r.first().map(|v| v["ok"].clone()),
            Some(json!(false)),
            "requests before auth are refused"
        );
        assert!(ctl.requests.try_recv().is_err(), "nothing reached the app");
    }

    #[test]
    fn authenticated_requests_reach_the_app_and_get_answers() {
        let token = "fedcba9876543210fedcba".to_string();
        let Ok(ctl) = start(0, Some(token.clone()), || {}) else {
            return;
        };
        let port = ctl.port;
        // Stand-in for the UI thread.
        std::thread::spawn(move || {
            while let Ok(r) = ctl.requests.recv() {
                let _ = r.reply.send(json!({"echo": r.method}));
            }
        });
        let r = roundtrip(
            port,
            &[
                json!({"id": 0, "method": "auth", "params": {"token": token}}),
                json!({"id": 1, "method": "ui.state", "params": {}}),
            ],
        );
        assert_eq!(r.get(1).map(|v| v["result"]["echo"].clone()), Some(json!("ui.state")));
    }

    #[test]
    fn short_tokens_are_rejected() {
        assert!(start(0, Some("short".into()), || {}).is_err());
    }
}
