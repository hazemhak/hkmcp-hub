//! Talks to AI models for the chat on this computer. Two ways of speaking cover all of them: OpenAI's Responses, for an
//! API key and for a ChatGPT plan, and Chat Completions, which Gemini and most other providers and local servers know.
//! Nothing here needs Windows, so its tests run everywhere.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read},
    sync::mpsc,
    time::Duration,
};

pub const OPENAI: &str = "https://api.openai.com/v1";
const GEMINI: &str = "https://generativelanguage.googleapis.com/v1beta/openai";
pub const GEMINI_NATIVE: &str = "https://generativelanguage.googleapis.com/v1beta";
/// An answer without a sign of life for this long is over.
const SILENCE: Duration = Duration::from_secs(180);
/// Pictures are large, and only the last ones show how things are now.
const PICTURES: usize = 2;
/// Letters of a conversation that are sent. Older messages are left out then.
const LONGEST: usize = 400_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The person's ChatGPT plan, after signing in.
    #[default]
    Chatgpt,
    Openai,
    Gemini,
    /// Any server that speaks like OpenAI's Chat Completions.
    Custom,
}
impl Kind {
    pub const ALL: [Self; 4] = [Self::Chatgpt, Self::Openai, Self::Gemini, Self::Custom];
    /// Used until a person picks another one. A plan and an own server only have what their lists say.
    pub fn model(self) -> &'static str {
        match self {
            Self::Openai => "gpt-6.2-sol",
            Self::Gemini => "gemini-3.8-flash",
            Self::Chatgpt | Self::Custom => "",
        }
    }
    fn responses(self) -> bool {
        matches!(self, Self::Chatgpt | Self::Openai)
    }
}

/// Everything that a request needs.
#[derive(Clone, PartialEq)]
pub struct Setup {
    pub kind: Kind,
    pub base: String,
    pub key: String,
    pub model: String,
}
impl Setup {
    pub fn new(kind: Kind, address: &str, key: &str, model: &str) -> Result<Self, Trouble> {
        let base = match kind {
            Kind::Chatgpt | Kind::Openai => OPENAI.into(),
            Kind::Gemini => GEMINI.into(),
            Kind::Custom => address_of(address)?,
        };
        let model = if model.trim().is_empty() { kind.model() } else { model.trim() };
        Ok(Self { kind, base, key: key.trim().into(), model: model.into() })
    }
}

/// Why there is no answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// The key or the sign-in was not accepted.
    Refused(String),
    /// The plan or the key has nothing left for now.
    Limit(String),
    /// Trying again may help.
    Busy(String),
    Other(String),
    Stopped,
}
impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(m) | Self::Limit(m) | Self::Busy(m) | Self::Other(m) => f.write_str(m),
            Self::Stopped => f.write_str("Stopped."),
        }
    }
}

/// The address of an own server. A key or a picture of the screen does not go over the internet without encryption.
pub fn address_of(a: &str) -> Result<String, Trouble> {
    let bad = |m: &str| Err(Trouble::Other(m.into()));
    let a = a.trim().trim_end_matches('/');
    let a = a.strip_suffix("/chat/completions").unwrap_or(a);
    let full = if a.contains("://") { a.to_string() } else { format!("https://{a}") };
    let Ok(u) = full.parse::<ureq::http::Uri>() else { return bad("The address must look like https://api.example.com/v1") };
    let Some(host) = u.host().filter(|h| !h.is_empty()) else { return bad("The address must look like https://api.example.com/v1") };
    if u.authority().is_some_and(|a| a.as_str().contains('@')) || u.query().is_some() {
        return bad("Write the address without a key or a question mark. The key has a field of its own.");
    }
    match u.scheme_str() {
        Some("https") => {}
        Some("http") if near(host) => {}
        Some("http") => return bad("Outside your own network the address must begin with https://"),
        _ => return bad("The address must begin with https://"),
    }
    Ok(full)
}
/// This computer or one in the same network.
fn near(host: &str) -> bool {
    let h = host.trim_matches(['[', ']']);
    match h.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(i)) => i.is_loopback() || i.is_private() || i.is_link_local(),
        Ok(std::net::IpAddr::V6(i)) => i.is_loopback() || i.is_unique_local() || i.is_unicast_link_local(),
        Err(_) => !h.contains('.') || h.ends_with(".local") || h.ends_with(".lan") || h.ends_with(".home.arpa"),
    }
}

