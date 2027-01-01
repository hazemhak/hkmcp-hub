//! A stand-in for the computer use agent, for tests on systems without Windows. It speaks the real protocol and
//! pretends to work. It says so: its version is 0.0.1 and its system is "Test". One whose name starts with "Unlockable"
//! is locked and set up to be unlocked, and checks the hub's signature as the sign-in screen does. One with the name
//! "service" and the token of a paired computer stands in for the service that signs people in.
//!
//!   mock-agent <ws address of the hub> <file for its token> <name> [pairing code]
use futures::{SinkExt, StreamExt};
use hkcua_protocol::*;
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig};
use tokio_util::sync::CancellationToken;

/// A picture of one colour that every browser can read.
fn bmp(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let row = (w * 3).div_ceil(4) * 4;
    let size = 54 + row * h;
    let mut b = b"BM".to_vec();
    for n in [size, 0, 54, 40, w, h, 1 | 24 << 16, 0, row * h, 2835, 2835, 0, 0] {
        b.extend(n.to_le_bytes());
    }
    for _ in 0..h {
        let start = b.len();
        (0..w).for_each(|_| b.extend([rgb[2], rgb[1], rgb[0]]));
        b.resize(start + row as usize, 0);
    }
    b
}

async fn work(id: String, r: Request, limit: u64, stop: CancellationToken, out: mpsc::UnboundedSender<ToHub>) {
    let of = r.actions.len() as u32;
    let mut o = Outcome {
        ok: true,
        of,
        times: Times { total: 1500, input: 900, inputs: 3, find: 4000, finds: 1, cached: 300, cached_finds: 2, ..Times::default() },
        ..Outcome::default()
    };
    let end = tokio::time::sleep(Duration::from_millis(limit));
    tokio::pin!(end);
    for (i, s) in r.actions.iter().enumerate() {
        let _ = out.send(ToHub::Progress { id: id.clone(), step: i as u32 + 1, of, label: s.action.name().into() });
        let wait = if let Action::Wait { ms } = s.action { ms } else { 0 };
        let bad = tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(wait)) => None,
            () = stop.cancelled() => Some(("cancelled", "The request was cancelled.")),
            () = &mut end => Some(("timeout", "The time is over.")),
        };
        let bad = bad.or(matches!(&s.action, Action::Click { target, .. } if target.name.as_deref() == Some("Nowhere"))
            .then_some(("not_found", "Nothing here is called Nowhere.")));
        if let Some((code, why)) = bad {
            (o.ok, o.code, o.error) = (false, Some(code.into()), Some(why.into()));
            break;
        }
        o.done += 1;
        if let Action::Read { .. } = s.action {
            o.notes.push(Note { step: (i + 1).to_string(), action: "read".into(), result: Some(json!("Hello")), ..Note::default() });
        }
    }
    if r.return_state != Return::None {
        o.state = Some(json!({"app": "notepad.exe", "title": "Untitled - Notepad"}));
    }
    if r.return_state == Return::Screenshot {
        o.images.push(picture());
    }
    let _ = out.send(ToHub::Done { id, outcome: o });
}
fn picture() -> Image {
    Image {
        mime: "image/bmp".into(),
        data: bmp(8, 8, [30, 90, 160]),
        width: 8,
        height: 8,
        area: [0, 0, 1280, 720],
        hash: "abc".into(),
        source: "test".into(),
        capture_us: 5000,
        encode_us: 3000,
        ..Image::default()
    }
}
fn frame(seq: u64, monitor: u32, whole: bool) -> ToHub {
    let tile = |x, y, w, h, c| Tile { x, y, w, h, mime: "image/bmp".into(), data: bmp(w, h, c) };
    let tiles = if whole { vec![tile(0, 0, 640, 360, [32, 74, 122])] } else { vec![] }
        .into_iter()
        .chain([tile(40 + (seq as u32 * 16) % 480, 60, 96, 64, [240, 171, 0])])
        .collect();
    ToHub::Frame { seq, monitor, width: 640, height: 360, whole, tiles, capture_us: 5000, encode_us: 3000 }
}

