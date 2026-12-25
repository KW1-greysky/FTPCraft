//! Look for a new release. A release counts only if its `update.json` carries a minisign
//! signature made with one of [`PUBLIC_KEYS`]; everything from the network is hostile until then.
//!
//! `update.json`: `{"format":1,"app":"ftpcraft","version":"1.2.3","date":"2026-01-31","notes":"…"}`

use std::sync::Arc;
use std::time::Duration;

use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;

/// Where the user downloads a release by hand.
pub const DOWNLOAD_PAGE: &str = "https://github.com/KW1-greysky/FTPCraft/releases/latest";
const MANIFEST_URL: &str = "https://github.com/KW1-greysky/FTPCraft/releases/latest/download/update.json";

/// The owner's release key and the replacement key, kept offline in case the first is lost.
pub const PUBLIC_KEYS: [&str; 2] = [
    "RWQLMxn2wkxZIx3Tj33ZXvxfY1O7rFjLUyeSdJCcR2TAemiHcRYVIf9M",
    "RWTZmMewoPGPLdkq8RINkr0nfpniA/Ru7iHA4NhOqe1c55KksQutVj3w",
];

const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_SIGNATURE: u64 = 16 * 1024;
const MAX_NOTES: usize = 32 * 1024;
const FORMAT: u64 = 1;

/// `major.minor.patch`, numbers only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub [u32; 3]);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let mut number = || {
            let p = parts.next()?;
            let digits = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| p.parse().ok()).flatten()
        };
        let v = [number()?, number()?, number()?];
        parts.next().is_none().then_some(Self(v))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [a, b, c] = self.0;
        write!(f, "{a}.{b}.{c}")
    }
}

/// A release whose signature was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub date: String,
    /// Plain text, never interpreted.
    pub notes: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Network(String),
    /// The latest release has no update information.
    NotPublished,
    Signature,
    Manifest,
    /// Written for a newer FTPCraft than this one.
    NewerFormat,
}

#[derive(Deserialize)]
struct Head {
    format: u64,
}

#[derive(Deserialize)]
struct Manifest {
    app: String,
    version: String,
    date: String,
    notes: String,
}

/// Check `signature` over the raw bytes of `manifest`, and only then read them.
pub fn verify(manifest: &[u8], signature: &str, keys: &[&str]) -> Result<Release, Error> {
    let signature = Signature::decode(signature).map_err(|_| Error::Signature)?;
    let signed = keys.iter().any(|key| {
        // `false`: no legacy (not pre-hashed) signatures.
        PublicKey::from_base64(key).is_ok_and(|k| k.verify(manifest, &signature, false).is_ok())
    });
    if !signed {
        return Err(Error::Signature);
    }
    let head: Head = serde_json::from_slice(manifest).map_err(|_| Error::Manifest)?;
    if head.format != FORMAT {
        return Err(Error::NewerFormat);
    }
    let m: Manifest = serde_json::from_slice(manifest).map_err(|_| Error::Manifest)?;
    let version = Version::parse(&m.version).ok_or(Error::Manifest)?;
    if m.app != "ftpcraft" || m.date.len() > 40 || m.notes.len() > MAX_NOTES {
        return Err(Error::Manifest);
    }
    let plain = |s: &str| s.chars().filter(|c| *c == '\n' || !c.is_control()).collect();
    Ok(Release {
        version,
        date: plain(&m.date),
        notes: plain(&m.notes),
    })
}

/// HTTPS only (also after redirects), with limits on time and size.
fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, Error> {
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_global(Some(Duration::from_secs(30)))
        // Nothing that identifies the user or the installed version.
        .user_agent("FTPCraft")
        .tls_config(tls)
        .build()
        .new_agent();
    let failed = |e: ureq::Error| match e {
        ureq::Error::StatusCode(404) => Error::NotPublished,
        other => Error::Network(other.to_string()),
    };
    let mut response = agent.get(url).call().map_err(failed)?;
    response.body_mut().with_config().limit(limit).read_to_vec().map_err(failed)
}

/// Ask GitHub for the latest published release. Blocks; call from a worker thread.
pub fn latest() -> Result<Release, Error> {
    let manifest = fetch(MANIFEST_URL, MAX_MANIFEST)?;
    let signature = fetch(&format!("{MANIFEST_URL}.minisig"), MAX_SIGNATURE)?;
    let signature = String::from_utf8(signature).map_err(|_| Error::Signature)?;
    verify(&manifest, &signature, &PUBLIC_KEYS)
}

#[cfg(test)]
mod tests;
