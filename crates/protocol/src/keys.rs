//! Loading SSH private keys: OpenSSH, PEM (PKCS#1/5/8) and PuTTY (`.ppk` v2 and v3).
//!
//! Decoding itself is russh's. This module adds what a key file from somewhere else needs:
//! a size limit, limits for the Argon2 parameters of `.ppk` v3 files (they decide how much
//! memory and time decoding takes, and come straight from the file), and a clear answer to
//! "does this key need a passphrase, and was the given one wrong?".

use std::io::Read;
use std::path::Path;

use russh::keys::PrivateKey;

use crate::ConnectError;

/// Largest key file read. A 16384-bit RSA key in any format stays well below this.
pub const MAX_KEY_FILE: u64 = 64 * 1024;
/// Argon2 limits for `.ppk` v3. PuTTYgen's defaults are 8 MiB, a pass count tuned to about
/// 100 ms, and 1 lane; the limits leave a lot of room above that.
const MAX_ARGON2_KIB: u64 = 256 * 1024;
const MAX_ARGON2_PASSES: u64 = 10_000;
const MAX_ARGON2_LANES: u64 = 16;

const PPK_PREFIX: &str = "PuTTY-User-Key-File-";

/// Read and decode the private key in `path`.
///
/// Errors: [`ConnectError::KeyPassphrase`] when the key is encrypted and the passphrase is
/// missing or wrong (ask the user), [`ConnectError::KeyFile`] for everything else (file
/// missing, too big, not a key, unsupported, unsafe parameters).
pub fn load(path: &Path, passphrase: Option<&str>) -> Result<PrivateKey, ConnectError> {
    let text = read_text(path)?;
    decode(&text, passphrase)
}

/// Decode a key from its file contents; see [`load`].
pub fn decode(text: &str, passphrase: Option<&str>) -> Result<PrivateKey, ConnectError> {
    let ppk = text.trim_start().starts_with(PPK_PREFIX);
    if ppk {
        check_ppk(text)?;
    }
    let encrypted = is_encrypted(text, ppk);
    let passphrase = passphrase.filter(|p| !p.is_empty());
    if encrypted && passphrase.is_none() {
        return Err(ConnectError::KeyPassphrase { wrong: false });
    }
    russh::keys::decode_secret_key(text, passphrase).map_err(|e| {
        if encrypted {
            ConnectError::KeyPassphrase { wrong: true }
        } else {
            ConnectError::KeyFile(e.to_string())
        }
    })
}

fn read_text(path: &Path) -> Result<String, ConnectError> {
    let file = std::fs::File::open(path).map_err(|e| ConnectError::KeyFile(format!("{}: {e}", path.display())))?;
    let mut bytes = Vec::new();
    file.take(MAX_KEY_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ConnectError::KeyFile(format!("{}: {e}", path.display())))?;
    if bytes.len() as u64 > MAX_KEY_FILE {
        return Err(ConnectError::KeyFile(format!(
            "{}: larger than {} KB, not a key file",
            path.display(),
            MAX_KEY_FILE / 1024
        )));
    }
    String::from_utf8(bytes).map_err(|_| ConnectError::KeyFile(format!("{}: not a text key file", path.display())))
}

/// `true` if the key can only be read with a passphrase.
fn is_encrypted(text: &str, ppk: bool) -> bool {
    if ppk {
        return header(text, "Encryption").is_some_and(|v| v != "none");
    }
    if text.contains("BEGIN ENCRYPTED PRIVATE KEY") || text.contains("Proc-Type: 4,ENCRYPTED") {
        return true;
    }
    matches!(
        russh::keys::decode_secret_key(text, None),
        Err(russh::keys::Error::KeyIsEncrypted)
    )
}

/// Refuse `.ppk` files whose Argon2 parameters would take unreasonable memory or time.
fn check_ppk(text: &str) -> Result<(), ConnectError> {
    if let Some(cipher) = header(text, "Encryption")
        && cipher != "none"
        && cipher != "aes256-cbc"
    {
        return Err(ConnectError::KeyFile(format!("PuTTY key: encryption {cipher} is not supported")));
    }
    let limits = [
        ("Argon2-Memory", MAX_ARGON2_KIB),
        ("Argon2-Passes", MAX_ARGON2_PASSES),
        ("Argon2-Parallelism", MAX_ARGON2_LANES),
    ];
    for (name, max) in limits {
        let Some(value) = header(text, name) else { continue };
        match value.parse::<u64>() {
            Ok(n) if n <= max => {}
            _ => {
                return Err(ConnectError::KeyFile(format!(
                    "PuTTY key: {name} {value} is above the limit of {max}"
                )));
            }
        }
    }
    Ok(())
}

