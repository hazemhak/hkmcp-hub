//! Outbound request policy. Public addresses are allowed; private ones only for servers an
//! administrator marked "allow LAN", and only inside the configured networks.
use crate::{bail, error::anyhow_lite::Result};
use ipnet::IpNet;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use url::{Host, Url};

#[derive(Debug, Clone, Default)]
pub struct Policy {
    pub allow_lan: bool,
    pub lan: Vec<IpNet>,
}

/// Unwraps IPv4 addresses carried inside IPv6 ones (mapped, NAT64, 6to4), so they get IPv4 rules.
pub fn canonical(ip: IpAddr) -> IpAddr {
    let IpAddr::V6(v6) = ip else { return ip };
    if let Some(v4) = v6.to_ipv4_mapped() {
        return v4.into();
    }
    let s = v6.segments();
    let tail = |a: u16, b: u16| IpAddr::V4(Ipv4Addr::from((u32::from(a) << 16) | u32::from(b)));
    match s {
        [0x64, 0xff9b, 0, 0, 0, 0, a, b] => tail(a, b),
        [0x2002, a, b, ..] => tail(a, b),
        [0, 0, 0, 0, 0, 0, a, b] if (a, b) != (0, 0) && (a, b) != (0, 1) => tail(a, b),
        _ => ip,
    }
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_private()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_broadcast()
                || a.is_documentation()
                || a.is_multicast()
                || o[0] == 0
                || o[0] >= 240
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (18..20).contains(&o[1])))
        }
        IpAddr::V6(a) => {
            // Global unicast only, without the documentation and special-purpose blocks.
            let s = a.segments();
            (s[0] & 0xe000) == 0x2000 && !(s[0] == 0x2001 && (s[1] == 0xdb8 || s[1] < 0x200))
        }
    }
}

/// Never reachable, even with LAN access: cloud metadata lives on link-local addresses.
fn is_forbidden(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_link_local() || a.is_unspecified() || a.is_multicast() || a.is_broadcast(),
        IpAddr::V6(a) => {
            a.is_unspecified() || a.is_multicast() || (a.segments()[0] & 0xffc0) == 0xfe80 || a == "fd00:ec2::254".parse::<std::net::Ipv6Addr>().unwrap()
        }
    }
}

impl Policy {
    pub fn allows(&self, ip: IpAddr) -> bool {
        let ip = canonical(ip);
        if is_forbidden(ip) {
            return false;
        }
        is_public(ip) || (self.allow_lan && self.lan.iter().any(|n| n.contains(&ip)))
    }

    /// Checks the scheme and any literal address. Host names are checked when they resolve.
    pub fn check_url(&self, url: &Url) -> Result<()> {
        if !matches!(url.scheme(), "http" | "https") {
            bail!("only http and https addresses are allowed");
        }
        let ip = match url.host() {
            Some(Host::Ipv4(a)) => IpAddr::V4(a),
            Some(Host::Ipv6(a)) => IpAddr::V6(a),
            Some(Host::Domain(_)) => return Ok(()),
            None => bail!("the address has no host"),
        };
        if !self.allows(ip) {
            bail!("{}", denied(ip, self.allow_lan));
        }
        Ok(())
    }

    /// Like `check_url`, and also resolves the name. Needed when an HTTP proxy does the real lookup.
    pub async fn check_url_resolved(&self, url: &Url) -> Result<()> {
        self.check_url(url)?;
        if let Some(Host::Domain(d)) = url.host()
            && proxied()
            && let Ok(addrs) = tokio::net::lookup_host((d, 80)).await
        {
            for a in addrs {
                if !self.allows(a.ip()) {
                    bail!("{}", denied(a.ip(), self.allow_lan));
                }
            }
        }
        Ok(())
    }
}

fn denied(ip: IpAddr, lan: bool) -> String {
    if lan {
        format!("{ip} is not in the LAN allowlist (Settings, Security)")
    } else {
        format!("{ip} is a private or reserved address. Turn on \"Allow LAN access\" for this server if you trust it")
    }
}

fn proxy_hosts() -> &'static [String] {
    static HOSTS: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]
            .iter()
            .filter_map(|v| std::env::var(v).ok())
            .filter_map(|v| Url::parse(&v).ok()?.host_str().map(String::from))
            .collect()
    });
    &HOSTS
}
fn proxied() -> bool {
    !proxy_hosts().is_empty()
}

