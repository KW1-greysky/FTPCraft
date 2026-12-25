//! Look for a new release. A release counts only if its `update.json` carries a minisign
//! signature made with one of [`PUBLIC_KEYS`]; everything from the network is hostile until then.
//!
//! `update.json`: `{"format":1,"app":"ftpcraft","version":"1.2.3","date":"2026-01-31","notes":"…",
//! "files":{"macos-universal":{"name":"…","size":123,"sha256":"…"}}}`

pub mod install;

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;

/// Where the user downloads a release by hand.
pub const DOWNLOAD_PAGE: &str = "https://github.com/KW1-greysky/FTPCraft/releases/latest";

/// Where releases come from and whom to believe.
#[cfg(not(feature = "update-test"))]
mod source {
    pub const MANIFEST_URL: &str = "https://github.com/KW1-greysky/FTPCraft/releases/latest/download/update.json";
    pub const KEYS: &[&str] = &super::PUBLIC_KEYS;
    pub const HTTPS_ONLY: bool = true;
    pub const USER_AGENT: &str = "FTPCraft";

    pub fn asset_url(version: super::Version, name: &str) -> String {
        format!("https://github.com/KW1-greysky/FTPCraft/releases/download/v{version}/{name}")
    }
}

/// Test builds: a server on this computer and a throwaway key, both fixed when building. The
/// release workflow refuses binaries that contain the user agent below.
#[cfg(feature = "update-test")]
mod source {
    pub const MANIFEST_URL: &str = concat!(env!("FTPCRAFT_TEST_URL"), "/update.json");
    pub const KEYS: &[&str] = &[env!("FTPCRAFT_TEST_KEY")];
    pub const HTTPS_ONLY: bool = false;
    pub const USER_AGENT: &str = "FTPCraft-test-source";

    pub fn asset_url(_: super::Version, name: &str) -> String {
        format!("{}/{name}", env!("FTPCRAFT_TEST_URL"))
    }
}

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
    /// The archive the macOS app can install itself from.
    pub mac: Option<Asset>,
}

/// A file of a release, as the signed manifest describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub sha256: [u8; 32],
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
    #[serde(default)]
    files: std::collections::HashMap<String, File>,
}

#[derive(Deserialize)]
struct File {
    name: String,
    size: u64,
    sha256: String,
}

/// The name becomes part of a URL, so nothing but plain file name characters.
fn asset(f: &File) -> Option<Asset> {
    let plain = !f.name.is_empty()
        && f.name.len() <= 100
        && !f.name.starts_with('.')
        && f.name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if !plain || f.sha256.len() != 64 || !f.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut sha256 = [0u8; 32];
    for (i, byte) in sha256.iter_mut().enumerate() {
        *byte = u8::from_str_radix(f.sha256.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(Asset {
        name: f.name.clone(),
        size: f.size,
        sha256,
    })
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
    let mac = match m.files.get("macos-universal") {
        Some(f) => Some(asset(f).ok_or(Error::Manifest)?),
        None => None,
    };
    let plain = |s: &str| s.chars().filter(|c| *c == '\n' || !c.is_control()).collect();
    Ok(Release {
        version,
        date: plain(&m.date),
        notes: plain(&m.notes),
        mac,
    })
}

/// HTTPS only, also after redirects.
fn agent(timeout: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .https_only(source::HTTPS_ONLY)
        .max_redirects(5)
        .timeout_global(Some(timeout))
        // Nothing that identifies the user or the installed version.
        .user_agent(source::USER_AGENT)
        .tls_config(tls)
        .build()
        .new_agent()
}

/// Read a small file, with limits on time and size.
fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, Error> {
    let failed = |e: ureq::Error| match e {
        ureq::Error::StatusCode(404) => Error::NotPublished,
        other => Error::Network(other.to_string()),
    };
    let mut response = agent(Duration::from_secs(30)).get(url).call().map_err(failed)?;
    response.body_mut().with_config().limit(limit).read_to_vec().map_err(failed)
}

/// Ask GitHub for the latest published release. Blocks; call from a worker thread.
pub fn latest() -> Result<Release, Error> {
    let url = source::MANIFEST_URL;
    let manifest = fetch(url, MAX_MANIFEST)?;
    let signature = fetch(&format!("{url}.minisig"), MAX_SIGNATURE)?;
    let signature = String::from_utf8(signature).map_err(|_| Error::Signature)?;
    verify(&manifest, &signature, source::KEYS)
}

/// The body of a release file as it arrives. The caller checks size and hash.
pub fn download(version: Version, asset: &Asset) -> Result<Box<dyn Read>, Error> {
    // Generous: a slow line must not fail, and the user can cancel.
    let response = agent(Duration::from_secs(30 * 60))
        .get(source::asset_url(version, &asset.name))
        .call()
        .map_err(|e| Error::Network(e.to_string()))?;
    Ok(Box::new(response.into_body().into_reader()))
}

#[cfg(test)]
mod tests;