/// Value of a `Name: value` header line in a `.ppk` file (headers come before the key lines,
/// which cannot contain ": ").
fn header<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|l| l.split_once(": "))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testing").join(name);
        std::fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn plain_keys_load_without_passphrase() {
        for name in ["client_ed25519", "client_ed25519.ppk", "client_ed25519_v2.ppk"] {
            assert!(decode(&fixture(name), None).is_ok(), "{name}");
            // A passphrase for a key that has none is ignored.
            assert!(decode(&fixture(name), Some("geheim")).is_ok(), "{name}");
        }
    }

    #[test]
    fn encrypted_keys_ask_for_the_passphrase() {
        for name in ["client_pp_ed25519", "client_pp_ed25519.ppk", "client_pp_ed25519_v2.ppk"] {
            let text = fixture(name);
            assert!(decode(&text, Some("geheim")).is_ok(), "{name}");
            assert_eq!(decode(&text, None).err(), Some(ConnectError::KeyPassphrase { wrong: false }), "{name}");
            assert_eq!(decode(&text, Some("")).err(), Some(ConnectError::KeyPassphrase { wrong: false }), "{name}");
            assert_eq!(decode(&text, Some("nope")).err(), Some(ConnectError::KeyPassphrase { wrong: true }), "{name}");
        }
    }

    #[test]
    fn the_same_key_in_both_formats_is_the_same_key() {
        let openssh = decode(&fixture("client_pp_ed25519"), Some("geheim")).map(|k| k.public_key().clone());
        for name in ["client_pp_ed25519.ppk", "client_pp_ed25519_v2.ppk"] {
            let ppk = decode(&fixture(name), Some("geheim")).map(|k| k.public_key().clone());
            assert!(ppk.is_ok() && ppk.ok() == openssh.clone().ok(), "{name}");
        }
    }

    #[test]
    fn hostile_ppk_parameters_are_refused_before_decoding() {
        let good = fixture("client_pp_ed25519.ppk");
        for (line, bad) in [
            ("Argon2-Memory: 8192", "Argon2-Memory: 4294967295"),
            ("Argon2-Memory: 8192", "Argon2-Memory: -1"),
            ("Argon2-Parallelism: 1", "Argon2-Parallelism: 255"),
        ] {
            assert!(good.contains(line));
            let text = good.replace(line, bad);
            assert!(matches!(decode(&text, Some("geheim")), Err(ConnectError::KeyFile(_))), "{bad}");
        }
        let passes = good
            .lines()
            .map(|l| if l.starts_with("Argon2-Passes:") { "Argon2-Passes: 99999999" } else { l })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(matches!(decode(&passes, Some("geheim")), Err(ConnectError::KeyFile(_))));
    }

    #[test]
    fn broken_files_are_errors_not_panics() {
        let ppk = fixture("client_ed25519.ppk");
        let cases = [
            String::new(),
            "not a key".into(),
            "PuTTY-User-Key-File-4: ssh-ed25519\nEncryption: none\n".into(),
            "PuTTY-User-Key-File-3: ssh-ed25519\n".into(),
            ppk.replace("Private-Lines: 1", "Private-Lines: 99"),
            ppk.lines().take(4).collect::<Vec<_>>().join("\n"),
            fixture("client_pp_ed25519.ppk").replace("Encryption: aes256-cbc", "Encryption: aes128-ctr"),
        ];
        for text in cases {
            assert!(matches!(decode(&text, None), Err(ConnectError::KeyFile(_))), "{text:?}");
        }
    }

    #[test]
    fn big_or_binary_files_are_not_read() {
        let Ok(dir) = tempfile::tempdir() else { return };
        let big = dir.path().join("big.ppk");
        let _ = std::fs::write(&big, vec![b'a'; MAX_KEY_FILE as usize + 1]);
        assert!(matches!(load(&big, None), Err(ConnectError::KeyFile(m)) if m.contains("larger")));
        let bin = dir.path().join("key.bin");
        let _ = std::fs::write(&bin, [0xff, 0xfe, 0x00]);
        assert!(matches!(load(&bin, None), Err(ConnectError::KeyFile(m)) if m.contains("text")));
        assert!(matches!(load(&dir.path().join("missing"), None), Err(ConnectError::KeyFile(_))));
    }
}
