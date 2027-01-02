//! Stands in front of vcsim, VMware's simulator of a host, and adds what the simulator does not have: the export of
//! machines, and their screens.
use axum::{
    body::Body,
    extract::{
        FromRequestParts, Request,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::IntoResponse,
};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const TICKET: &str = "52ab90-stand-in";

#[derive(Default, Clone)]
pub struct Screen {
    /// What arrived from the person at the screen.
    pub said: Arc<Mutex<Vec<String>>>,
    /// Tickets that were given out and not used yet.
    pub tickets: Arc<Mutex<u32>>,
    /// Passes everything on to this VNC server instead of drawing something itself.
    pub vnc: Option<SocketAddr>,
}
impl Screen {
    fn say(&self, s: String) {
        self.said.lock().unwrap().push(s);
    }
    async fn serve(self, mut ws: WebSocket) {
        if let Some(a) = self.vnc {
            let mut tcp = tokio::net::TcpStream::connect(a).await.unwrap();
            let mut buf = vec![0; 1 << 16];
            loop {
                tokio::select! {
                    n = tcp.read(&mut buf) => match n {
                        Ok(n) if n > 0 => if ws.send(Message::Binary(buf[..n].to_vec().into())).await.is_err() { return },
                        _ => return,
                    },
                    m = ws.recv() => match m {
                        Some(Ok(Message::Binary(b))) => if tcp.write_all(&b).await.is_err() { return },
                        Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                        _ => return,
                    },
                }
            }
        }
        let _ = self.draw(&mut ws).await;
        self.say("closed".into());
    }
    /// A small VNC server: a screen of 320 x 200 in one colour, which changes with every key.
    async fn draw(&self, ws: &mut WebSocket) -> Option<()> {
        async fn put(ws: &mut WebSocket, b: Vec<u8>) -> Option<()> {
            ws.send(Message::Binary(b.into())).await.ok()
        }
        let mut have: Vec<u8> = vec![];
        async fn take(ws: &mut WebSocket, have: &mut Vec<u8>, n: usize) -> Option<Vec<u8>> {
            while have.len() < n {
                match ws.recv().await? {
                    Ok(Message::Binary(b)) => have.extend_from_slice(&b),
                    Ok(Message::Ping(_) | Message::Pong(_)) => {}
                    _ => return None,
                }
            }
            Some(have.drain(..n).collect())
        }
        const SIZE: (u16, u16) = (320, 200);
        put(ws, b"RFB 003.008\n".to_vec()).await?;
        take(ws, &mut have, 12).await?;
        put(ws, vec![1, 1]).await?;
        take(ws, &mut have, 1).await?;
        put(ws, vec![0; 4]).await?;
        take(ws, &mut have, 1).await?;
        let mut init = [SIZE.0.to_be_bytes(), SIZE.1.to_be_bytes()].concat();
        init.extend([32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0]);
        init.extend([0, 0, 0, 4]);
        init.extend(b"test");
        put(ws, init).await?;
        let (mut keys, mut drawn, mut asked) = (0u8, None, false);
        loop {
            match take(ws, &mut have, 1).await?[0] {
                0 => drop(take(ws, &mut have, 19).await?),
                2 => {
                    let n = take(ws, &mut have, 3).await?;
                    take(ws, &mut have, 4 * usize::from(u16::from_be_bytes([n[1], n[2]]))).await?;
                }
                3 => {
                    let r = take(ws, &mut have, 9).await?;
                    if r[0] == 0 {
                        drawn = None;
                    }
                    asked = true;
                }
                4 => {
                    let k = take(ws, &mut have, 7).await?;
                    self.say(format!("key {} {:x}", k[0], u32::from_be_bytes([k[3], k[4], k[5], k[6]])));
                    keys = keys.wrapping_add(k[0]);
                }
                5 => {
                    let p = take(ws, &mut have, 5).await?;
                    self.say(format!("mouse {} {} {}", p[0], u16::from_be_bytes([p[1], p[2]]), u16::from_be_bytes([p[3], p[4]])));
                }
                6 => {
                    let n = take(ws, &mut have, 7).await?;
                    take(ws, &mut have, u32::from_be_bytes([n[3], n[4], n[5], n[6]]) as usize).await?;
                }
                _ => return None,
            }
            if asked && drawn != Some(keys) {
                let mut u = vec![0, 0, 0, 1, 0, 0, 0, 0];
                u.extend([SIZE.0.to_be_bytes(), SIZE.1.to_be_bytes()].concat());
                u.extend([0; 4]);
                u.extend([40, 90, 200u8.wrapping_sub(keys.wrapping_mul(40)), 0].repeat(usize::from(SIZE.0) * usize::from(SIZE.1)));
                put(ws, u).await?;
                (drawn, asked) = (Some(keys), false);
            }
        }
    }
}

/// Listens on `port` with a certificate that nobody signed, in front of the simulator on port `behind`.
pub async fn start(port: u16, behind: u16, disks: usize, screen: Screen) {
    hkmcp_hub::net::tls::install_crypto();
    let k = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let tls = axum_server::tls_rustls::RustlsConfig::from_der(vec![k.cert.der().to_vec()], k.signing_key.serialize_der()).await.unwrap();
    let http = reqwest::Client::builder().no_proxy().tls_danger_accept_invalid_certs(true).build().unwrap();
    let app = axum::Router::new().fallback(move |r: Request| {
        let (http, screen) = (http.clone(), screen.clone());
        async move {
            let soap = |body: String| ([("content-type", "text/xml")], format!(r#"<?xml version="1.0"?><soapenv:Envelope xmlns:soapenv="http://schemas.xmlsoap.org/soap/envelope/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema"><soapenv:Body>{body}</soapenv:Body></soapenv:Envelope>"#)).into_response();
            let (mut head, body) = r.into_parts();
            if let Some(n) = head.uri.path().strip_prefix("/fake/disk") {
                return exported(n.parse().unwrap()).into_response();
            }
            if let Some(t) = head.uri.path().strip_prefix("/ticket/") {
                // A ticket counts once, and without the right subprotocol the host does not answer.
                let good = t == TICKET && std::mem::take(&mut *screen.tickets.lock().unwrap()) > 0 && head.headers.get("sec-websocket-protocol").is_some_and(|p| p == "binary");
                return match WebSocketUpgrade::from_request_parts(&mut head, &()).await {
                    Ok(up) if good => up.protocols(["binary"]).on_upgrade(move |s| screen.serve(s)),
                    _ => axum::http::StatusCode::FORBIDDEN.into_response(),
                };
            }
            let body = axum::body::to_bytes(body, usize::MAX).await.unwrap_or_default();
            if head.uri.path() == "/sdk" {
                let t = String::from_utf8_lossy(&body);
                if t.contains("<AcquireTicket") && t.contains("<ticketType>webmks</ticketType>") {
                    *screen.tickets.lock().unwrap() += 1;
                    // The address is wrong on purpose: the hub must stay with the one that was entered.
                    return soap(format!(r#"<AcquireTicketResponse xmlns="urn:vim25"><returnval><ticket>{TICKET}</ticket><cfgFile>/vmfs/volumes/x/x.vmx</cfgFile><host>192.0.2.1</host><port>902</port><sslThumbprint>00:11</sslThumbprint></returnval></AcquireTicketResponse>"#));
                }
                if t.contains("<ExportVm") {
                    return soap(r#"<ExportVmResponse xmlns="urn:vim25"><returnval type="HttpNfcLease">fake</returnval></ExportVmResponse>"#.into());
                }
                if t.contains(">fake<") && t.contains("<RetrieveProperties") {
                    let urls: String = (0..disks).map(|i| format!("<deviceUrl><key>/vm/disk{i}</key><importKey></importKey><url>https://*/fake/disk{i}</url><disk>true</disk><targetId>disk-{i}.vmdk</targetId></deviceUrl>")).collect();
                    return soap(format!(r#"<RetrievePropertiesExResponse xmlns="urn:vim25"><returnval><objects><obj type="HttpNfcLease">fake</obj><propSet><name>state</name><val xsi:type="HttpNfcLeaseState">ready</val></propSet><propSet><name>info</name><val xsi:type="HttpNfcLeaseInfo"><lease type="HttpNfcLease">fake</lease><entity type="VirtualMachine">vm-1</entity>{urls}<leaseTimeout>300</leaseTimeout></val></propSet></objects></returnval></RetrievePropertiesExResponse>"#));
                }
                if t.contains(">fake<") {
                    return soap("<OkResponse/>".into());
                }
            }
            let mut q = http.request(head.method, format!("https://127.0.0.1:{behind}{}", head.uri)).body(body);
            for k in ["cookie", "content-type", "soapaction"] {
                if let Some(v) = head.headers.get(k) {
                    q = q.header(k, v);
                }
            }
            let a = q.send().await.unwrap();
            let mut out = axum::http::Response::builder().status(a.status());
            for k in ["set-cookie", "content-type"] {
                for v in a.headers().get_all(k) {
                    out = out.header(k, v);
                }
            }
            out.body(Body::from(a.bytes().await.unwrap())).unwrap()
        }
    });
    tokio::spawn(async move { axum_server::bind_rustls(SocketAddr::from(([127, 0, 0, 1], port)), tls).serve(app.into_make_service()).await.unwrap() });
    while tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err() {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
/// The first disk needs two pieces.
pub fn exported(i: usize) -> Vec<u8> {
    vec![i as u8 + 1; if i == 0 { 70 << 20 } else { 1000 }]
}
