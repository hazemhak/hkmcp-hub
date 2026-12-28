//! OpenAPI 3.x and Swagger 2.0 to REST operations.
use super::config::{RestOperation, RestParameter};
use crate::{
    bail,
    error::anyhow_lite::{Context, Result},
};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

#[derive(Debug, Serialize)]
pub struct Converted {
    pub title: String,
    pub description: String,
    pub base_url: String,
    pub operations: Vec<RestOperation>,
    /// Header credentials the document asks for.
    pub auth: Vec<AuthHint>,
    pub skipped: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct AuthHint {
    pub header: String,
    /// "Bearer " for bearer tokens, otherwise empty.
    pub prefix: String,
    pub description: String,
}

/// Inlines `$ref`s. Recursive and very deep schemas collapse to "any".
fn resolve(root: &Value, v: &Value, depth: usize, budget: &mut usize) -> Value {
    if depth > 12 || *budget == 0 {
        return json!({});
    }
    *budget -= 1;
    match v {
        Value::Object(o) => {
            if let Some(Value::String(r)) = o.get("$ref") {
                return match r.strip_prefix('#').and_then(|p| root.pointer(p)) {
                    Some(t) => resolve(root, t, depth + 1, budget),
                    None => json!({}),
                };
            }
            Value::Object(
                o.iter()
                    .filter(|(k, _)| !matches!(k.as_str(), "xml" | "externalDocs" | "discriminator" | "example") && !k.starts_with("x-"))
                    .map(|(k, v)| (k.clone(), resolve(root, v, depth + 1, budget)))
                    .collect::<Map<_, _>>(),
            )
        }
        Value::Array(a) => Value::Array(a.iter().map(|v| resolve(root, v, depth + 1, budget)).collect()),
        o => o.clone(),
    }
}

fn op_name(id: Option<&str>, method: &str, path: &str, used: &mut HashSet<String>) -> String {
    let raw = id.map_or_else(|| format!("{}_{path}", method.to_lowercase()), String::from);
    let mut s: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    while s.contains("__") {
        s = s.replace("__", "_");
    }
    let base: String = s.trim_matches('_').chars().take(56).collect();
    let base = if base.is_empty() { "operation".to_string() } else { base };
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(name.clone()) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

pub fn convert(text: &str, source: Option<&url::Url>) -> Result<Converted> {
    let doc: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => serde_yaml_ng::from_str(text).context("the document is neither JSON nor YAML")?,
    };
    let v3 = doc["openapi"].as_str().is_some_and(|v| v.starts_with("3."));
    let v2 = doc["swagger"].as_str().is_some_and(|v| v.starts_with("2."));
    if !v3 && !v2 {
        bail!("this is not an OpenAPI 3.x or Swagger 2.0 document");
    }
    let base_url = if v3 {
        let s = &doc["servers"][0];
        let mut u = s["url"].as_str().unwrap_or("/").to_string();
        for (k, v) in s["variables"].as_object().into_iter().flatten() {
            u = u.replace(&format!("{{{k}}}"), v["default"].as_str().unwrap_or(""));
        }
        match source {
            Some(src) => src.join(&u).map(String::from).unwrap_or(u),
            None => u,
        }
    } else {
        let host = doc["host"].as_str().map(String::from).or_else(|| source?.host_str().map(String::from)).unwrap_or_default();
        let scheme = doc["schemes"].as_array().and_then(|s| s.iter().find(|x| *x == "https").or(s.first())).and_then(Value::as_str).unwrap_or("https");
        format!("{scheme}://{host}{}", doc["basePath"].as_str().unwrap_or(""))
    };
    let mut out = Converted {
        title: doc["info"]["title"].as_str().unwrap_or("REST API").into(),
        description: doc["info"]["description"].as_str().unwrap_or("").chars().take(500).collect(),
        base_url: base_url.trim_end_matches('/').to_string(),
        operations: vec![],
        auth: vec![],
        skipped: vec![],
    };
    let schemes = if v3 { &doc["components"]["securitySchemes"] } else { &doc["securityDefinitions"] };
    for s in schemes.as_object().into_iter().flatten().map(|(_, s)| s) {
        let hint = |h: &str, p: &str| AuthHint { header: h.into(), prefix: p.into(), description: s["description"].as_str().unwrap_or("").into() };
        match (s["type"].as_str(), s["scheme"].as_str().map(str::to_lowercase).as_deref(), s["in"].as_str()) {
            (Some("http"), Some("bearer"), _) | (Some("oauth2" | "openIdConnect"), _, _) => out.auth.push(hint("Authorization", "Bearer ")),
            (Some("http"), Some("basic"), _) | (Some("basic"), _, _) => out.auth.push(hint("Authorization", "Basic ")),
            (Some("apiKey"), _, Some("header")) => out.auth.push(hint(s["name"].as_str().unwrap_or("X-API-Key"), "")),
            _ => {}
        }
    }
    let mut used = HashSet::new();
    for (path, item) in doc["paths"].as_object().context("the document has no paths")? {
        for method in ["get", "post", "put", "patch", "delete", "head"] {
            let op = &item[method];
            if !op.is_object() {
                continue;
            }
            if out.operations.len() >= 500 {
                out.skipped.push(format!("{} {path}: only the first 500 operations are imported", method.to_uppercase()));
                continue;
            }
            let mut budget = 4000;
            let mut parameters: Vec<RestParameter> = vec![];
            let (mut body, mut body_required) = (None, false);
            for p in [&item["parameters"], &op["parameters"]].into_iter().filter_map(Value::as_array).flatten() {
                let p = resolve(&doc, p, 0, &mut budget);
                let (Some(name), Some(loc)) = (p["name"].as_str(), p["in"].as_str()) else { continue };
                if loc == "body" {
                    body = Some(p["schema"].clone());
                    body_required = p["required"] == true;
                    continue;
                }
                if !["path", "query", "header"].contains(&loc)
                    || (loc == "header" && ["authorization", "accept", "content-type"].contains(&name.to_lowercase().as_str()))
                {
                    continue;
                }
                let schema = if p["schema"].is_object() {
                    p["schema"].clone()
                } else {
                    let keep = ["type", "enum", "format", "items", "default", "minimum", "maximum"];
                    Value::Object(
                        p.as_object().into_iter().flatten().filter(|(k, _)| keep.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect(),
                    )
                };
                parameters.retain(|x| x.name != name || x.location != loc);
                parameters.push(RestParameter {
                    name: name.into(),
                    location: loc.into(),
                    required: loc == "path" || p["required"] == true,
                    description: p["description"].as_str().unwrap_or("").into(),
                    schema,
                });
            }
            if v3 && op["requestBody"].is_object() {
                let rb = resolve(&doc, &op["requestBody"], 0, &mut budget);
                let json_type = rb["content"].as_object().and_then(|c| c.iter().find(|(k, _)| k.contains("json")).map(|(_, v)| v["schema"].clone()));
                match json_type {
                    Some(s) => {
                        body = Some(if s.is_object() { s } else { json!({}) });
                        body_required = rb["required"] == true;
                    }
                    None => {
                        out.skipped.push(format!("{} {path}: its request body is not JSON", method.to_uppercase()));
                        continue;
                    }
                }
            }
            let description = [op["summary"].as_str(), op["description"].as_str()].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
            out.operations.push(RestOperation {
                name: op_name(op["operationId"].as_str(), method, path, &mut used),
                description: description.chars().take(1000).collect(),
                method: method.to_uppercase(),
                path: path.clone(),
                parameters,
                body,
                body_required,
            });
        }
    }
    if out.operations.is_empty() {
        bail!("no usable operations were found");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_yaml_with_refs_and_cycles() {
        let doc = r##"
openapi: 3.0.1
info: {title: Pets}
servers: [{url: /api}]
components:
  securitySchemes: {k: {type: apiKey, in: header, name: X-Key}}
  schemas:
    Pet: {type: object, properties: {name: {type: string}, parent: {$ref: '#/components/schemas/Pet'}}}
paths:
  /pets/{id}:
    parameters: [{name: id, in: path, required: true, schema: {type: integer}}]
    get: {operationId: get pet!, summary: Read}
    put: {operationId: get pet!, requestBody: {required: true, content: {application/json: {schema: {$ref: '#/components/schemas/Pet'}}}}}
  /up:
    post: {requestBody: {content: {multipart/form-data: {}}}}
"##;
        let c = convert(doc, Some(&"https://x.example/docs/openapi.yaml".parse().unwrap())).unwrap();
        assert_eq!(c.base_url, "https://x.example/api");
        assert_eq!(c.operations.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["get_pet", "get_pet_2"]);
        assert_eq!(c.operations[1].body.as_ref().unwrap()["properties"]["name"]["type"], "string");
        assert_eq!((c.skipped.len(), c.auth[0].header.as_str()), (1, "X-Key"));
    }
}
