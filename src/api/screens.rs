//! Screens of virtual machines in the dashboard: a request opens the connection to the host, then a WebSocket carries it.
use super::*;
use axum::extract::{
    Path,
    ws::{Message, WebSocket, WebSocketUpgrade},
};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message as Theirs;

pub fn routes(a: &mut Api) {
    a.tag = "native";
    a.post::<Allow, _, _>(
        "/native/targets/{id}/screens",
        ADMIN,
        "native.target.screens",
        "Allow the screens of virtual machines in the dashboard, or not",
        allow,
    );
    a.post::<(), _, _>("/native/targets/{id}/machines/{vm}/screen", ADMIN, "native.screen.open", "Open the screen of a virtual machine", open);
    a.get("/native/screens/{id}/socket", ADMIN, "The opened screen in the VNC protocol, as a WebSocket", socket);
}

#[derive(Deserialize, JsonSchema)]
struct Allow {
    on: bool,
}
async fn allow(c: Ctx, Path(id): Path<String>, Body(b): Body<Allow>) -> ApiResult<Response> {
    let mut t = native::find(&c, &id).await?;
    t.config.screens = b.on;
    t.validate().map_err(native::said)?;
    sqlx::query("UPDATE native_targets SET config=?,updated_at=? WHERE id=?")
        .bind(serde_json::to_string(&t.config)?)
        .bind(crate::settings::now_ms())
        .bind(&id)
        .execute(&c.hub.db)
        .await?;
    c.hub.gateway.reload().await?;
    Ok(audited(format!("{}: {}", t.name, if b.on { "on" } else { "off" }), native::shown(&c, &id).await?))
}

async fn open(c: Ctx, Path((id, vm)): Path<(String, String)>) -> ApiResult<Response> {
    let (n, user) = (c.hub.gateway.shared.native.clone(), c.user.clone());
    // A browser that leaves while this connects must not leave half a connection behind.
    let work = tokio::spawn(async move { n.open_console(&user.user_id, &user.username, &id, &vm).await });
    let (screen, name) = work.await.map_err(ApiError::internal)??;
    Ok(audited(name.clone(), json!({"id": screen, "name": name})))
}

/// The first message of the browser. The token proves that the hub's own page opened the socket: browsers let any page do that.
#[derive(Deserialize)]
struct First {
    csrf: String,
}
async fn socket(c: Ctx, Path(id): Path<String>, up: WebSocketUpgrade) -> Response {
    up.max_message_size(1 << 20).on_upgrade(move |s| talk(c, id, s))
}
async fn talk(c: Ctx, id: String, mut s: WebSocket) {
    let first = tokio::time::timeout(Duration::from_secs(10), s.recv()).await;
    let Ok(Some(Ok(Message::Text(m)))) = first else { return };
    if !serde_json::from_str::<First>(&m).is_ok_and(|f| crypto::ct_eq(&f.csrf, &c.user.csrf)) {
        return;
    }
    let Some(mut console) = c.hub.gateway.shared.native.take_console(&c.user.user_id, &id) else { return };
    if s.send(Message::Text(r#"{"ready":true}"#.into())).await.is_err() {
        return;
    }
    let allowed = console.allowed();
    let (mut to_host, mut from_host) = (&mut console.stream).split();
    let (mut to_browser, mut from_browser) = s.split();
    // Everything is passed on as it comes. A side that takes nothing for this long is gone.
    let patience = Duration::from_secs(60);
    let down = async {
        let mut ping = tokio::time::interval(Duration::from_secs(25));
        loop {
            let m = tokio::select! {
                m = from_host.next() => match m {
                    Some(Ok(Theirs::Binary(b))) => Message::Binary(b),
                    Some(Ok(Theirs::Ping(_) | Theirs::Pong(_))) => continue,
                    _ => break,
                },
                _ = ping.tick() => Message::Ping(Default::default()),
            };
            if !matches!(tokio::time::timeout(patience, to_browser.send(m)).await, Ok(Ok(()))) {
                break;
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(5), to_browser.close()).await;
    };
    let up = async {
        // The browser answers every ping, so silence means that it is gone.
        while let Ok(Some(Ok(m))) = tokio::time::timeout(Duration::from_secs(90), from_browser.next()).await {
            let b = match m {
                Message::Binary(b) => b,
                Message::Ping(_) | Message::Pong(_) => continue,
                _ => break,
            };
            if !matches!(tokio::time::timeout(patience, to_host.send(Theirs::Binary(b))).await, Ok(Ok(()))) {
                break;
            }
        }
    };
    let forbidden = async {
        while allowed() {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    tokio::select! {
        () = down => {}
        () = up => {}
        () = forbidden => {}
        () = signed_out(c.hub.clone(), c.user.id_hash.clone()) => {}
    }
    let _ = tokio::time::timeout(Duration::from_secs(5), to_host.close()).await;
}
