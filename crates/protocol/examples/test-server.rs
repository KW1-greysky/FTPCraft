//! Local SFTP server for trying FTPCraft by hand (development only).
//!
//! ```text
//! cargo run -p ftpcraft-protocol --features test-server --example test-server -- [FOLDER] [PORT]
//! ```
//! SFTP on PORT, plain FTP on PORT+1.
//! Login: user `test`, password `secret` (SFTP also key `crates/protocol/src/testing/client_ed25519`).

use ftpcraft_protocol::testing;

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args
        .next()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let port: u16 = args.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let Some(srv) = testing::start_on(&dir, port) else {
        eprintln!("could not start the server");
        std::process::exit(1);
    };
    println!("SFTP test server for {}", dir.display());
    println!(
        "  host 127.0.0.1  port {}  user {}  password {}",
        srv.port,
        testing::USER,
        testing::PASSWORD
    );
    println!("  host key {} {}", srv.key_type, srv.fingerprint);
    // Plain FTP on the next port (no TLS; for trying FTP only).
    let ftp_port = srv.port.checked_add(1).unwrap_or(0);
    match testing::ftp::start_on(&dir, ftp_port, true) {
        Some(f) => println!(
            "FTP test server (plain FTP): host 127.0.0.1  port {}  same login",
            f.port
        ),
        None => println!("FTP test server could not start on port {ftp_port}"),
    }
    println!("Stop with Ctrl+C.");
    loop {
        std::thread::park();
    }
}
