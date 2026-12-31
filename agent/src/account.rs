//! Signing in with ChatGPT, so that the chat can use the person's own plan. OpenAI offers this to open programs that run
//! on the person's computer: https://developers.openai.com/siwc/token-sharing-open-source
use crate::ai::{OPENAI, Trouble, agent, json_of, network};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const AUTH: &str = "https://auth.openai.com";
/// Stands for "this program is new here" until OpenAI gives it an id of its own.
const NEW: &str = "dynamic_agent_client";
const USE: &str = "chatgpt.tokens.use.direct";
const SCOPES: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const PATH: &str = "/auth/callback";

/// A signed-in account. It is only stored encrypted.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub client_id: String,
    pub subject: String,
    pub email: String,
    pub id_token: String,
    pub access_token: String,
    pub refresh_token: String,
    /// Seconds since 1970.
    pub expires: u64,
}
impl Account {
    pub fn signed_in(&self) -> bool {
        !self.refresh_token.is_empty()
    }
    pub fn stale(&self) -> bool {
        self.expires < now() + 120
    }
    /// What stays after signing out: OpenAI wants the same id used again.
    pub fn forget(&mut self) {
        *self = Self { client_id: std::mem::take(&mut self.client_id), subject: std::mem::take(&mut self.subject), ..Self::default() };
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}
fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("random numbers");
    b
}
/// Names this installation to OpenAI, without saying anything about the person or the computer.
pub fn host_id() -> String {
    let mut b = random::<16>();
    b[6] = b[6] & 0x0F | 0x40;
    b[8] = b[8] & 0x3F | 0x80;
    let h: String = b.iter().map(|b| format!("{b:02x}")).collect();
    format!("urn:uuid:{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

fn escape(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
fn form(v: &[(&str, &str)]) -> String {
    v.iter().map(|(k, v)| format!("{k}={}", escape(v))).collect::<Vec<_>>().join("&")
}
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        match b[i] {
            b'%' if b.get(i + 1..i + 3).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?'));
                i += 2;
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
fn field(query: &str, k: &str) -> Option<String> {
    query.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0 == k).map(|p| unescape(p.1))
}

fn post(base: &str, path: &str, f: &[(&str, &str)]) -> Result<ureq::http::Response<ureq::Body>, Trouble> {
    agent(Some(Duration::from_secs(30)))
        .post(format!("{base}{path}"))
        .header("content-type", "application/x-www-form-urlencoded")
        .send(form(f))
        .map_err(network)
}

/// Signs in with the browser. `open` shows the page and `go` says whether the person still wants it.
/// `page` is what the browser shows at the end: whether it worked, as HTML.
pub fn sign_in(host: &str, old: &Account, open: &dyn Fn(&str), go: &dyn Fn() -> bool, page: &dyn Fn(bool) -> String) -> Result<Account, Trouble> {
    sign_in_at(AUTH, host, old, open, go, page)
}
fn sign_in_at(auth: &str, host: &str, old: &Account, open: &dyn Fn(&str), go: &dyn Fn() -> bool, page: &dyn Fn(bool) -> String) -> Result<Account, Trouble> {
    let other = |m: &str| Trouble::Other(m.into());
    // Only this computer can reach it, and only until the browser came back.
    let l = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| Trouble::Other(format!("The sign-in could not start: {e}")))?;
    let port = l.local_addr().map_err(|e| Trouble::Other(e.to_string()))?.port();
    l.set_nonblocking(true).map_err(|e| Trouble::Other(e.to_string()))?;
    let back = format!("http://127.0.0.1:{port}{PATH}");
    let text = |b: [u8; 32]| URL_SAFE_NO_PAD.encode(b);
    let (state, nonce, verifier) = (text(random()), text(random()), text(random()));
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
    let first = old.client_id.is_empty();
    let mut q = vec![
        ("client_id", if first { NEW } else { &old.client_id }),
        ("ext_agent_host_id", host),
        ("response_type", "code"),
        ("redirect_uri", &back),
        ("scope", SCOPES),
        ("resource", OPENAI),
        ("state", &state),
        ("nonce", &nonce),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
    ];
    if first {
        q.push(("agent_name_hint", "HK Computer Use Agent"));
    }
    open(&format!("{auth}/api/accounts/authorize?{}", form(&q)));

    let end = std::time::Instant::now() + Duration::from_secs(600);
    let query = loop {
        if !go() {
            return Err(Trouble::Stopped);
        }
        if std::time::Instant::now() > end {
            return Err(other("Nobody signed in within ten minutes."));
        }
        let Ok((s, _)) = l.accept() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let _ = s.set_nonblocking(false);
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        let mut r = BufReader::new(s);
        let _ = (&mut r).take(16 << 10).read_line(&mut line);
        // The rest of the question is read too, or the browser may not see the answer.
        let mut rest = String::new();
        while (&mut r).take(16 << 10).read_line(&mut rest).is_ok_and(|n| n > 2) {
            rest.clear();
        }
        let target = line.split(' ').nth(1).unwrap_or_default();
        let found = target.strip_prefix(PATH).and_then(|t| t.strip_prefix('?')).filter(|q| field(q, "state").as_deref() == Some(&state)).map(String::from);
        let ok = found.as_ref().is_some_and(|q| field(q, "code").is_some());
        let (status, body) = if found.is_some() { ("200 OK", page(ok)) } else { ("404 Not Found", String::new()) };
        let _ = write!(
            r.get_mut(),
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        if let Some(q) = found {
            break q;
        }
    };
    let Some(code) = field(&query, "code") else {
        return Err(other("The sign-in was not allowed in the browser."));
    };
    let client = match (field(&query, "client_id"), first) {
        (Some(c), true) if !c.is_empty() && c != NEW => c,
        (Some(c), false) if c != old.client_id => return Err(other("OpenAI answered for another program. Try again.")),
        (_, false) => old.client_id.clone(),
        _ => return Err(other("OpenAI did not finish registering this program. Try again.")),
    };
    let f = [
        ("grant_type", "authorization_code"),
        ("client_id", &client),
        ("code", &code),
        ("code_verifier", &verifier),
        ("redirect_uri", &back),
        ("resource", OPENAI),
    ];
    let v = json_of(post(auth, "/api/accounts/oauth/token", &f)?)?;
    let mut a = Account { client_id: client, ..Account::default() };
    take(&mut a, &v)?;
    // It came straight from OpenAI over an encrypted connection, which stands for its signature (OpenID Connect Core 3.1.3.7).
    let c = claims(&a.id_token).ok_or_else(|| other("OpenAI sent a sign-in that cannot be read."))?;
    let for_us = c["aud"] == *a.client_id || c["aud"].as_array().is_some_and(|l| l.iter().any(|x| x == a.client_id.as_str()));
    if c["iss"] != AUTH || !for_us || c["nonce"] != *nonce || c["exp"].as_u64().is_none_or(|e| e + 60 < now()) {
        return Err(other("The sign-in from OpenAI does not fit this request. Try again."));
    }
    a.subject = c["sub"].as_str().unwrap_or_default().into();
    a.email = c["email"].as_str().unwrap_or_default().into();
    let scopes = v["scope"].as_str().map(String::from).or(field(&query, "scope")).unwrap_or_default();
    if !scopes.split_whitespace().any(|s| s == USE) {
        return Err(other("You signed in, but did not allow the use of your ChatGPT plan. Sign in again and allow it, or use an API key."));
    }
    if !a.signed_in() {
        return Err(other("OpenAI did not allow this program to stay signed in."));
    }
    Ok(a)
}
fn take(a: &mut Account, v: &Value) -> Result<(), Trouble> {
    let t = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
    a.access_token = t("access_token").ok_or(Trouble::Other("OpenAI sent no access.".into()))?;
    a.refresh_token = t("refresh_token").unwrap_or(std::mem::take(&mut a.refresh_token));
    a.id_token = t("id_token").unwrap_or(std::mem::take(&mut a.id_token));
    a.expires = now() + v["expires_in"].as_u64().unwrap_or(3600);
    Ok(())
}
fn claims(token: &str) -> Option<Value> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?.trim_end_matches('=')).ok()?).ok()
}

