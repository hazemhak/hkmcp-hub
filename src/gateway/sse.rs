//! Client side of the older HTTP + SSE transport (protocol 2024-11-05), which rmcp no longer ships.
use crate::{
    bail,
    error::anyhow_lite::{Context, Result},
};
use futures::StreamExt;
use rmcp::{
    RoleClient,
    service::{RxJsonRpcMessage, TxJsonRpcMessage},
};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::sync::PollSender;
use url::Url;

const MAX_EVENT: usize = 16 * 1024 * 1024;

#[derive(Default)]
struct Parser {
    line: Vec<u8>,
    event: String,
    data: String,
    skip_lf: bool,
}
impl Parser {
    /// Feeds bytes and returns finished (event, data) pairs.
    fn feed(&mut self, bytes: &[u8]) -> Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        for &b in bytes {
            if std::mem::take(&mut self.skip_lf) && b == b'\n' {
                continue;
            }
            if b != b'\n' && b != b'\r' {
                self.line.push(b);
                if self.line.len() + self.data.len() > MAX_EVENT {
                    bail!("an event is larger than 16 MB");
                }
                continue;
            }
            self.skip_lf = b == b'\r';
            let line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).into_owned();
            if line.is_empty() {
                let event = std::mem::take(&mut self.event);
                let mut data = std::mem::take(&mut self.data);
                if !data.is_empty() {
                    data.pop();
                    out.push((if event.is_empty() { "message".into() } else { event }, data));
                }
                continue;
            }
            let (k, v) = line.split_once(':').unwrap_or((&line, ""));
            let v = v.strip_prefix(' ').unwrap_or(v);
            match k {
                "event" => self.event = v.into(),
                "data" => {
                    self.data.push_str(v);
                    self.data.push('\n');
                }
                _ => {}
            }
        }
        Ok(out)
    }
}

type Transport = (PollSender<TxJsonRpcMessage<RoleClient>>, ReceiverStream<RxJsonRpcMessage<RoleClient>>);

pub async fn connect(http: reqwest::Client, url: Url, headers: http::HeaderMap, timeout: Duration) -> Result<Transport> {
    let res = http.get(url.clone()).headers(headers.clone()).header("accept", "text/event-stream").send().await?;
    if !res.status().is_success() {
        bail!("the server answered HTTP {}", res.status());
    }
    let mut body = res.bytes_stream();
    let mut parser = Parser::default();
    let mut backlog = std::collections::VecDeque::new();
    let endpoint = tokio::time::timeout(timeout, async {
        loop {
            let chunk = body.next().await.context("the event stream ended before naming its endpoint")??;
            backlog.extend(parser.feed(&chunk)?);
            while let Some((event, data)) = backlog.pop_front() {
                if event == "endpoint" {
                    return Ok::<_, crate::error::anyhow_lite::Error>(url.join(data.trim())?);
                }
            }
        }
    })
    .await
    .context("the server did not name its message endpoint in time")??;
    // Credentials follow the endpoint, so it must stay on the configured server.
    if endpoint.origin() != url.origin() {
        bail!("the server pointed to a different origin ({})", endpoint.origin().ascii_serialization());
    }

    let (in_tx, in_rx) = mpsc::channel(64);
    let (out_tx, mut out_rx) = mpsc::channel::<TxJsonRpcMessage<RoleClient>>(64);
    // Weak, so a dropped event stream still ends the connection.
    let fail_tx = in_tx.downgrade();
    tokio::spawn(async move {
        loop {
            while let Some((event, data)) = backlog.pop_front() {
                if event != "message" {
                    continue;
                }
                match serde_json::from_str(&data) {
                    Ok(m) => {
                        if in_tx.send(m).await.is_err() {
                            return;
                        }
                    }
                    Err(e) => tracing::warn!(target: "mcp::sse", "skipped a message that is not valid JSON-RPC: {e}"),
                }
            }
            let chunk = tokio::select! {
                c = body.next() => c,
                () = in_tx.closed() => return,
            };
            match chunk {
                Some(Ok(c)) => match parser.feed(&c) {
                    Ok(e) => backlog.extend(e),
                    Err(e) => return tracing::warn!(target: "mcp::sse", "{e}"),
                },
                _ => return,
            }
        }
    });
    tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let id = serde_json::to_value(&msg).ok().and_then(|v| v.get("method").and(v.get("id")).cloned());
            let (http, endpoint, headers, fail) = (http.clone(), endpoint.clone(), headers.clone(), fail_tx.clone());
            let is_request = id.is_some();
            let post = async move {
                let r = http.post(endpoint).headers(headers).timeout(Duration::from_secs(60)).json(&msg).send().await;
                let error = match r {
                    Ok(r) if r.status().is_success() => return,
                    Ok(r) => format!("the server answered HTTP {}", r.status()),
                    Err(e) => crate::error::anyhow_lite::Error::from(e).to_string(),
                };
                if let Some(id) = id
                    && let Ok(m) = serde_json::from_value(serde_json::json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":error}}))
                {
                    if let Some(tx) = fail.upgrade() {
                        let _ = tx.send(m).await;
                    }
                }
            };
            // Requests run side by side so a slow one does not hold up the rest. Notifications keep
            // their order: "initialized" must arrive before the first request.
            if is_request {
                tokio::spawn(post);
            } else {
                post.await;
            }
        }
    });
    Ok((PollSender::new(out_tx), ReceiverStream::new(in_rx)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_split_chunks_and_crlf() {
        let mut p = Parser::default();
        let mut got = vec![];
        for c in ["event: end", "point\r", "\ndata: /m?x=1\r\n\r\n: ping\n\ndata: a\ndata: b\n\n"] {
            got.extend(p.feed(c.as_bytes()).unwrap());
        }
        assert_eq!(got, [("endpoint".into(), "/m?x=1".into()), ("message".to_string(), "a\nb".to_string())]);
    }
}
