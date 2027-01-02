//! Remote Desktop of the Windows Manager in the dashboard: its settings, and the socket with the picture.
use super::*;
use crate::native::{
    Fail, Native,
    desktop::rdp::{Hand, Show},
};
use axum::extract::{
    Path,
    ws::{Message, WebSocket, WebSocketUpgrade},
};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use std::time::Duration;

pub fn routes(a: &mut Api) {
    a.tag = "native";
    a.get("/native/targets/{id}/desktop", ADMIN, "Remote Desktop settings of a Windows computer, without its password", show);
    a.write::<Save, _, _>(
        Method::PUT,
        "/native/targets/{id}/desktop",
        ADMIN,
        "native.desktop.change",
        "Turn Remote Desktop on or off in the hub, and set its account",
        save,
    );
    a.post::<State, _, _>(
        "/native/targets/{id}/desktop/state",
        ADMIN,
        "native.desktop.state",
        "See whether Remote Desktop is on at the computer, or turn it on there",
        state,
    );
    a.get("/native/targets/{id}/desktop/socket", ADMIN, "The desktop of a Windows computer, as a WebSocket", socket);
}

fn native(c: &Ctx) -> &Arc<Native> {
    &c.hub.gateway.shared.native
}
async fn computer(c: &Ctx, id: &str) -> ApiResult<String> {
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM native_targets WHERE id=? AND manager='windows'").bind(id).fetch_optional(&c.hub.db).await?;
    name.ok_or_else(|| ApiError::not_found("This computer does not exist"))
}

async fn show(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    computer(&c, &id).await?;
    Ok(Json(native(&c).desktop(&id).await?.view()))
}

#[derive(Deserialize, JsonSchema)]
struct Save {
    enabled: bool,
    #[serde(default = "usual")]
    port: u16,
    /// Empty uses the account of the SSH connection.
    #[serde(default)]
    username: String,
    /// Leave it out to keep the stored one.
    #[serde(default)]
    password: Option<String>,
}
fn usual() -> u16 {
    3389
}
async fn save(c: Ctx, Path(id): Path<String>, Body(b): Body<Save>) -> ApiResult<Response> {
    let name = computer(&c, &id).await?;
    let s = native(&c).save_desktop(&id, b.enabled, b.port, &b.username, b.password.as_deref()).await.map_err(|e| ApiError::bad(e.to_string()))?;
    // Logs hide the new password too.
    c.hub.gateway.reload().await?;
    Ok(audited(format!("{name}: {}", if s.enabled { "on" } else { "off" }), s.view()))
}

#[derive(Deserialize, JsonSchema)]
struct State {
    /// Turn it on at the computer. The firewall there stays as it is.
    #[serde(default)]
    turn_on: bool,
}
async fn state(c: Ctx, Path(id): Path<String>, Body(b): Body<State>) -> ApiResult<Response> {
    let name = computer(&c, &id).await?;
    let (n, on) = (native(&c).clone(), b.turn_on);
    let work = tokio::spawn(async move { n.desktop_state(&id, on).await });
    let v = work.await.map_err(ApiError::internal)??;
    Ok(audited(format!("{name}: {}", if on { "turned on" } else { "looked" }), v))
}

/// The first message of the browser. The token proves that the hub's own page opened the socket: browsers let any page do that.
#[derive(Deserialize)]
struct First {
    csrf: String,
    width: u16,
    height: u16,
    scale: u32,
    #[serde(default)]
    sound: bool,
    /// Used once, when none is stored.
    #[serde(default)]
    password: Option<String>,
}
async fn socket(c: Ctx, Path(id): Path<String>, up: WebSocketUpgrade) -> ApiResult<Response> {
    computer(&c, &id).await?;
    Ok(up.max_message_size(4 << 20).on_upgrade(move |s| async move { talk(c, id, s).await }))
}

fn over(f: &Fail) -> Message {
    Message::Text(json!({"over": {"code": f.code, "message": f.message}}).to_string().into())
}

async fn talk(c: Ctx, id: String, mut s: WebSocket) {
    let first = tokio::time::timeout(Duration::from_secs(10), s.recv()).await;
    let Ok(Some(Ok(Message::Text(m)))) = first else { return };
    let Ok(first) = serde_json::from_str::<First>(&m) else { return };
    if !crypto::ct_eq(&first.csrf, &c.user.csrf) {
        return;
    }
    let n = native(&c).clone();
    let (size, user) = ((first.width, first.height), c.user.username.clone());
    let opened = n.open_desktop(&id, size, first.scale, first.sound, first.password).await;
    let ok = opened.is_ok();
    let detail = opened.as_ref().err().map_or("", |f| f.code);
    c.hub.audit(Some(&user), "native.desktop.open", &id, detail, Some(c.info.ip), ok).await;
    let mut d = match opened {
        Ok(d) => d,
        Err(f) => {
            let _ = s.send(over(&f)).await;
            let _ = tokio::time::timeout(Duration::from_secs(5), s.close()).await;
            return;
        }
    };
    let (mut to, mut from) = s.split();
    let end = no_longer(&c);
    tokio::pin!(end);
    // The browser answers every ping, so silence means that it is gone.
    let silence = Duration::from_secs(60);
    let quiet = tokio::time::sleep(silence);
    tokio::pin!(quiet);
    let mut ping = tokio::time::interval(Duration::from_secs(15));
    let mut why = None;
    loop {
        let m = tokio::select! {
            f = d.show.recv() => match f {
                Some(Show::Text(v)) => Message::Text(v.to_string().into()),
                Some(Show::Data(b)) => {
                    if b.first() == Some(&2) {
                        d.sound_sent();
                    }
                    Message::Binary(b)
                }
                Some(Show::Over(f)) => {
                    let m = over(&f);
                    why = Some(f);
                    let _ = tokio::time::timeout(Duration::from_secs(10), to.send(m)).await;
                    break;
                }
                None => break,
            },
            m = from.next() => {
                quiet.as_mut().reset(tokio::time::Instant::now() + silence);
                match m {
                    Some(Ok(Message::Text(m))) => {
                        // What a newer dashboard sends and this hub does not know is left out.
                        if let Ok(h) = serde_json::from_str::<Vec<Hand>>(&m) {
                            for h in h {
                                if d.hands.send(h).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    _ => {}
                }
                continue;
            }
            _ = ping.tick() => Message::Ping(Default::default()),
            () = &mut quiet => break,
            () = &mut end => break,
            () = d.stop.cancelled() => {
                let _ = to.send(over(&Fail::new("changed", "The settings of this computer were changed."))).await;
                break;
            }
        };
        // A browser that takes nothing for this long is gone.
        if !matches!(tokio::time::timeout(Duration::from_secs(30), to.send(m)).await, Ok(Ok(()))) {
            break;
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(5), to.close()).await;
    // Signing out and another window are ordinary ends.
    let why = why.filter(|f| !matches!(f.code, "signed_out" | "taken" | "restart" | "idle"));
    n.desktop_over(d, &user, why.as_ref()).await;
}

/// Waits until this person is signed out or is no administrator any more.
async fn no_longer(c: &Ctx) {
    let role = async {
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            let ok: Result<i64, _> =
                sqlx::query_scalar("SELECT count(*) FROM users WHERE id=? AND role='admin' AND disabled=0").bind(&c.user.user_id).fetch_one(&c.hub.db).await;
            if ok.is_ok_and(|n| n == 0) {
                return;
            }
        }
    };
    tokio::select! {
        () = signed_out(c.hub.clone(), c.user.id_hash.clone()) => {}
        () = role => {}
    }
}