/// Gets new access. Each answer replaces the token that asked for it, so the result has to be stored at once.
pub fn renew(a: &Account) -> Result<Account, Trouble> {
    renew_at(AUTH, a)
}
fn renew_at(auth: &str, a: &Account) -> Result<Account, Trouble> {
    let f = [("grant_type", "refresh_token"), ("client_id", &*a.client_id), ("refresh_token", &a.refresh_token), ("resource", OPENAI)];
    let r = post(auth, "/api/accounts/oauth/token", &f)?;
    let status = r.status().as_u16();
    let v = json_of(r).map_err(|e| match e {
        // Only a clear no ends the sign-in. A problem of the network does not.
        Trouble::Other(m) | Trouble::Refused(m) if matches!(status, 400 | 401) => Trouble::Refused(format!("Sign in with ChatGPT again. {m}")),
        e => e,
    })?;
    let mut n = a.clone();
    take(&mut n, &v)?;
    Ok(n)
}
/// Tells OpenAI that the sign-in is over. False when it could not be told.
pub fn sign_out(a: &Account) -> bool {
    let place = || -> Option<String> {
        let v = json_of(agent(Some(Duration::from_secs(15))).get(format!("{AUTH}/.well-known/openid-configuration")).call().ok()?).ok()?;
        v["revocation_endpoint"].as_str().filter(|u| u.starts_with("https://auth.openai.com/")).map(String::from)
    };
    let f = [("token", &*a.refresh_token), ("token_type_hint", "refresh_token"), ("client_id", &a.client_id)];
    place().is_some_and(|u| post(&u, "", &f).is_ok_and(|r| r.status().is_success()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::tests::server;
    use serde_json::json;
    use std::{net::TcpStream, sync::Mutex};

    fn token(c: &Value) -> String {
        format!("x.{}.y", URL_SAFE_NO_PAD.encode(c.to_string()))
    }
    /// What a browser does: comes back with a code. The nonce goes into the token, as OpenAI does it.
    fn try_it(old: &Account, change: impl Fn(&mut Value), answer: &'static str, scope: &str) -> (Result<Account, Trouble>, String, String) {
        let url = Mutex::new(String::new());
        let page = Mutex::new(String::new());
        // The nonce is only known when the page opens, so the token is made then.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let sent = std::sync::Arc::new(Mutex::new(String::new()));
        let (s2, scope) = (sent.clone(), scope.to_string());
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        std::thread::spawn(move || {
            let Ok(c) = rx.recv() else { return };
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s);
            let mut n = 0;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    n = v.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
            }
            let mut b = vec![0; n];
            r.read_exact(&mut b).unwrap();
            *s2.lock().unwrap() = String::from_utf8(b).unwrap();
            let t = json!({"access_token": "at", "refresh_token": "rt", "id_token": token(&c), "expires_in": 3600, "scope": scope}).to_string();
            write!(r.get_mut(), "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{t}", t.len()).unwrap();
        });
        let open = |u: &str| {
            *url.lock().unwrap() = u.into();
            let q = u.split_once('?').unwrap().1;
            let (back, state) = (field(q, "redirect_uri").unwrap(), field(q, "state").unwrap());
            let mut c = json!({"iss": AUTH, "aud": "oaiapp_1", "sub": "u1", "email": "a@b.example", "nonce": field(q, "nonce"), "exp": now() + 600});
            change(&mut c);
            let _ = tx.send(c);
            let at = back.strip_prefix("http://").unwrap().split_once('/').unwrap().0.to_string();
            std::thread::spawn(move || {
                // Somebody else's question is not an answer.
                for q in ["code=evil&state=wrong".to_string(), format!("{answer}&state={state}")] {
                    let mut s = TcpStream::connect(&at).unwrap();
                    write!(s, "GET {PATH}?{q} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                    let _ = s.read_to_string(&mut String::new());
                }
            });
        };
        let r = sign_in_at(&base, &host_id(), old, &open, &|| true, &|ok| {
            *page.lock().unwrap() = ok.to_string();
            String::new()
        });
        (r, url.into_inner().unwrap(), sent.lock().unwrap().clone())
    }

    #[test]
    fn signing_in() {
        let (r, url, sent) = try_it(&Account::default(), |_| {}, "code=c%2F1&client_id=oaiapp_1", SCOPES);
        let a = r.unwrap();
        assert_eq!((a.client_id.as_str(), a.email.as_str(), a.access_token.as_str()), ("oaiapp_1", "a@b.example", "at"));
        assert!(a.signed_in() && !a.stale());
        let q = url.split_once('?').unwrap().1;
        assert_eq!((field(q, "client_id").unwrap(), field(q, "scope").unwrap()), (NEW.into(), SCOPES.into()));
        assert_eq!((field(&sent, "code").unwrap(), field(&sent, "client_id").unwrap()), ("c/1".into(), "oaiapp_1".into()));
        assert_eq!(URL_SAFE_NO_PAD.encode(Sha256::digest(field(&sent, "code_verifier").unwrap())), field(q, "code_challenge").unwrap());
        // The second time with the id from the first one.
        let mut old = a;
        old.forget();
        assert!(!old.signed_in());
        let (r, url, _) = try_it(&old, |_| {}, "code=c", SCOPES);
        assert_eq!(r.unwrap().client_id, "oaiapp_1");
        assert!(url.contains("client_id=oaiapp_1") && !url.contains("agent_name_hint"));
    }
    #[test]
    fn answers_that_do_not_fit() {
        let new = Account::default();
        let ok = "code=c&client_id=oaiapp_1";
        assert!(try_it(&new, |c| c["nonce"] = json!("x"), ok, SCOPES).0.is_err());
        assert!(try_it(&new, |c| c["aud"] = json!("x"), ok, SCOPES).0.is_err());
        assert!(try_it(&new, |c| c["iss"] = json!("x"), ok, SCOPES).0.is_err());
        assert!(try_it(&new, |c| c["exp"] = json!(1), ok, SCOPES).0.is_err());
        assert!(try_it(&new, |_| {}, ok, "openid").0.unwrap_err().to_string().contains("did not allow"));
        assert!(try_it(&new, |_| {}, "code=c", SCOPES).0.is_err());
        assert!(try_it(&new, |_| {}, "error=access_denied", SCOPES).0.unwrap_err().to_string().contains("not allowed"));
        assert!(try_it(&Account { client_id: "other".into(), ..new }, |_| {}, ok, SCOPES).0.is_err());
    }
    #[test]
    fn renewing() {
        let a = Account { client_id: "c".into(), refresh_token: "r1".into(), email: "e".into(), ..Account::default() };
        assert!(a.stale());
        let (base, asked) = server(vec![
            (200, json!({"access_token": "a2", "refresh_token": "r2", "expires_in": 3600}).to_string()),
            (400, json!({"error": "invalid_grant"}).to_string()),
            (503, String::new()),
        ]);
        let n = renew_at(&base, &a).unwrap();
        assert_eq!((n.access_token.as_str(), n.refresh_token.as_str(), n.email.as_str()), ("a2", "r2", "e"));
        assert!(asked.lock().unwrap()[0].contains("grant_type=refresh_token&client_id=c&refresh_token=r1"));
        assert!(matches!(renew_at(&base, &a), Err(Trouble::Refused(_))));
        assert!(matches!(renew_at(&base, &a), Err(Trouble::Busy(_))));
        let h = host_id();
        assert!(h.len() == 45 && h.as_bytes()[23] == b'4', "{h}");
    }
}
