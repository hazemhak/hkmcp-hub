//! What the dashboard's page does with Remote Desktop: it opens the socket, draws the pictures and sends keys.
#![allow(dead_code)]
use super::common::User;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub struct Desk {
    s: Socket,
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
    /// Which pixels have come at all.
    pub drawn: Vec<bool>,
    pub pictures: usize,
    pub bytes: usize,
    pub photos: usize,
    pub sound: usize,
    pub clips: Vec<String>,
    pub pointers: usize,
    pub over: Value,
}

impl Desk {
    pub async fn open(u: &User, cookie: &str, id: &str, csrf: &str, more: Value) -> Self {
        let mut r = format!("{}/api/v1/native/targets/{id}/desktop/socket", u.base.replace("http", "ws")).into_client_request().unwrap();
        r.headers_mut().insert("cookie", cookie.parse().unwrap());
        let mut s = tokio_tungstenite::connect_async(r).await.unwrap().0;
        let mut first = json!({"csrf": csrf, "width": 1024, "height": 768, "scale": 100});
        first.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
        s.send(Message::text(first.to_string())).await.unwrap();
        Self { s, width: 0, height: 0, rgb: vec![], drawn: vec![], pictures: 0, bytes: 0, photos: 0, sound: 0, clips: vec![], pointers: 0, over: Value::Null }
    }
    pub async fn send(&mut self, hands: Value) {
        self.s.send(Message::text(hands.to_string())).await.unwrap();
    }
    pub async fn press(&mut self, codes: &[&str]) {
        let down = codes.iter().map(|c| json!({"k": "key", "code": c, "down": true}));
        let up = codes.iter().rev().map(|c| json!({"k": "key", "code": c, "down": false}));
        self.send(down.chain(up).collect()).await;
    }
    /// Reads until something is true, and says whether it became true.
    pub async fn until(&mut self, secs: u64, mut done: impl FnMut(&Self) -> bool) -> bool {
        let end = tokio::time::Instant::now() + Duration::from_secs(secs);
        while !done(self) {
            match tokio::time::timeout_at(end, self.s.next()).await {
                Ok(Some(Ok(Message::Binary(b)))) => self.draw(&b).await,
                Ok(Some(Ok(Message::Text(t)))) => {
                    let v: Value = serde_json::from_str(&t).unwrap();
                    if v["over"].is_object() {
                        self.over = v["over"].clone();
                    } else if let Some(c) = v["clip"].as_str() {
                        self.clips.push(c.into());
                    } else if v["pointer"].is_object() {
                        self.pointers += 1;
                    }
                }
                Ok(Some(Ok(_))) => {}
                Ok(Some(Err(_)) | None) | Err(_) => return done(self),
            }
        }
        true
    }
    async fn draw(&mut self, b: &[u8]) {
        if b[0] == 2 {
            self.sound += b.len() - 1;
            return;
        }
        let n = |at: usize| u16::from_le_bytes([b[at], b[at + 1]]) as usize;
        let (w, h) = (n(5), n(7));
        if (w, h) != (self.width, self.height) {
            (self.width, self.height) = (w, h);
            self.rgb = vec![0; w * h * 3];
            self.drawn = vec![false; w * h];
        }
        let mut at = 11;
        for _ in 0..n(9) {
            let (x, y, pw, ph, format) = (n(at), n(at + 2), n(at + 4), n(at + 6), b[at + 8]);
            let len = u32::from_le_bytes(b[at + 9..at + 13].try_into().unwrap()) as usize;
            let data = &b[at + 13..at + 13 + len];
            at += 13 + len;
            assert!(x + pw <= w && y + ph <= h, "outside the screen");
            for r in y..y + ph {
                self.drawn[r * w + x..r * w + x + pw].fill(true);
            }
            let mut p;
            if format == 0 {
                let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(data)).unwrap();
                assert_eq!(d.dimensions(), (pw as u32, ph as u32));
                p = vec![0; d.output_buffer_size().unwrap()];
                d.read_image(&mut p).unwrap();
            } else {
                let mut d = jpeg_decoder::Decoder::new(data);
                p = d.decode().unwrap();
                let i = d.info().unwrap();
                assert_eq!((i.width as usize, i.height as usize), (pw, ph));
                self.photos += 1;
            }
            for r in 0..ph {
                self.rgb[((y + r) * w + x) * 3..][..pw * 3].copy_from_slice(&p[r * pw * 3..][..pw * 3]);
            }
        }
        assert_eq!(at, b.len());
        self.pictures += 1;
        self.bytes += b.len();
        let seq = u32::from_le_bytes(b[1..5].try_into().unwrap());
        self.send(json!([{"k": "shown", "seq": seq}])).await;
    }
    pub fn whole(&self) -> bool {
        !self.drawn.is_empty() && self.drawn.iter().all(|d| *d)
    }
    /// How much of the screen has one colour, give or take a little.
    pub fn share(&self, c: [u8; 3]) -> f64 {
        let n = self.rgb.as_chunks::<3>().0.iter().filter(|p| p.iter().zip(c).all(|(a, b)| a.abs_diff(b) < 12)).count();
        n as f64 / (self.width * self.height).max(1) as f64
    }
    /// Shows the screen to a person, when asked to with `HKMCP_TEST_PICTURES`: half its size, as a line of base64 in the output.
    pub fn keep(&self, name: &str) {
        use base64::{Engine, engine::general_purpose::STANDARD};
        if std::env::var_os("HKMCP_TEST_PICTURES").is_none() || self.width == 0 {
            return;
        }
        let (w, h) = (self.width / 2, self.height / 2);
        let small: Vec<u8> = (0..w * h * 3)
            .map(|i| {
                let (x, y, c) = (i / 3 % w, i / 3 / w, i % 3);
                let at = |dx: usize, dy: usize| u32::from(self.rgb[((y * 2 + dy) * self.width + x * 2 + dx) * 3 + c]);
                ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) / 4) as u8
            })
            .collect();
        let mut out = vec![];
        jpeg_encoder::Encoder::new(&mut out, 60).encode(&small, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).unwrap();
        println!("PICTURE {name} {}", STANDARD.encode(out));
    }
    pub async fn close(mut self) {
        let _ = self.s.close(None).await;
    }
}

/// Signs in once more to get the cookie, which the other client keeps for itself.
pub async fn session(u: &User, password: &str) -> (String, String) {
    let r =
        reqwest::Client::new().post(format!("{}/api/v1/auth/login", u.base)).json(&json!({"username": "admin", "password": password})).send().await.unwrap();
    let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let v: Value = r.json().await.unwrap();
    (cookie, v["csrf"].as_str().unwrap().into())
}
