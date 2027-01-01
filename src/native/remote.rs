//! Devices that are reached over https with an API instead of a shell: VMware ESXi and Synology NAS.
//!
//! One signed-in session per device carries every request. The certificate takes the place of the SSH host key: one that
//! no public authority signed has to be confirmed once, and from then on only that one is accepted.
use super::{
    Fail, Manager, Native,
    conn::{Host, State},
    esxi, synology,
    target::Target,
};
use crate::{net::ssrf, settings::now_ms};
use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use serde_json::json;
use std::{
    sync::{Arc, Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

/// SHA-256 of a certificate the way browsers and VMware show it.
pub fn fingerprint(der: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}
/// Accepts the usual ways to write a SHA-256 fingerprint.
pub fn parse_fingerprint(s: &str) -> Result<String, Fail> {
    let s = s.trim();
    let s = s.get(..7).filter(|p| p.eq_ignore_ascii_case("sha256:")).map_or(s, |_| &s[7..]);
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | ' ')).collect::<String>().to_uppercase();
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Fail::invalid("this is not the SHA-256 fingerprint of a certificate"));
    }
    Ok((0..32).map(|i| &hex[i * 2..i * 2 + 2]).collect::<Vec<_>>().join(":"))
}

/// Trusts one exact certificate, or without one what the computer trusts.
#[derive(Debug)]
struct Pin {
    expected: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
    public: Arc<dyn ServerCertVerifier>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}
impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let f = fingerprint(cert);
        let same = self.expected.as_ref().map(|e| *e == f);
        *self.seen.lock().unwrap() = Some(f);
        match same {
            Some(true) => Ok(ServerCertVerified::assertion()),
            Some(false) => Err(rustls::Error::InvalidCertificate(rustls::CertificateError::ApplicationVerificationFailure)),
            None => self.public.verify_server_cert(cert, chain, name, ocsp, now),
        }
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// An https client for one device.
pub struct Http {
    pub client: reqwest::Client,
    /// `https://host:port`, without a path.
    pub base: String,
    pub name: String,
    host: String,
    port: u16,
    expected: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
}
impl Http {
    pub fn new(t: &Target, connect: Duration) -> Result<Self, Fail> {
        let expected = t.host_key.as_deref().map(parse_fingerprint).transpose()?;
        let seen: Arc<Mutex<Option<String>>> = Default::default();
        let provider = Arc::new(crate::net::tls::crypto());
        let public = rustls_platform_verifier::Verifier::new(provider.clone()).map_err(Fail::internal)?;
        let pin = Pin { expected: expected.clone(), seen: seen.clone(), public: Arc::new(public), provider: provider.clone() };
        let mut tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(Fail::internal)?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(pin))
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        let client = ssrf::device_client(tls, connect).map_err(Fail::internal)?;
        let host = if t.host.contains(':') { format!("[{}]", t.host) } else { t.host.clone() };
        Ok(Self { client, base: format!("https://{host}:{}", t.port), name: t.name.clone(), host: t.host.clone(), port: t.port, expected, seen })
    }
    /// What went wrong, without the address line, which can hold a session id.
    pub fn fail(&self, e: reqwest::Error) -> Fail {
        let e = e.without_url();
        let mut text = e.to_string();
        let mut io = None;
        let mut cause: Option<&dyn std::error::Error> = std::error::Error::source(&e);
        while let Some(c) = cause {
            text = c.to_string();
            io = io.or(c.downcast_ref::<std::io::Error>().map(std::io::Error::kind));
            cause = c.source();
        }
        let (host, port) = (&self.host, self.port);
        let low = text.to_lowercase();
        if low.contains("certificate") || low.contains("unknownissuer") {
            if let Some(f) = self.seen.lock().unwrap().clone().filter(|f| self.expected.as_ref() != Some(f)) {
                let data = json!({"key": f, "fingerprint": f});
                return match self.expected {
                    Some(_) => Fail::new(
                        "host_key_changed",
                        format!("The certificate of {host} is not the one you confirmed. That happens after it was renewed, but also when something else answers in its place. Nothing was sent. Compare the new fingerprint before you accept it: {f}"),
                    ),
                    None => Fail::new(
                        "host_key_unknown",
                        format!("The certificate of {host} is not signed by a known authority, which is usual for devices in a home or company network. Compare its SHA-256 fingerprint and confirm it once: {f}"),
                    ),
                }
                .with(data);
            }
            return Fail::new("network", format!("The certificate of {host} could not be checked: {text}"));
        }
        if e.is_timeout() {
            return Fail::new("timeout", format!("{host} did not answer on port {port} in time."));
        }
        use std::io::ErrorKind as K;
        match io {
            Some(K::ConnectionRefused) => Fail::new("refused", format!("{host} refused the connection on port {port}. Check the port.")),
            Some(K::HostUnreachable | K::NetworkUnreachable) => Fail::new("unreachable", format!("{host} cannot be reached from the hub's network.")),
            Some(K::ConnectionReset | K::UnexpectedEof | K::BrokenPipe) => Fail::new("closed", format!("{host} closed the connection.")),
            _ if low.contains("dns") || low.contains("lookup") || low.contains("name or service") => {
                Fail::new("dns", format!("The name {host} cannot be found."))
            }
            _ => Fail::new("network", format!("Cannot talk to {host}: {text}")),
        }
    }
}