fn signed(key: &str, what: &[u8], signature: &[u8]) -> bool {
    let mut k = [0; 32];
    hex::decode_to_slice(key, &mut k).unwrap();
    let k = ed25519_dalek::VerifyingKey::from_bytes(&k).unwrap();
    k.verify_strict(what, &signature.try_into().unwrap()).is_ok()
}

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (url, file, name, code) = (&a[0], std::path::PathBuf::from(&a[1]), &a[2], a.get(3));
    let mut started: HashMap<String, CancellationToken> = HashMap::new();
    let unlockable = name.starts_with("Unlockable");
    let service = name == "service";
    let account = |n: &str| Account { id: format!("S-1-5-21-{n}"), name: format!("TESTPC\\{n}"), refused: n == "old", ..Account::default() };
    let accounts = if service { ["tester", "bob", "old"].map(account).to_vec() } else { vec![] };
    let mut asked = String::new();
    // As a sign-in screen that Windows is just building.
    let mut dropped = false;
    let mut mood = if unlockable { Mood::Locked } else { Mood::Ready };
    let (mut unlock_key, mut nonce) = (String::new(), vec![]);
    loop {
        let auth = match (std::fs::read_to_string(&file), code) {
            (Ok(t), _) => format!("Bearer {t}"),
            (_, Some(c)) => format!("{PAIR_SCHEME} {c}"),
            _ => std::process::exit(3),
        };
        let mut r = url.as_str().into_client_request().unwrap();
        r.headers_mut().insert("authorization", auth.parse().unwrap());
        let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE));
        let ws = match tokio_tungstenite::connect_async_with_config(r, Some(config), true).await {
            Ok((ws, _)) => ws,
            Err(e) => {
                eprintln!("{e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        let (mut sink, mut stream) = ws.split();
        let (tx, mut out) = mpsc::unbounded_channel();
        let monitors = (0..2)
            .map(|i| Monitor { index: i, name: format!("Display {}", i + 1), x: 1280 * i as i32, y: 0, width: 1280, height: 720, scale: 100, primary: i == 0 })
            .collect();
        let info = Info {
            protocol: PROTOCOL,
            name: name.clone(),
            agent_version: "0.0.1".into(),
            os: "Test".into(),
            arch: "x64".into(),
            user: "tester".into(),
            monitors,
            features: Action::NAMES.iter().copied().chain(["lock"]).map(String::from).collect(),
            hotkey: true,
            unlock: if unlockable { Unlock::Ready } else { Unlock::Off },
            service,
            accounts: accounts.clone(),
            permissions: Permissions { unlock: unlockable, ..Permissions::default() },
            ..Info::default()
        };
        let _ = tx.send(ToHub::Hello { info });
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        let mut watch: Option<u32> = None;
        let (mut seq, mut whole) = (0, false);
        let mut film = tokio::time::interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                Some(m) = out.recv() => if sink.send(Message::Binary(encode(&m).into())).await.is_err() { break },
                _ = tick.tick(), if !service => {
                    started.retain(|_, c| !c.is_cancelled());
                    let status = Status { mood, app: "notepad.exe".into(), title: "Untitled - Notepad".into(), cpu: 12.0, memory_used: 6 << 30, memory_total: 16 << 30, agent_cpu: 0.1, agent_memory: 20 << 20, task: None };
                    let _ = tx.send(ToHub::Status { status });
                }
                _ = film.tick(), if watch.is_some() => {
                    seq += 1;
                    let _ = tx.send(frame(seq, watch.unwrap_or(0), std::mem::take(&mut whole)));
                }
                m = stream.next() => {
                    let b = match m {
                        Some(Ok(Message::Binary(b))) => b,
                        Some(Ok(Message::Close(c))) => { eprintln!("closed: {c:?}"); if c.is_some_and(|c| u16::from(c.code) == 4001) { std::process::exit(4) } break }
                        Some(Ok(_)) => continue,
                        _ => break,
                    };
                    match decode::<ToAgent>(&b).unwrap() {
                        ToAgent::Welcome { computer_id, token, unlock_key: k, .. } => {
                            if let Some(t) = token {
                                std::fs::write(&file, format!("{computer_id}.{t}")).unwrap();
                            }
                            unlock_key = k.unwrap();
                        }
                        ToAgent::SignIn { id, account } => {
                            assert!(service && accounts.iter().any(|a| a.id == account));
                            asked = account;
                            nonce = vec![7; unlock::NONCE];
                            let _ = tx.send(ToHub::Challenge { id, nonce: nonce.clone() });
                        }
                        ToAgent::UnlockProof { id, .. } if service && !dropped => {
                            dropped = true;
                            let _ = tx.send(ToHub::Failed { id, code: "sign_in_not_yet".into(), message: "Not yet.".into() });
                        }
                        ToAgent::UnlockProof { id, signature } if service => {
                            let me = std::fs::read_to_string(&file).unwrap();
                            let what = unlock::text_for(me.split('.').next().unwrap(), &asked, &std::mem::take(&mut nonce));
                            let _ = tx.send(if signed(&unlock_key, &what, &signature) {
                                ToHub::Did { id }
                            } else {
                                ToHub::Failed { id, code: "unlock_failed".into(), message: "Wrong signature.".into() }
                            });
                        }
                        ToAgent::Unlock { id } if mood != Mood::Locked => {
                            let _ = tx.send(ToHub::Failed { id, code: "not_locked".into(), message: "Not locked.".into() });
                        }
                        ToAgent::Unlock { id } => {
                            nonce = {
                                let mut b = vec![0; unlock::NONCE];
                                getrandom::fill(&mut b).unwrap();
                                b
                            };
                            let _ = tx.send(ToHub::Challenge { id, nonce: nonce.clone() });
                        }
                        ToAgent::UnlockProof { id, signature } => {
                            let me = std::fs::read_to_string(&file).unwrap();
                            let _ = tx.send(if !nonce.is_empty() && signed(&unlock_key, &unlock::text(me.split('.').next().unwrap(), &std::mem::take(&mut nonce)), &signature) {
                                mood = Mood::Ready;
                                ToHub::Did { id }
                            } else {
                                ToHub::Failed { id, code: "unlock_failed".into(), message: "Wrong signature.".into() }
                            });
                        }
                        ToAgent::Lock { id } => { mood = Mood::Locked; let _ = tx.send(ToHub::Did { id }); }
                        ToAgent::Execute { id, request, timeout_ms, .. } => {
                            if request.actions.iter().any(|s| matches!(&s.action, Action::OpenApp { name, .. } if name == "drop-connection")) {
                                break;
                            }
                            assert!(!started.contains_key(&id), "{id} was sent twice");
                            let c = CancellationToken::new();
                            started.insert(id.clone(), c.clone());
                            tokio::spawn(work(id, request, timeout_ms, c, tx.clone()));
                        }
                        ToAgent::Cancel { id } => if let Some(c) = started.get(&id) { c.cancel() },
                        ToAgent::Stop => { mood = Mood::Stopped; started.values().for_each(CancellationToken::cancel) }
                        ToAgent::Pause => mood = Mood::Paused,
                        ToAgent::Resume { person } => if person || mood != Mood::Stopped { mood = Mood::Ready },
                        ToAgent::Manual { on } => mood = if on { Mood::Manual } else { Mood::Ready },
                        ToAgent::State { id, look } => { let _ = tx.send(ToHub::Look { id, state: json!({"window": {"title": "Untitled - Notepad"}, "asked": look.include, "elements": ["e1 button \"Save\""]}) }); }
                        ToAgent::Screenshot { id, shot } => {
                            let mut image = picture();
                            if shot.unless.as_deref() == Some("abc") { image.same = true; image.data.clear(); }
                            let _ = tx.send(ToHub::Picture { id, image });
                        }
                        ToAgent::Watch { monitor, .. } => { watch = monitor; whole = true; }
                        ToAgent::Whole => whole = true,
                        ToAgent::Hands { events } => { let _ = tx.send(ToHub::Note { kind: "test_hands".into(), text: serde_json::to_value(events).unwrap_or(Value::Null).to_string() }); }
                        ToAgent::Ping { t } => { let _ = tx.send(ToHub::Pong { t }); }
                        ToAgent::Revoked => { let _ = std::fs::remove_file(&file); std::process::exit(5) }
                        _ => {}
                    }
                    if matches!(mood, Mood::Stopped | Mood::Paused | Mood::Manual | Mood::Ready | Mood::Locked) { tick.reset_after(Duration::from_millis(20)); }
                }
            }
        }
        started.values().for_each(CancellationToken::cancel);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
