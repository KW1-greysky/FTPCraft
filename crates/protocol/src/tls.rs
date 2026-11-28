//! Certificate check for FTPS.
//!
//! A certificate signed by a public authority (webpki roots) is accepted as usual. Many
//! hosting servers use self-signed certificates instead; for those we behave like SSH:
//! the user sees the fingerprint once and can trust exactly that certificate, which is
//! then pinned. A different unsigned certificate later is refused.

use std::sync::{Arc, Mutex};

use rustls::DigitallySignedStruct;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};

/// What the server showed: (kind, fingerprint).
pub type Seen = Arc<Mutex<Option<(String, String)>>>;

/// Kind reported for certificates that a public authority vouches for.
pub const KIND_PUBLIC: &str = "x509 (public CA)";
/// Kind reported for self-signed or otherwise untrusted certificates.
pub const KIND_PINNED: &str = "x509 (self-signed)";

/// `SHA256:AB:CD:…`, the format browsers show.
pub fn fingerprint(cert: &[u8]) -> String {
    let digest = Sha256::digest(cert);
    let hex: Vec<String> = digest.iter().map(|b| format!("{b:02X}")).collect();
    format!("SHA256:{}", hex.join(":"))
}

#[derive(Debug)]
pub struct Verifier {
    inner: Arc<WebPkiServerVerifier>,
    known: Option<String>,
    accept: Option<String>,
    seen: Seen,
}

impl Verifier {
    pub fn new(known: Option<String>, accept: Option<String>, seen: Seen) -> Result<Self, String> {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            inner,
            known,
            accept,
            seen,
        })
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fp = fingerprint(end_entity.as_ref());
        let public = self
            .inner
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now);
        let kind = if public.is_ok() { KIND_PUBLIC } else { KIND_PINNED };
        if let Ok(mut s) = self.seen.lock() {
            *s = Some((kind.to_string(), fp.clone()));
        }
        match public {
            Ok(v) => Ok(v),
            Err(e) => {
                let pinned = self.known.as_deref() == Some(fp.as_str());
                let confirmed = self.known.is_none() && self.accept.as_deref() == Some(fp.as_str());
                if pinned || confirmed {
                    Ok(ServerCertVerified::assertion())
                } else {
                    Err(e)
                }
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// TLS client config with our verifier.
pub fn client_config(verifier: Verifier) -> Result<Arc<rustls::ClientConfig>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_looks_like_a_browser_fingerprint() {
        let fp = fingerprint(b"certificate bytes");
        assert!(fp.starts_with("SHA256:"));
        assert_eq!(fp.split(':').count(), 33, "32 hex bytes after the prefix");
    }
}
