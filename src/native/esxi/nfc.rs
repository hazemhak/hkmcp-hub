//! Moving file contents: single files of a datastore, and whole disks through VMware's export and import.
use super::super::transfer::{Source, of_response};
use super::{
    Client, DsPath, Fail, Mor,
    xml::{Node, W},
};
use futures::StreamExt;
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

const SAFE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');
fn enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, SAFE).to_string()
}
fn url(c: &Client, p: &DsPath) -> String {
    let path = p.path.split('/').map(enc).collect::<Vec<_>>().join("/");
    format!("{}/folder/{path}?dcPath={}&dsName={}", c.http.base, enc(&c.place.datacenter_name), enc(&p.store))
}
fn refused(s: reqwest::StatusCode, p: &str) -> Fail {
    match s.as_u16() {
        401 | 403 => Fail::new("permission_denied", format!("The account may not use {p}.")),
        404 => Fail::new("not_found", format!("{p} does not exist.")),
        507 => Fail::new("no_space", "There is not enough space on the datastore."),
        _ => Fail::new("vmware", format!("The host answered with the error {s} for {p}.")),
    }
}

/// The session may have ended since the last request. Files have no fault for that, so it is asked first.
async fn fresh(c: &Client) -> Result<(), Fail> {
    c.get(&c.place.host, &["name"]).await.map(drop)
}
pub(super) async fn put(c: &Client, p: &DsPath, s: Source) -> Result<(), Fail> {
    fresh(c).await?;
    let r = c
        .http
        .client
        .put(url(c, p))
        .header("Cookie", c.cookie())
        .header("Content-Type", "application/octet-stream")
        .header("Content-Length", s.size)
        .body(reqwest::Body::wrap_stream(s.stream))
        .send()
        .await
        .map_err(|e| c.http.fail(e))?;
    if r.status().is_success() { Ok(()) } else { Err(refused(r.status(), &p.to_string())) }
}
pub(super) async fn get(c: &Client, p: &DsPath) -> Result<Source, Fail> {
    fresh(c).await?;
    let r = c.http.client.get(url(c, p)).header("Cookie", c.cookie()).send().await.map_err(|e| c.http.fail(e))?;
    if !r.status().is_success() {
        return Err(refused(r.status(), &p.to_string()));
    }
    let size = r.content_length().ok_or_else(|| Fail::new("vmware", "The host did not say how large the file is."))?;
    Ok(Source { size, stream: of_response(r).boxed() })
}

/// A disk that the host offers for download, or waits for.
pub(super) struct Part {
    url: String,
    pub name: String,
}
/// The host's promise to hold a machine still while its disks are moved.
pub(super) struct Lease {
    c: Arc<Client>,
    mor: Mor,
    pub entity: Mor,
    pub disks: Vec<Part>,
    percent: Arc<std::sync::atomic::AtomicI64>,
    _alive: tokio_util::task::AbortOnDropHandle<()>,
}
impl Lease {
    pub async fn open(c: &Arc<Client>, method: &str, this: &Mor, body: &str, ct: &CancellationToken) -> Result<Self, Fail> {
        let r = c.call(method, this, body).await?;
        let mor = Mor::of(r.at("returnval")).ok_or_else(|| Fail::new("vmware", "The host gave no lease."))?;
        let until = tokio::time::Instant::now() + Duration::from_secs(300);
        let info = loop {
            let o = c.get(&mor, &["state", "info", "error"]).await?;
            match o.str("state") {
                "ready" => break o.at("info").clone(),
                "error" => {
                    let e = o.at("error");
                    return Err(super::fault_of(&e.at("fault").ty, e.at("fault"), e.str("localizedMessage")));
                }
                _ if tokio::time::Instant::now() > until || ct.is_cancelled() => {
                    let _ = c.call("HttpNfcLeaseAbort", &mor, "").await;
                    return Err(if ct.is_cancelled() {
                        Fail::new("cancelled", "The request was cancelled.")
                    } else {
                        Fail::new("timeout", "The host did not get the machine ready in time.")
                    });
                }
                _ => tokio::time::sleep(Duration::from_millis(500)).await,
            }
        };
        let percent = Arc::new(std::sync::atomic::AtomicI64::new(0));
        // The host ends a lease that it hears nothing about.
        let alive = {
            let (c, mor, percent) = (c.clone(), mor.clone(), percent.clone());
            let every = Duration::from_secs((info.int("leaseTimeout").unwrap_or(300) / 5).clamp(5, 60) as u64);
            tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
                loop {
                    tokio::time::sleep(every).await;
                    let p = percent.load(std::sync::atomic::Ordering::Relaxed);
                    let _ = c
                        .call(
                            "HttpNfcLeaseProgress",
                            &mor,
                            &W::new(|w| {
                                w.t("percent", p);
                            }),
                        )
                        .await;
                }
            }))
        };
        let disks = info.all("deviceUrl").filter(|d| d.flag("disk") == Some(true)).map(|d| part(c, d)).collect::<Result<Vec<_>, _>>();
        let lease = Self { c: c.clone(), entity: Mor::of(info.at("entity")).unwrap_or_default(), mor, disks: vec![], percent, _alive: alive };
        match disks {
            Ok(disks) => Ok(Self { disks, ..lease }),
            Err(f) => {
                lease.abort().await;
                Err(f)
            }
        }
    }
    pub fn percent(&self, p: i64) {
        self.percent.store(p.clamp(0, 99), std::sync::atomic::Ordering::Relaxed);
    }
    pub async fn download(&self, d: &Part) -> Result<futures::stream::BoxStream<'static, std::io::Result<bytes::Bytes>>, Fail> {
        let r = self.c.http.client.get(&d.url).header("Cookie", self.c.cookie()).send().await.map_err(|e| self.c.http.fail(e))?;
        if !r.status().is_success() {
            return Err(refused(r.status(), &d.name));
        }
        Ok(of_response(r).boxed())
    }
    pub async fn upload(&self, d: &Part, s: Source) -> Result<(), Fail> {
        let r = self
            .c
            .http
            .client
            .post(&d.url)
            .header("Cookie", self.c.cookie())
            .header("Content-Type", "application/x-vnd.vmware-streamVmdk")
            .header("Content-Length", s.size)
            .body(reqwest::Body::wrap_stream(s.stream))
            .send()
            .await
            .map_err(|e| self.c.http.fail(e))?;
        if r.status().is_success() { Ok(()) } else { Err(refused(r.status(), &d.name)) }
    }
    pub async fn complete(self) -> Result<(), Fail> {
        let _ = self
            .c
            .call(
                "HttpNfcLeaseProgress",
                &self.mor,
                &W::new(|w| {
                    w.t("percent", 100);
                }),
            )
            .await;
        self.c.call("HttpNfcLeaseComplete", &self.mor, "").await.map(drop)
    }
    pub async fn abort(self) {
        let _ = self.c.call("HttpNfcLeaseAbort", &self.mor, "").await;
    }
}
/// Only addresses on the host itself: the session goes along with the request.
fn part(c: &Client, d: &Node) -> Result<Part, Fail> {
    let bad = || Fail::new("vmware", "The host offered a disk at an address the hub does not use.");
    let u = d.str("url");
    let rest = u.strip_prefix("https://").ok_or_else(bad)?;
    let (_, path) = rest.split_once('/').ok_or_else(bad)?;
    Ok(Part { url: format!("{}/{path}", c.http.base), name: d.opt("targetId").unwrap_or("disk").to_string() })
}