/// Reads a whole answer, but never more than `max` bytes.
pub async fn body(http: &Http, r: reqwest::Response, max: usize) -> Result<Vec<u8>, Fail> {
    use futures::StreamExt;
    let mut out = vec![];
    let mut s = r.bytes_stream();
    while let Some(b) = s.next().await {
        let b = b.map_err(|e| http.fail(e))?;
        if out.len() + b.len() > max {
            return Err(Fail::new("too_large", format!("{} sent more than {} MB.", http.name, max >> 20)));
        }
        out.extend_from_slice(&b);
    }
    Ok(out)
}

/// A signed-in device.
#[derive(Clone)]
pub enum Session {
    Esxi(Arc<esxi::Client>),
    Synology(Arc<synology::Client>),
}
impl Session {
    pub async fn close(&self) {
        let bye = async {
            match self {
                Self::Esxi(c) => c.logout().await,
                Self::Synology(c) => c.logout().await,
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(5), bye).await;
    }
}

impl Native {
    /// The session of a device, or a new one. Callers wait for each other, so that it signs in once.
    pub async fn session(self: &Arc<Self>, h: &Arc<Host>) -> Result<Session, Fail> {
        let mut slot = h.session.lock().await;
        if let Some(s) = slot.as_ref() {
            return Ok(s.clone());
        }
        h.may_dial()?;
        let t = h.target.load_full();
        h.set_state(State::Connecting, None);
        self.changed();
        let (connect, timeout, _) = self.times(&t);
        let secret = match &h.trial {
            Some(s) => Ok(s.clone()),
            None => self.secret(&t).await,
        };
        let at = Instant::now();
        let r = match secret {
            Err(e) => Err(Fail::new("credential", e.to_string())),
            Ok(s) => match t.manager {
                Manager::Esxi => esxi::Client::open(&t, s, connect, timeout).await.map(|c| Session::Esxi(Arc::new(c))),
                _ => synology::Client::open(&t, s, connect, timeout).await.map(|c| Session::Synology(Arc::new(c))),
            },
        };
        match r {
            Ok(s) => {
                *slot = Some(s.clone());
                h.dialed();
                h.status.lock().unwrap().latency_ms = Some((at.elapsed().as_secs_f64() * 1000.0).round());
                let _ = sqlx::query("UPDATE native_targets SET last_connected_at=? WHERE id=?").bind(now_ms()).bind(&t.id).execute(&self.db).await;
                tokio::spawn(self.clone().watch_session(h.clone()));
                self.changed();
                Ok(s)
            }
            Err(f) => {
                self.failed(h, &t, &f).await;
                Err(f)
            }
        }
    }

    /// Signs out when nobody has used the device for a while.
    async fn watch_session(self: Arc<Self>, h: Arc<Host>) {
        loop {
            tokio::select! {
                () = h.closed.cancelled() => return,
                () = self.stop.cancelled() => return,
                () = tokio::time::sleep(Duration::from_secs(if cfg!(feature = "test-tools") { 1 } else { 30 })) => {}
            }
            if !h.connected() {
                return;
            }
            let idle = h.target.load().config.idle_minutes.unwrap_or(self.settings.load().native.idle_minutes);
            if idle > 0 && h.active.load(Ordering::Relaxed) == 0 && now_ms() - h.used.load(Ordering::Relaxed) > idle as i64 * 60_000 {
                h.disconnect().await;
                self.changed();
                return;
            }
        }
    }

    /// Notes that a device stopped answering, so that the dashboard shows it and the next use signs in again.
    pub async fn lost(&self, h: &Arc<Host>, f: &Fail) {
        if h.trial.is_some() || !matches!(f.code, "timeout" | "refused" | "unreachable" | "closed" | "dns" | "network" | "auth_failed" | "host_key_changed") {
            return;
        }
        *h.session.lock().await = None;
        let t = h.target.load_full();
        self.failed(h, &t, f).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints() {
        let f = fingerprint(b"x");
        assert_eq!(f.len(), 95);
        assert_eq!(parse_fingerprint(&f).unwrap(), f);
        assert_eq!(parse_fingerprint(&format!("SHA256:{}", f.replace(':', "").to_lowercase())).unwrap(), f);
        for bad in ["", "sha256:", "AA:BB", "ssh-ed25519 AAAA"] {
            assert!(parse_fingerprint(bad).is_err(), "{bad}");
        }
    }
}