struct GuardedResolver(Arc<Policy>);
impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let policy = self.0.clone();
        Box::pin(async move {
            let host = name.as_str().to_string();
            let found: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            if proxy_hosts().contains(&host) {
                return Ok(Box::new(found.into_iter()) as Addrs);
            }
            let allowed: Vec<SocketAddr> = found.iter().copied().filter(|a| policy.allows(a.ip())).collect();
            match (allowed.is_empty(), found.first()) {
                (true, Some(a)) => Err(denied(a.ip(), policy.allow_lan).into()),
                _ => Ok(Box::new(allowed.into_iter()) as Addrs),
            }
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Redirects {
    /// Follow only within the same origin, so custom credential headers never leave it.
    SameOrigin,
    /// Follow anywhere the policy allows. For downloads and catalogs without credentials.
    Any,
}

pub fn client(policy: Policy, redirects: Redirects, connect: Duration) -> Result<reqwest::Client> {
    let policy = Arc::new(policy);
    let p = policy.clone();
    let redirect = reqwest::redirect::Policy::custom(move |a| {
        if a.previous().len() > 5 {
            return a.error("too many redirects");
        }
        if let Err(e) = p.check_url(a.url()) {
            return a.error(e.to_string());
        }
        let same = a.previous().last().is_some_and(|u| u.origin() == a.url().origin());
        let downgrade = a.previous().last().is_some_and(|u| u.scheme() == "https") && a.url().scheme() == "http";
        if (redirects == Redirects::SameOrigin && !same) || downgrade { a.stop() } else { a.follow() }
    });
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(super::tls::client_config()?)
        .dns_resolver(Arc::new(GuardedResolver(policy)))
        .redirect(redirect)
        .connect_timeout(connect)
        .pool_idle_timeout(Duration::from_secs(90))
        .tcp_keepalive(Duration::from_secs(30))
        .user_agent(concat!("hkmcp-hub/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

/// For one device that an administrator entered with its address: directly, without a proxy, and without following it
/// anywhere else. Cloud metadata stays out of reach.
pub fn device_client(tls: rustls::ClientConfig, connect: Duration) -> Result<reqwest::Client> {
    let policy = Policy { allow_lan: true, lan: vec!["0.0.0.0/0".parse()?, "::/0".parse()?] };
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .dns_resolver(Arc::new(GuardedResolver(Arc::new(policy))))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .http1_only()
        .connect_timeout(connect)
        .pool_idle_timeout(Duration::from_secs(60))
        .tcp_keepalive(Duration::from_secs(30))
        .user_agent(concat!("hkmcp-hub/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lan() -> Policy {
        Policy { allow_lan: true, lan: vec!["192.168.0.0/16".parse().unwrap(), "127.0.0.0/8".parse().unwrap(), "169.254.0.0/16".parse().unwrap()] }
    }

    #[test]
    fn blocks_private_by_default() {
        let p = Policy::default();
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.21",
            "172.16.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "::1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
            "2002:7f00:1::",
            "fe80::1",
            "fc00::1",
            "::127.0.0.1",
            "224.0.0.1",
            "2001:db8::1",
        ] {
            assert!(!p.allows(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "93.184.216.34", "2606:4700::1111"] {
            assert!(p.allows(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn lan_needs_allowlist_and_never_metadata() {
        assert!(lan().allows("192.168.1.21".parse().unwrap()));
        assert!(!lan().allows("10.0.0.1".parse().unwrap()));
        assert!(!lan().allows("169.254.169.254".parse().unwrap()));
    }

    #[test]
    fn url_forms() {
        let p = Policy::default();
        for u in ["http://127.0.0.1/", "http://2130706433/", "http://0x7f.1/", "http://[::1]/", "file:///etc/passwd", "http://[::ffff:127.0.0.1]/"] {
            assert!(p.check_url(&Url::parse(u).unwrap()).is_err(), "{u}");
        }
        assert!(p.check_url(&Url::parse("https://example.com/mcp").unwrap()).is_ok());
    }

    #[tokio::test]
    async fn names_that_resolve_to_loopback_are_refused() {
        crate::net::tls::install_crypto();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let c = client(Policy::default(), Redirects::Any, Duration::from_secs(2)).unwrap();
        let url = format!("http://localhost:{}/", l.local_addr().unwrap().port());
        let e = c.get(url).send().await.unwrap_err();
        assert!(format!("{e:?}").contains("private or reserved"), "{e:?}");
    }
}