// ---- the conversation ----

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub args: String,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Turn {
    Person(String),
    /// As the provider wrote it, because some parts only mean something to it and have to come back unchanged.
    Model(Vec<Value>),
    Result {
        id: String,
        text: String,
        jpeg: Option<String>,
    },
}
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub text: String,
    pub calls: Vec<Call>,
    pub raw: Vec<Value>,
}
/// A function that the model may call.
pub struct Tool {
    pub name: &'static str,
    pub help: String,
    pub schema: Value,
}

/// Where to begin so that the conversation is not too long. It always begins with something a person said.
fn begin(all: &[Turn]) -> usize {
    let mut left = LONGEST;
    let mut from = all.iter().rposition(|t| matches!(t, Turn::Person(_))).unwrap_or(0);
    for (i, t) in all.iter().enumerate().rev() {
        let n = match t {
            Turn::Person(s) => s.len(),
            Turn::Model(v) => v.iter().map(|v| v.to_string().len()).sum(),
            Turn::Result { text, .. } => text.len(),
        };
        if n > left {
            break;
        }
        left -= n;
        if matches!(t, Turn::Person(_)) {
            from = from.min(i);
        }
    }
    from
}
/// The first turn whose picture is still sent.
fn seen(all: &[Turn]) -> usize {
    all.iter().enumerate().rev().filter(|(_, t)| matches!(t, Turn::Result { jpeg: Some(_), .. })).nth(PICTURES - 1).map_or(0, |x| x.0)
}

pub fn body(s: &Setup, system: &str, all: &[Turn], tools: &[Tool]) -> Value {
    let (from, pictures) = (begin(all), seen(all));
    let turns = || all.iter().enumerate().skip(from).map(move |(i, t)| (i >= pictures, t));
    let url = |j: &str| format!("data:image/jpeg;base64,{j}");
    const GONE: &str = "\n(The picture is not shown any more, because there are newer ones.)";
    if s.kind.responses() {
        let mut input = vec![];
        for (shown, t) in turns() {
            match t {
                Turn::Person(p) => input.push(json!({"role": "user", "content": p})),
                Turn::Model(v) => input.extend(v.iter().cloned()),
                Turn::Result { id, text, jpeg } => {
                    let output = match jpeg {
                        Some(j) if shown => json!([{"type": "input_text", "text": text}, {"type": "input_image", "image_url": url(j), "detail": "high"}]),
                        Some(_) => json!(format!("{text}{GONE}")),
                        None => json!(text),
                    };
                    input.push(json!({"type": "function_call_output", "call_id": id, "output": output}));
                }
            }
        }
        let f: Vec<Value> =
            tools.iter().map(|t| json!({"type": "function", "name": t.name, "description": t.help, "parameters": t.schema, "strict": false})).collect();
        // A ChatGPT plan only takes tools in a group.
        let f = if s.kind == Kind::Chatgpt && !f.is_empty() {
            json!([{"type": "namespace", "name": "windows", "description": "Look at this Windows computer and control it.", "tools": f}])
        } else {
            json!(f)
        };
        return json!({"model": s.model, "instructions": system, "input": input, "tools": f, "store": false, "stream": true, "include": ["reasoning.encrypted_content"]});
    }
    let mut m = vec![json!({"role": "system", "content": system})];
    // A result can only be text here, and all results come right after the calls. So pictures follow in a message of their own.
    let mut late: Vec<Value> = vec![];
    let show = |m: &mut Vec<Value>, late: &mut Vec<Value>| {
        if !late.is_empty() {
            late.insert(0, json!({"type": "text", "text": "The picture from the computer:"}));
            m.push(json!({"role": "user", "content": std::mem::take(late)}));
        }
    };
    for (shown, t) in turns() {
        match t {
            Turn::Result { id, text, jpeg } => {
                let gone = jpeg.is_some() && !shown;
                m.push(json!({"role": "tool", "tool_call_id": id, "content": if gone { format!("{text}{GONE}") } else { text.clone() }}));
                if let Some(j) = jpeg.as_ref().filter(|_| shown) {
                    late.push(json!({"type": "image_url", "image_url": {"url": url(j)}}));
                }
            }
            t => {
                show(&mut m, &mut late);
                match t {
                    Turn::Person(p) => m.push(json!({"role": "user", "content": p})),
                    Turn::Model(v) => m.extend(v.iter().cloned()),
                    Turn::Result { .. } => {}
                }
            }
        }
    }
    show(&mut m, &mut late);
    let mut b = json!({"model": s.model, "messages": m, "stream": true});
    if !tools.is_empty() {
        b["tools"] = tools.iter().map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.help, "parameters": t.schema}})).collect();
    }
    b
}

// ---- the way there ----

