//! Terminals on SSH servers in the dashboard.
//!
//! The browser uses a WebSocket. Where a proxy does not pass those on, it reads events and sends its input with requests.
use super::*;
use crate::native::{
    Native,
    terminal::{Frame, Terminal, check_name},
};
use axum::{
    extract::{
        Path, Query,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::sse::Event as Sse,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::SinkExt;
use serde::Deserialize;
use std::time::Duration;

pub fn routes(a: &mut Api) {
    a.tag = "native";
    a.get("/native/terminals", ADMIN, "Your terminals, also those that run without a browser", list);
    a.post::<Open, _, _>("/native/targets/{id}/terminals", ADMIN, "native.terminal.open", "Open a terminal on an SSH server", open);
    a.write::<Change, _, _>(Method::PATCH, "/native/terminals/{id}", ADMIN, "", "Rename a terminal, or keep it running without a browser", change);
    a.delete("/native/terminals/{id}", ADMIN, "native.terminal.close", "Close a terminal and end what runs in it", close);
    a.get("/native/terminals/{id}/socket", ADMIN, "Show a terminal, as a WebSocket", socket);
    a.get("/native/terminals/{id}/stream", ADMIN, "Output of a terminal as server-sent events, where WebSockets do not work", stream);
    a.post::<Input, _, _>("/native/terminals/{id}/input", ADMIN, "", "Type into a terminal, or change its size", input);
}

fn native(c: &Ctx) -> &Arc<Native> {
    &c.hub.gateway.shared.native
}
fn mine(c: &Ctx, id: &str) -> ApiResult<Arc<Terminal>> {
    Ok(native(c).terminal(&c.user.user_id, id)?)
}

async fn list(c: Ctx) -> Json<Value> {
    Json(json!(native(&c).terminals_of(&c.user.user_id).iter().map(|t| t.view()).collect::<Vec<_>>()))
}

#[derive(Deserialize, JsonSchema)]
struct Open {
    cols: u16,
    rows: u16,
    /// Keep it running when no browser shows it.
    #[serde(default)]
    keep: bool,
}
async fn open(c: Ctx, Path(id): Path<String>, Body(b): Body<Open>) -> ApiResult<Json<Value>> {
    let (n, user) = (native(&c).clone(), c.user.clone());
    // A browser that leaves while this connects must not leave half a terminal behind.
    let work = tokio::spawn(async move { n.open_terminal(&user.user_id, &user.username, &id, b.cols, b.rows, b.keep).await });
    Ok(Json(work.await.map_err(ApiError::internal)??.view()))
}

#[derive(Deserialize, JsonSchema)]
struct Change {
    /// Empty shows the title that the programs in it set.
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    keep: Option<bool>,
}
async fn change(c: Ctx, Path(id): Path<String>, Body(b): Body<Change>) -> ApiResult<Json<Value>> {
    let t = mine(&c, &id)?;
    t.change(b.name.as_deref().map(check_name).transpose()?, b.keep);
    native(&c).changed();
    Ok(Json(t.view()))
}
async fn close(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    let t = mine(&c, &id)?;
    native(&c).close_terminal(&t);
    Ok(audited(t.view()["target"].as_str().unwrap_or_default(), json!({"ok": true})))
}

/// The first message of the browser. The token proves that the hub's own page opened the socket: browsers let any page do that.
#[derive(Deserialize)]
struct First {
    csrf: String,
    #[serde(default)]
    from: Option<u64>,
}
#[derive(Deserialize)]
struct Order {
    #[serde(default)]
    size: Option<(u16, u16)>,
    #[serde(default)]
    drawn: Option<u64>,
}
async fn socket(c: Ctx, Path(id): Path<String>, up: WebSocketUpgrade) -> ApiResult<Response> {
    let t = mine(&c, &id)?;
    Ok(up.max_message_size(1 << 20).on_upgrade(move |s| async move { talk(c, t, s).await }))
}
async fn talk(c: Ctx, t: Arc<Terminal>, mut s: WebSocket) {
    let first = tokio::time::timeout(Duration::from_secs(10), s.recv()).await;
    let Ok(Some(Ok(Message::Text(m)))) = first else { return };
    let Ok(first) = serde_json::from_str::<First>(&m) else { return };
    if !crypto::ct_eq(&first.csrf, &c.user.csrf) {
        return;
    }
    let mut v = t.watch(first.from);
    let end = signed_out(c.hub.clone(), c.user.id_hash.clone());
    tokio::pin!(end);
    // The browser answers every ping, so silence means that it is gone.
    let silence = Duration::from_secs(90);
    let quiet = tokio::time::sleep(silence);
    tokio::pin!(quiet);
    loop {
        let frame = tokio::select! {
            f = v.next() => f,
            m = s.recv() => {
                quiet.as_mut().reset(tokio::time::Instant::now() + silence);
                match m {
                    Some(Ok(Message::Binary(b))) => if v.current() && t.type_in(b).is_err() { break },
                    Some(Ok(Message::Text(m))) => {
                        let Ok(o) = serde_json::from_str::<Order>(&m) else { break };
                        if let Some((cols, rows)) = o.size.filter(|_| v.current()) {
                            t.resize(cols, rows);
                        }
                        if let Some(to) = o.drawn {
                            v.drawn(to);
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                    _ => {}
                }
                continue;
            }
            () = &mut end => break,
            () = &mut quiet => break,
        };
        let m = match frame {
            None => break,
            Some(Frame::Data(b)) => Message::Binary(b),
            Some(Frame::Hello(j)) => Message::Text(json!({"hello": j}).to_string().into()),
            Some(Frame::Ping) => Message::Text(r#"{"ping":true}"#.into()),
            Some(Frame::Over(j)) => Message::Text(json!({"over": j}).to_string().into()),
        };
        // A browser that takes nothing for this long is gone.
        if !matches!(tokio::time::timeout(Duration::from_secs(60), s.send(m)).await, Ok(Ok(()))) {
            return;
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(5), s.close()).await;
}

#[derive(Deserialize)]
struct Since {
    #[serde(default)]
    from: Option<u64>,
}
async fn stream(c: Ctx, Path(id): Path<String>, Query(q): Query<Since>) -> ApiResult<Response> {
    let v = mine(&c, &id)?.watch(q.from);
    let s = futures::stream::unfold(v, |mut v| async move {
        let e = match v.next().await? {
            Frame::Data(b) => Sse::default().event("data").data(STANDARD.encode(&b)),
            Frame::Hello(j) => Sse::default().event("hello").data(j.to_string()),
            Frame::Ping => Sse::default().event("ping").data("1"),
            Frame::Over(j) => Sse::default().event("over").data(j.to_string()),
        };
        Some((e, v))
    });
    Ok(system::live(c, s))
}
#[derive(Deserialize, JsonSchema)]
struct Input {
    /// Text to type, in base64.
    #[serde(default)]
    data: String,
    /// Columns and rows.
    #[serde(default)]
    size: Option<(u16, u16)>,
}
async fn input(c: Ctx, Path(id): Path<String>, Body(b): Body<Input>) -> ApiResult<Json<Value>> {
    let t = mine(&c, &id)?;
    if let Some((cols, rows)) = b.size {
        t.resize(cols, rows);
    }
    if !b.data.is_empty() {
        t.type_in(STANDARD.decode(&b.data).map_err(|_| ApiError::bad("The input is not base64"))?.into())?;
    }
    Ok(done())
}
