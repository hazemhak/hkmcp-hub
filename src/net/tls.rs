use crate::{
    bail,
    crypto::write_private,
    error::anyhow_lite::{Context, Result},
    settings::Tls,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// The crypto provider for every TLS connection. ring builds for all targets without extra tools;
/// rustls marks it deprecated only because it lacks post-quantum key exchange.
#[allow(deprecated)]
pub fn crypto() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}
/// One set of trusted certificates for all outgoing connections. Reading them per server would cost memory.
pub fn client_config() -> Result<rustls::ClientConfig> {
    use rustls_platform_verifier::BuilderVerifierExt;
    static SHARED: std::sync::OnceLock<rustls::ClientConfig> = std::sync::OnceLock::new();
    if let Some(c) = SHARED.get() {
        return Ok(c.clone());
    }
    let mut c =
        rustls::ClientConfig::builder_with_provider(Arc::new(crypto())).with_safe_default_protocol_versions()?.with_platform_verifier()?.with_no_client_auth();
    c.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(SHARED.get_or_init(|| c).clone())
}
pub fn install_crypto() {
    let _ = crypto().install_default();
}

fn files(data_dir: &Path, kind: Tls) -> (PathBuf, PathBuf) {
    let n = if kind == Tls::Custom { "custom" } else { "self-signed" };
    let d = data_dir.join("tls");
    (d.join(format!("{n}.crt")), d.join(format!("{n}.key")))
}

#[derive(Debug, Serialize)]
pub struct CertInfo {
    pub subject: String,
    pub issuer: String,
    pub names: Vec<String>,
    pub not_before: i64,
    pub not_after: i64,
    pub sha256: String,
}

fn parse(cert: &str, key: &str) -> Result<rustls::ServerConfig> {
    let certs = CertificateDer::pem_slice_iter(cert.as_bytes()).collect::<Result<Vec<_>, _>>();
    let certs = match certs {
        Ok(c) if !c.is_empty() => c,
        _ => bail!("the certificate is not valid PEM"),
    };
    let key = match PrivateKeyDer::from_pem_slice(key.as_bytes()) {
        Ok(k) => k,
        Err(_) => bail!("the private key is not valid PEM. Encrypted keys are not supported"),
    };
    let mut c = rustls::ServerConfig::builder_with_provider(Arc::new(crypto()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("the certificate and key do not match")?;
    c.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(c)
}

pub fn server_config(data_dir: &Path, kind: Tls) -> Result<Arc<rustls::ServerConfig>> {
    let (crt, key) = files(data_dir, kind);
    if kind == Tls::SelfSigned && !crt.exists() {
        generate(data_dir, vec![])?;
    }
    let read =
        |p: &Path| std::fs::read_to_string(p).context(if kind == Tls::Custom { "upload a certificate first".to_string() } else { p.display().to_string() });
    Ok(Arc::new(parse(&read(&crt)?, &read(&key)?)?))
}

/// Creates a certificate for this machine's names, valid for a year.
pub fn generate(data_dir: &Path, mut names: Vec<String>) -> Result<()> {
    names.extend(["localhost", "127.0.0.1", "::1"].map(String::from));
    names.extend(sysinfo::System::host_name());
    names.extend(local_ip().map(|i| i.to_string()));
    names.retain(|n| !n.is_empty());
    names.sort();
    names.dedup();
    let key = rcgen::KeyPair::generate()?;
    let mut p = rcgen::CertificateParams::new(names)?;
    p.distinguished_name.push(rcgen::DnType::CommonName, "HKMCP Hub");
    let now = time::OffsetDateTime::now_utc();
    p.not_before = now - time::Duration::days(1);
    p.not_after = now + time::Duration::days(365);
    p.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    let cert = p.self_signed(&key)?;
    save(data_dir, Tls::SelfSigned, &cert.pem(), &key.serialize_pem())
}

pub fn save(data_dir: &Path, kind: Tls, cert: &str, key: &str) -> Result<()> {
    parse(cert, key)?;
    std::fs::create_dir_all(data_dir.join("tls"))?;
    let (c, k) = files(data_dir, kind);
    write_private(&k, key.as_bytes())?;
    write_private(&c, cert.as_bytes())
}

pub fn info(data_dir: &Path, kind: Tls) -> Option<CertInfo> {
    let pem = std::fs::read(files(data_dir, kind).0).ok()?;
    let der = CertificateDer::from_pem_slice(&pem).ok()?;
    let (_, c) = x509_parser::parse_x509_certificate(&der).ok()?;
    let names = c
        .subject_alternative_name()
        .ok()
        .flatten()
        .map(|s| {
            s.value
                .general_names
                .iter()
                .filter_map(|g| match g {
                    x509_parser::extensions::GeneralName::DNSName(d) => Some(d.to_string()),
                    x509_parser::extensions::GeneralName::IPAddress(b) => match b.len() {
                        4 => Some(std::net::Ipv4Addr::new(b[0], b[1], b[2], b[3]).to_string()),
                        16 => <[u8; 16]>::try_from(*b).ok().map(|b| std::net::Ipv6Addr::from(b).to_string()),
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    Some(CertInfo {
        subject: c.subject().to_string(),
        issuer: c.issuer().to_string(),
        names,
        not_before: c.validity().not_before.timestamp() * 1000,
        not_after: c.validity().not_after.timestamp() * 1000,
        sha256: crate::crypto::sha256_hex(der.as_ref()),
    })
}

/// The address this machine uses to reach its network. Nothing is sent.
pub fn local_ip() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    Some(s.local_addr().ok()?.ip()).filter(|i| !i.is_unspecified())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_signed_round_trip() {
        install_crypto();
        let d = tempfile::tempdir().unwrap();
        server_config(d.path(), Tls::SelfSigned).unwrap();
        let i = info(d.path(), Tls::SelfSigned).unwrap();
        assert!(i.names.contains(&"127.0.0.1".to_string()) && i.not_after > crate::settings::now_ms());
        assert!(server_config(d.path(), Tls::Custom).is_err());
        assert!(save(d.path(), Tls::Custom, "x", "y").is_err());
    }
}