pub fn agent(whole: Option<Duration>) -> ureq::Agent {
    let c = ureq::Agent::config_builder()
        .http_status_as_error(false)
        // A key is only for the address it was entered for.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(whole)
        .user_agent(concat!("HKCUA/", env!("CARGO_PKG_VERSION")));
    #[cfg(windows)]
    let c =
        c.tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build());
    c.build().into()
}
pub fn network(e: ureq::Error) -> Trouble {
    Trouble::Busy(format!("The AI provider cannot be reached: {e}"))
}
pub fn json_of(r: ureq::http::Response<ureq::Body>) -> Result<Value, Trouble> {
    let status = r.status().as_u16();
    let mut t = String::new();
    let _ = r.into_body().into_reader().take(32 << 20).read_to_string(&mut t);
    let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        return if v.is_null() { Err(Trouble::Other("The AI provider answered with something that is not JSON. Is the address right?".into())) } else { Ok(v) };
    }
    Err(refusal(status, &v))
}
/// Providers write errors in slightly different ways.
fn refusal(status: u16, v: &Value) -> Trouble {
    let v = v.get(0).unwrap_or(v);
    let e = if v["error"].is_null() { v } else { &v["error"] };
    let code = e["code"].as_str().or(e["type"].as_str()).unwrap_or_default();
    let said: String = e["message"].as_str().or(e.as_str()).or(v["detail"].as_str()).unwrap_or_default().chars().take(500).collect();
    trouble(status, code, &said)
}
fn trouble(status: u16, code: &str, said: &str) -> Trouble {
    let with = |m: &str| if said.is_empty() { m.to_string() } else { format!("{m} It said: {said}") };
    match (status, code) {
        (_, "subscription_sharing_usage_limit_exceeded") => {
            Trouble::Limit("Your ChatGPT plan has reached its limit for now. See Settings, Usage in ChatGPT, or choose another AI model.".into())
        }
        (_, "subscription_sharing_user_not_eligible") => Trouble::Other(with("OpenAI does not allow this ChatGPT account to be used in other apps.")),
        (_, "insufficient_quota") => Trouble::Limit(with("The API key has no credit left.")),
        (_, "invalid_api_key") | (401, _) => Trouble::Refused(with("The AI provider did not accept the key or sign-in.")),
        (403, _) => Trouble::Other(with("The AI provider does not allow this.")),
        (404, _) => Trouble::Other(with("The AI provider does not know this model or address.")),
        (429, _) => Trouble::Busy(with("The AI provider has a limit on how much may be asked at once, and it is reached.")),
        (408 | 500..=599, _) => Trouble::Busy(with("The AI provider has a problem.")),
        (0, _) => Trouble::Other(if said.is_empty() { "The AI provider ended the answer with an error.".into() } else { said.into() }),
        (s, _) => Trouble::Other(with(&format!("The AI provider answered {s}."))),
    }
}

/// Models that can be chosen: id and the name to show.
pub fn models(s: &Setup) -> Result<Vec<(String, String)>, Trouble> {
    let mut r = agent(Some(Duration::from_secs(30))).get(format!("{}/models", s.base));
    if !s.key.is_empty() {
        r = r.header("authorization", format!("Bearer {}", s.key));
    }
    let v = json_of(r.call().map_err(network)?)?;
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
    if let Some(all) = v["models"].as_array().filter(|a| a.iter().any(|m| m["slug"].is_string())) {
        return Ok(all
            .iter()
            .filter(|m| m["visibility"].is_null() || m["visibility"] == "list")
            .map(|m| (text(m, "slug"), text(m, "display_name")))
            .filter(|m| !m.0.is_empty())
            .collect());
    }
    let mut all: Vec<String> = v["data"].as_array().into_iter().flatten().map(|m| text(m, "id")).filter(|m| !m.is_empty()).collect();
    for m in &mut all {
        if let Some(short) = m.strip_prefix("models/") {
            *m = short.into();
        }
    }
    // These cannot chat.
    if s.kind != Kind::Custom {
        const NOT: [&str; 14] =
            ["embed", "tts", "whisper", "transcribe", "image", "audio", "realtime", "live", "moderation", "sora", "veo", "imagen", "dall-e", "aqa"];
        all.retain(|m| (m.starts_with("gpt-") || m.starts_with("gemini-") || m.starts_with('o')) && !NOT.iter().any(|n| m.contains(n)));
    }
    all.sort_by(|a, b| b.cmp(a));
    all.dedup();
    Ok(all.into_iter().map(|m| (m.clone(), m)).collect())
}

enum News {
    Text(String),
    End(Result<Reply, Trouble>),
}

