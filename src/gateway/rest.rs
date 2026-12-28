//! Turns REST operations into MCP tools.
use super::config::{RestOperation, Secrets, ServerConfig, expand};
use crate::{
    bail,
    error::anyhow_lite::{Context, Result},
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool, ToolAnnotations};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');
const MAX_RESPONSE: usize = 4 * 1024 * 1024;

pub fn tool(op: &RestOperation) -> Tool {
    let mut props = JsonObject::new();
    let mut required = Vec::new();
    for p in &op.parameters {
        let mut schema = match &p.schema {
            Value::Object(o) => o.clone(),
            _ => JsonObject::from_iter([("type".to_string(), json!("string"))]),
        };
        if !p.description.is_empty() {
            schema.insert("description".into(), json!(p.description));
        }
        props.insert(p.name.clone(), Value::Object(schema));
        if p.required || p.location == "path" {
            required.push(json!(p.name));
        }
    }
    if let Some(body) = &op.body {
        props.insert("body".into(), body.clone());
        if op.body_required {
            required.push(json!("body"));
        }
    }
    let schema = JsonObject::from_iter([
        ("type".to_string(), json!("object")),
        ("properties".to_string(), Value::Object(props)),
        ("required".to_string(), Value::Array(required)),
    ]);
    let description = if op.description.is_empty() { format!("{} {}", op.method, op.path) } else { op.description.clone() };
    let read = matches!(op.method.as_str(), "GET" | "HEAD");
    Tool::new(op.name.clone(), description, Arc::new(schema))
        .with_annotations(ToolAnnotations::new().read_only(read).destructive(op.method == "DELETE").open_world(true))
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        o => o.to_string(),
    }
}

/// Builds the final address. Path values are encoded, so they cannot add segments or a query.
pub fn build_url(base: &str, op: &RestOperation, args: &JsonObject) -> Result<url::Url> {
    let mut path = op.path.clone();
    for p in op.parameters.iter().filter(|p| p.location == "path") {
        let v = args.get(&p.name).filter(|v| !v.is_null()).context(format!("missing parameter {}", p.name))?;
        let v = text(v);
        if v.is_empty() || v == "." || v == ".." {
            bail!("invalid value for {}", p.name);
        }
        path = path.replace(&format!("{{{}}}", p.name), &utf8_percent_encode(&v, SEGMENT).to_string());
    }
    let mut url = url::Url::parse(&format!("{}{path}", base.trim_end_matches('/')))?;
    for p in op.parameters.iter().filter(|p| p.location == "query") {
        match args.get(&p.name) {
            None | Some(Value::Null) if p.required => bail!("missing parameter {}", p.name),
            None | Some(Value::Null) => {}
            Some(Value::Array(items)) => {
                for i in items {
                    url.query_pairs_mut().append_pair(&p.name, &text(i));
                }
            }
            Some(v) => {
                url.query_pairs_mut().append_pair(&p.name, &text(v));
            }
        }
    }
    Ok(url)
}

pub async fn call(http: &reqwest::Client, cfg: &ServerConfig, secrets: &Secrets, name: &str, args: JsonObject, timeout: Duration) -> Result<CallToolResult> {
    let op = cfg.operations.iter().find(|o| o.name == name).context(format!("unknown operation {name}"))?;
    let url = build_url(&expand(&cfg.url, cfg, secrets)?, op, &args)?;
    let mut req = http.request(op.method.parse()?, url).timeout(timeout).header("accept", "application/json, text/*;q=0.9, */*;q=0.5");
    for p in op.parameters.iter().filter(|p| p.location == "header") {
        match args.get(&p.name).filter(|v| !v.is_null()) {
            Some(v) => req = req.header(&p.name, text(v)),
            None if p.required => bail!("missing parameter {}", p.name),
            None => {}
        }
    }
    // Configured headers go last and replace: a caller cannot override a credential.
    let mut fixed = http::HeaderMap::new();
    for (k, v) in cfg.headers.iter().chain(&secrets.headers) {
        fixed.insert(http::HeaderName::try_from(k.as_str())?, http::HeaderValue::from_str(&expand(v, cfg, secrets)?)?);
    }
    if op.body.is_some() {
        match args.get("body") {
            Some(b) => req = req.json(b),
            None if op.body_required => bail!("missing parameter body"),
            None => {}
        }
    }
    let mut res = req.headers(fixed).send().await?;
    let status = res.status();
    let mime = res.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await? {
        if body.len() + chunk.len() > MAX_RESPONSE {
            bail!("the response is larger than 4 MB");
        }
        body.extend_from_slice(&chunk);
    }
    if !status.is_success() {
        let t: String = String::from_utf8_lossy(&body).chars().take(4000).collect();
        return Ok(CallToolResult::error(vec![ContentBlock::text(format!("HTTP {status}\n{t}"))]));
    }
    if mime.contains("json")
        && let Ok(v) = serde_json::from_slice::<Value>(&body)
    {
        let mut r = CallToolResult::success(vec![ContentBlock::text(v.to_string())]);
        if v.is_object() {
            r.structured_content = Some(v);
        }
        return Ok(r);
    }
    if mime.starts_with("image/") {
        use base64::Engine;
        let mime = mime.split(';').next().unwrap_or("image/png").to_string();
        return Ok(CallToolResult::success(vec![ContentBlock::image(base64::engine::general_purpose::STANDARD.encode(&body), mime)]));
    }
    match String::from_utf8(body) {
        Ok(t) => Ok(CallToolResult::success(vec![ContentBlock::text(if t.is_empty() { format!("HTTP {status}") } else { t })])),
        Err(e) => Ok(CallToolResult::success(vec![ContentBlock::text(format!("{} bytes of {mime}", e.as_bytes().len()))])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::config::RestParameter;

    #[test]
    fn path_values_cannot_escape() {
        let p = |n: &str, l: &str| RestParameter { name: n.into(), location: l.into(), required: false, description: String::new(), schema: Value::Null };
        let op = RestOperation {
            name: "a".into(),
            description: String::new(),
            method: "GET".into(),
            path: "/users/{id}/x".into(),
            parameters: vec![p("id", "path"), p("q", "query")],
            body: None,
            body_required: false,
        };
        let args = |v: Value| v.as_object().unwrap().clone();
        let u = build_url("https://a.example/v1/", &op, &args(json!({"id": "../admin?x=1", "q": "a&b=c"}))).unwrap();
        assert_eq!(u.as_str(), "https://a.example/v1/users/..%2Fadmin%3Fx%3D1/x?q=a%26b%3Dc");
        assert!(build_url("https://a.example", &op, &args(json!({"id": ".."}))).is_err());
        assert!(build_url("https://a.example", &op, &args(json!({}))).is_err());
    }
}