/// Asks the model once. `on` gets the text while it is written, and `go` says whether anybody still wants the answer.
pub fn ask(s: &Setup, body: &Value, go: &dyn Fn() -> bool, on: &mut dyn FnMut(&str)) -> Result<Reply, Trouble> {
    let mut wait = Duration::from_secs(1);
    for left in (0..3).rev() {
        let (tx, rx) = mpsc::channel();
        let (setup, text) = (s.clone(), body.to_string());
        // Reading waits for the network. On a thread of its own it can be left alone when a person stops everything.
        std::thread::spawn(move || {
            let r = stream(&setup, &text, &mut |t| tx.send(News::Text(t.into())).is_ok());
            let _ = tx.send(News::End(r));
        });
        let mut began = false;
        let r = loop {
            if !go() {
                return Err(Trouble::Stopped);
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(News::Text(t)) => {
                    began = true;
                    on(&t);
                }
                Ok(News::End(r)) => break r,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break Err(Trouble::Other("The agent had an error of its own.".into())),
            }
        };
        match r {
            // What was already shown would come twice.
            Err(Trouble::Busy(_)) if left > 0 && !began => {
                let end = std::time::Instant::now() + wait;
                while std::time::Instant::now() < end {
                    if !go() {
                        return Err(Trouble::Stopped);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                wait *= 4;
            }
            r => return r,
        }
    }
    unreachable!("the last try returns")
}

fn stream(s: &Setup, body: &str, on: &mut dyn FnMut(&str) -> bool) -> Result<Reply, Trouble> {
    let path = if s.kind.responses() { "responses" } else { "chat/completions" };
    let mut r = agent(None).post(format!("{}/{path}", s.base)).header("content-type", "application/json").header("accept", "text/event-stream");
    if !s.key.is_empty() {
        r = r.header("authorization", format!("Bearer {}", s.key));
    }
    let r = r.config().timeout_recv_response(Some(SILENCE)).timeout_recv_body(Some(SILENCE * 5)).build().send(body).map_err(network)?;
    if !r.status().is_success() {
        return Err(json_of(r).err().unwrap_or(Trouble::Other("The AI provider gave no answer.".into())));
    }
    let mut lines = BufReader::new(r.into_body().into_reader());
    let mut p: Box<dyn Reader> = if s.kind.responses() { Box::<Responses>::default() } else { Box::<Completions>::default() };
    let mut line = String::new();
    loop {
        line.clear();
        let n = (&mut lines).take(64 << 20).read_line(&mut line).map_err(|e| Trouble::Busy(format!("The connection to the AI provider ended: {e}")))?;
        if n == 0 {
            break;
        }
        let Some(d) = line.trim_end().strip_prefix("data:").map(str::trim) else { continue };
        if d == "[DONE]" {
            break;
        }
        let Ok(v) = serde_json::from_str::<Value>(d) else { continue };
        if p.read(&v, on)? {
            break;
        }
    }
    p.end()
}

trait Reader {
    /// True when the answer is complete.
    fn read(&mut self, v: &Value, on: &mut dyn FnMut(&str) -> bool) -> Result<bool, Trouble>;
    fn end(self: Box<Self>) -> Result<Reply, Trouble>;
}
const CUT: &str = "The answer of the AI provider ended too early.";

#[derive(Default)]
struct Responses {
    text: String,
    items: Vec<Value>,
    done: bool,
}
impl Reader for Responses {
    fn read(&mut self, v: &Value, on: &mut dyn FnMut(&str) -> bool) -> Result<bool, Trouble> {
        match v["type"].as_str().unwrap_or_default() {
            "response.output_text.delta" | "response.refusal.delta" => {
                let t = v["delta"].as_str().unwrap_or_default();
                self.text += t;
                if !on(t) {
                    return Err(Trouble::Stopped);
                }
            }
            "response.output_item.done" => self.items.push(v["item"].clone()),
            "response.completed" => {
                if self.items.is_empty() {
                    self.items = v["response"]["output"].as_array().cloned().unwrap_or_default();
                }
                self.done = true;
                return Ok(true);
            }
            "response.incomplete" => {
                return Err(Trouble::Other(format!(
                    "The answer is not complete: {}",
                    v["response"]["incomplete_details"]["reason"].as_str().unwrap_or("no reason given")
                )));
            }
            "response.failed" | "error" => {
                let e = [&v["response"]["error"], &v["error"], v].into_iter().find(|e| e["message"].is_string() || e["code"].is_string()).unwrap_or(v);
                let code = e["code"].as_str().unwrap_or_default();
                let status = if matches!(code, "server_error" | "rate_limit_exceeded" | "subscription_sharing_usage_unavailable") { 503 } else { 0 };
                return Err(trouble(status, code, e["message"].as_str().unwrap_or_default()));
            }
            _ => {}
        }
        Ok(false)
    }
    fn end(mut self: Box<Self>) -> Result<Reply, Trouble> {
        if !self.done {
            return Err(Trouble::Busy(CUT.into()));
        }
        let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
        let calls = self
            .items
            .iter()
            .filter(|i| i["type"] == "function_call")
            .map(|i| Call { id: text(i, "call_id"), name: text(i, "name"), args: text(i, "arguments") })
            .collect();
        for i in &mut self.items {
            // Nothing is stored at OpenAI, so it would not find anything under these.
            if let Some(o) = i.as_object_mut() {
                o.remove("id");
                o.remove("status");
            }
        }
        Ok(Reply { text: self.text, calls, raw: self.items })
    }
}

#[derive(Default)]
struct Completions {
    text: String,
    calls: Vec<Value>,
    done: bool,
}
impl Reader for Completions {
    fn read(&mut self, v: &Value, on: &mut dyn FnMut(&str) -> bool) -> Result<bool, Trouble> {
        if !v["error"].is_null() {
            return Err(refusal(0, v));
        }
        let c = &v["choices"][0];
        // Servers that do not stream send a whole message.
        let d = if c["delta"].is_object() { &c["delta"] } else { &c["message"] };
        if let Some(t) = d["content"].as_str().filter(|t| !t.is_empty()) {
            self.text += t;
            if !on(t) {
                return Err(Trouble::Stopped);
            }
        }
        for t in d["tool_calls"].as_array().into_iter().flatten() {
            // Some servers leave the position out and send every call whole.
            let at = match t["index"].as_u64() {
                Some(i) => self.calls.iter().position(|c| c["index"] == i),
                None if t["id"].is_string() => self.calls.iter().position(|c| c["id"] == t["id"]),
                None => self.calls.len().checked_sub(1),
            };
            match at {
                Some(i) => add(&mut self.calls[i], t),
                None => self.calls.push(t.clone()),
            }
        }
        match c["finish_reason"].as_str() {
            Some("length") => return Err(Trouble::Other("The answer got too long for this model.".into())),
            Some(_) => self.done = true,
            None => {}
        }
        Ok(false)
    }
    fn end(mut self: Box<Self>) -> Result<Reply, Trouble> {
        if !self.done {
            return Err(Trouble::Busy(CUT.into()));
        }
        let mut calls = vec![];
        for (i, c) in self.calls.iter_mut().enumerate() {
            c.as_object_mut().map(|o| o.remove("index"));
            if c["id"].as_str().is_none_or(str::is_empty) {
                c["id"] = json!(format!("call_{i}_{}", self.text.len()));
            }
            c["type"] = json!("function");
            let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
            // Some local servers send an object instead of text.
            if c["function"]["arguments"].is_object() {
                c["function"]["arguments"] = json!(c["function"]["arguments"].to_string());
            }
            if c["function"]["arguments"].as_str().is_none_or(|a| a.trim().is_empty()) {
                c["function"]["arguments"] = json!("{}");
            }
            calls.push(Call { id: text(&c["id"]), name: text(&c["function"]["name"]), args: text(&c["function"]["arguments"]) });
        }
        let mut m = json!({"role": "assistant", "content": self.text});
        if !calls.is_empty() {
            m["tool_calls"] = json!(self.calls);
        }
        Ok(Reply { text: self.text, calls, raw: vec![m] })
    }
}
/// Adds a piece of a call to what is there. Only the arguments come in several pieces.
fn add(to: &mut Value, piece: &Value) {
    if let Some(a) = piece["function"]["arguments"].as_str() {
        let old = to["function"]["arguments"].as_str().unwrap_or_default();
        to["function"]["arguments"] = json!(format!("{old}{a}"));
    }
    if to["function"]["name"].as_str().is_none_or(str::is_empty) && piece["function"]["name"].is_string() {
        to["function"]["name"] = piece["function"]["name"].clone();
    }
    for k in ["id", "extra_content"] {
        if to[k].is_null() && !piece[k].is_null() {
            to[k] = piece[k].clone();
        }
    }
}

// ---- speech ----

/// Turns recorded speech into text, with OpenAI or Gemini.
pub fn transcribe(s: &Setup, wav: &[u8]) -> Result<String, Trouble> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let a = agent(Some(Duration::from_secs(60)));
    if s.kind == Kind::Openai {
        const EDGE: &str = "hkcua-7d1f0a52c9b34e86";
        let mut b = format!("--{EDGE}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\ngpt-transcribe\r\n--{EDGE}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").into_bytes();
        b.extend_from_slice(wav);
        b.extend_from_slice(format!("\r\n--{EDGE}--\r\n").as_bytes());
        let r = a
            .post(format!("{}/audio/transcriptions", s.base))
            .header("authorization", format!("Bearer {}", s.key))
            .header("content-type", format!("multipart/form-data; boundary={EDGE}"))
            .send(&b[..])
            .map_err(network)?;
        return Ok(json_of(r)?["text"].as_str().unwrap_or_default().trim().into());
    }
    let b = json!({"model": s.kind.model(), "messages": [{"role": "user", "content": [
        {"type": "text", "text": "Write down exactly what is said in this recording, in the language it is said in. Answer with nothing else. When nobody speaks, answer with an empty message."},
        {"type": "input_audio", "input_audio": {"data": STANDARD.encode(wav), "format": "wav"}}]}]});
    let r = a
        .post(format!("{}/chat/completions", s.base))
        .header("authorization", format!("Bearer {}", s.key))
        .header("content-type", "application/json")
        .send(b.to_string())
        .map_err(network)?;
    Ok(json_of(r)?["choices"][0]["message"]["content"].as_str().unwrap_or_default().trim().into())
}
/// Reads a text aloud with Gemini. The answer is sound with 24000 samples a second.
pub fn speak(base: &str, key: &str, text: &str) -> Result<Vec<i16>, Trouble> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let b = json!({"contents": [{"parts": [{"text": text}]}], "generationConfig": {"responseModalities": ["AUDIO"],
        "speechConfig": {"voiceConfig": {"prebuiltVoiceConfig": {"voiceName": "Kore"}}}}});
    let r = agent(Some(Duration::from_secs(60)))
        .post(format!("{base}/models/gemini-3.8-flash-tts:generateContent"))
        .header("x-goog-api-key", key)
        .header("content-type", "application/json")
        .send(b.to_string())
        .map_err(network)?;
    let v = json_of(r)?;
    let d = v["candidates"][0]["content"]["parts"].as_array().into_iter().flatten().find_map(|p| p["inlineData"]["data"].as_str());
    let d = d.and_then(|d| STANDARD.decode(d).ok()).ok_or(Trouble::Other("Gemini sent no sound.".into()))?;
    Ok(d.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::{
        io::Write,
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    /// A server that gives prepared answers, one for each connection, and keeps what it was asked.
    pub fn server(answers: Vec<(u16, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(vec![]));
        let a = asked.clone();
        std::thread::spawn(move || {
            for (status, text) in answers {
                let (s, _) = l.accept().unwrap();
                let mut r = BufReader::new(s);
                let (mut all, mut n) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                        n = v.trim().parse().unwrap();
                    }
                    all += &line;
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                }
                let mut b = vec![0; n];
                r.read_exact(&mut b).unwrap();
                all += &String::from_utf8_lossy(&b);
                a.lock().unwrap().push(all);
                write!(r.get_mut(), "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}", text.len()).unwrap();
            }
        });
        (base, asked)
    }
    fn events(v: &[Value]) -> String {
        v.iter().map(|v| format!("event: x\ndata: {v}\n\n")).collect()
    }
    fn setup(kind: Kind, base: &str) -> Setup {
        Setup { kind, base: base.into(), key: "k-1".into(), model: "m".into() }
    }
    fn tools() -> Vec<Tool> {
        vec![Tool { name: "look", help: "Look".into(), schema: json!({"type": "object"}) }]
    }
    fn go(s: &Setup, b: &Value) -> (Result<Reply, Trouble>, String) {
        let mut t = String::new();
        let r = ask(s, b, &|| true, &mut |x| t += x);
        (r, t)
    }

    #[test]
    fn a_plan_asks_and_gets_calls() {
        let done = events(&[
            json!({"type": "response.output_text.delta", "delta": "I "}),
            json!({"type": "response.output_text.delta", "delta": "look"}),
            json!({"type": "response.output_item.done", "item": {"type": "reasoning", "id": "rs_1", "encrypted_content": "abc", "summary": []}}),
            json!({"type": "response.output_item.done", "item": {"type": "function_call", "id": "fc_1", "status": "completed", "call_id": "c1", "namespace": "windows", "name": "look", "arguments": "{\"a\":1}"}}),
            json!({"type": "response.completed", "response": {"output": []}}),
        ]);
        let (base, asked) = server(vec![(200, done)]);
        let s = setup(Kind::Chatgpt, &base);
        let b = body(&s, "Be brief", &[Turn::Person("Hi".into())], &tools());
        let (r, text) = go(&s, &b);
        let r = r.unwrap();
        assert_eq!((text.as_str(), r.calls.clone()), ("I look", vec![Call { id: "c1".into(), name: "look".into(), args: "{\"a\":1}".into() }]));
        let sent = asked.lock().unwrap()[0].clone();
        assert!(sent.starts_with("POST /responses ") && sent.to_lowercase().contains("authorization: bearer k-1"), "{sent}");
        assert_eq!(
            (&b["store"], &b["stream"], &b["tools"][0]["type"], &b["tools"][0]["tools"][0]["name"]),
            (&json!(false), &json!(true), &json!("namespace"), &json!("look"))
        );
        // What comes back has no numbers of things that OpenAI did not keep, but everything else.
        let next = body(
            &s,
            "",
            &[Turn::Person("Hi".into()), Turn::Model(r.raw), Turn::Result { id: "c1".into(), text: "ok".into(), jpeg: Some("QQ==".into()) }],
            &tools(),
        );
        assert_eq!(next["input"][1], json!({"type": "reasoning", "encrypted_content": "abc", "summary": []}));
        assert_eq!((&next["input"][2]["namespace"], &next["input"][2]["id"]), (&json!("windows"), &Value::Null));
        assert_eq!(next["input"][3]["output"][1]["image_url"], "data:image/jpeg;base64,QQ==");
        assert_eq!(body(&setup(Kind::Openai, &base), "", &[], &tools())["tools"][0]["type"], "function");
    }

    #[test]
    fn other_providers_send_calls_in_pieces() {
        let d = |v: Value| json!({"choices": [{"delta": v}]});
        let text = events(&[
            d(json!({"role": "assistant", "content": "On it"})),
            d(
                json!({"tool_calls": [{"index": 0, "id": "a", "extra_content": {"google": {"thought_signature": "sig"}}, "function": {"name": "look", "arguments": "{\"x\""}}]}),
            ),
            d(json!({"tool_calls": [{"index": 0, "function": {"arguments": ":1}"}}]})),
            d(json!({"tool_calls": [{"index": 1, "id": "b", "function": {"name": "look", "arguments": ""}}]})),
            json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]}),
        ]) + "data: [DONE]\n\n";
        let (base, asked) = server(vec![(200, text)]);
        let s = setup(Kind::Gemini, &base);
        let (r, t) = go(&s, &body(&s, "", &[Turn::Person("Hi".into())], &tools()));
        let r = r.unwrap();
        assert_eq!(t, "On it");
        assert_eq!(r.calls.iter().map(|c| (c.id.as_str(), c.args.as_str())).collect::<Vec<_>>(), [("a", "{\"x\":1}"), ("b", "{}")]);
        assert_eq!(r.raw[0]["tool_calls"][0]["extra_content"]["google"]["thought_signature"], "sig");
        assert!(asked.lock().unwrap()[0].starts_with("POST /chat/completions "));
        let picture = |id: &str| Turn::Result { id: id.into(), text: "seen".into(), jpeg: Some(id.into()) };
        let b = body(&s, "S", &[Turn::Person("Hi".into()), Turn::Model(r.raw), picture("a"), picture("b"), Turn::Person("More".into())], &tools());
        let roles: Vec<_> = b["messages"].as_array().unwrap().iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["system", "user", "assistant", "tool", "tool", "user", "user"]);
        assert_eq!(b["messages"][5]["content"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn errors_say_what_to_do() {
        let e = |c: &str| json!({"error": {"code": c, "message": "why"}}).to_string();
        let ok = events(&[json!({"choices": [{"delta": {"content": "hi"}, "finish_reason": "stop"}]})]);
        // A busy provider is asked again, a wrong key is not.
        let (base, asked) = server(vec![(503, String::new()), (200, ok), (401, e("invalid_api_key")), (429, e("insufficient_quota"))]);
        let s = setup(Kind::Custom, &base);
        assert_eq!(go(&s, &json!({})).0.unwrap().text, "hi");
        assert!(matches!(go(&s, &json!({})).0, Err(Trouble::Refused(m)) if m.contains("why")));
        assert!(matches!(go(&s, &json!({})).0, Err(Trouble::Limit(_))));
        assert_eq!(asked.lock().unwrap().len(), 4);
        // In the middle of an answer too.
        let failed = events(&[
            json!({"type": "response.output_text.delta", "delta": "x"}),
            json!({"type": "response.failed", "response": {"error": {"code": "subscription_sharing_usage_limit_exceeded"}}}),
        ]);
        let cut = events(&[json!({"type": "response.output_text.delta", "delta": "x"})]);
        let (base, _) = server(vec![(200, failed), (200, cut)]);
        let s = setup(Kind::Chatgpt, &base);
        assert!(matches!(go(&s, &json!({})).0, Err(Trouble::Limit(_))));
        assert!(matches!(go(&s, &json!({})).0, Err(Trouble::Busy(m)) if m == CUT));
    }

    #[test]
    fn stopping_does_not_wait_for_the_network() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let s = setup(Kind::Custom, &format!("http://{}", l.local_addr().unwrap()));
        let t = std::time::Instant::now();
        let r = ask(&s, &json!({}), &|| t.elapsed() < Duration::from_millis(200), &mut |_| {});
        assert!(matches!(r, Err(Trouble::Stopped)) && t.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn long_conversations_are_cut_at_a_message() {
        let mut v = vec![];
        for i in 0..10 {
            v.push(Turn::Person(format!("question {i}")));
            v.push(Turn::Result { id: i.to_string(), text: "x".repeat(LONGEST / 4), jpeg: Some("p".into()) });
        }
        let b = body(&setup(Kind::Openai, ""), "", &v, &[]);
        let input = b["input"].as_array().unwrap();
        assert!(input[0]["content"].as_str().unwrap().starts_with("question") && input.len() <= 8, "{}", input.len());
        assert_eq!(b.to_string().matches("image_url").count(), PICTURES);
        // One huge message is sent all the same.
        assert_eq!(begin(&[Turn::Person("a".into()), Turn::Person("x".repeat(LONGEST + 1))]), 1);
    }

    #[test]
    fn addresses_of_own_servers() {
        assert_eq!(address_of(" https://openrouter.ai/api/v1/ ").unwrap(), "https://openrouter.ai/api/v1");
        assert_eq!(address_of("api.example.com/v1/chat/completions").unwrap(), "https://api.example.com/v1");
        for a in ["http://localhost:11434/v1", "http://192.168.1.21:1234/v1", "http://nas:8000/v1", "http://[::1]:1/v1"] {
            assert_eq!(address_of(a).unwrap(), a);
        }
        for a in ["http://api.example.com/v1", "ftp://x/v1", "", "https://key@x.example", "https://x.example/v1?key=1", "http://8.8.8.8/v1"] {
            assert!(address_of(a).is_err(), "{a}");
        }
    }

    #[test]
    fn lists_of_models() {
        let plan = json!({"models": [{"slug": "a", "display_name": "A", "visibility": "list"}, {"slug": "b", "display_name": "B", "visibility": "hide"}]});
        let key = json!({"data": [{"id": "gpt-6.2-sol"}, {"id": "gpt-transcribe"}, {"id": "text-embedding-3"}, {"id": "gpt-6.3-astra"}]});
        let own = json!({"data": [{"id": "llama"}]});
        let (base, _) = server([plan, key, own].map(|v| (200, v.to_string())).into());
        assert_eq!(models(&setup(Kind::Chatgpt, &base)).unwrap(), [("a".to_string(), "A".to_string())]);
        assert_eq!(models(&setup(Kind::Openai, &base)).unwrap().into_iter().map(|m| m.0).collect::<Vec<_>>(), ["gpt-6.3-astra", "gpt-6.2-sol"]);
        assert_eq!(models(&setup(Kind::Custom, &base)).unwrap()[0].0, "llama");
    }

    #[test]
    fn speech_goes_there_and_comes_back() {
        let sound = json!({"candidates": [{"content": {"parts": [{"inlineData": {"data": "AQD//w=="}}]}}]});
        let (base, asked) = server(vec![
            (200, json!({"text": " hello "}).to_string()),
            (200, json!({"choices": [{"message": {"content": "مرحبا"}}]}).to_string()),
            (200, sound.to_string()),
        ]);
        assert_eq!(transcribe(&setup(Kind::Openai, &base), b"RIFFx").unwrap(), "hello");
        assert_eq!(transcribe(&setup(Kind::Gemini, &base), b"RIFFx").unwrap(), "مرحبا");
        assert_eq!(speak(&base, "k", "hi").unwrap(), [1, -1]);
        let a = asked.lock().unwrap();
        assert!(a[0].contains("name=\"model\"\r\n\r\ngpt-transcribe\r\n") && a[0].contains("RIFFx\r\n--"), "{}", a[0]);
        assert!(a[1].contains("input_audio"));
    }
}
