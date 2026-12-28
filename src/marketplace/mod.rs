//! The local copy of public and private MCP catalogs.
pub mod install;
pub mod sync;

use serde_json::{Value, json};
use std::sync::Mutex;

#[derive(Default)]
pub struct Market {
    pub progress: Mutex<Option<Progress>>,
    /// One for each lane of `sync::run`.
    pub wake: [tokio::sync::Notify; 2],
    /// Registries asked to sync right away.
    pub requested: Mutex<Vec<String>>,
}
#[derive(Debug, Clone, serde::Serialize)]
pub struct Progress {
    pub registry: String,
    pub fetched: u64,
    pub full: bool,
}

pub const OFFICIAL_META: &str = "io.modelcontextprotocol.registry/official";

/// One catalog row. `server` is always in the registry's server.json format.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub title: String,
    pub description: String,
    pub publisher: String,
    pub version: String,
    pub status: String,
    /// The name as it is searched.
    pub keywords: String,
    pub category: &'static str,
    pub transports: Vec<String>,
    pub packages: Vec<String>,
    pub needs_auth: bool,
    pub installable: bool,
    pub icon: Option<String>,
    pub repo_url: Option<String>,
    pub dedupe_key: String,
    pub published_at: Option<String>,
    pub updated_at: Option<String>,
    pub is_latest: Option<bool>,
    pub server: Value,
}

fn https(v: &Value) -> Option<String> {
    v.as_str().filter(|u| u.starts_with("https://") && u.len() < 1000).map(String::from)
}
fn cut(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control() || *c == '\n').take(n).collect()
}

const CATEGORIES: &[(&str, &[&str])] = &[
    ("databases", &["database", "postgres", "mysql", "sqlite", "mongodb", "redis", "sql ", "bigquery", "snowflake", "vector", "supabase"]),
    (
        "developer-tools",
        &["github", "gitlab", "git ", "code", "developer", "debug", "ci/cd", "sdk", "api doc", "kubernetes", "docker", "terraform", "sentry", "devops", "test"],
    ),
    ("finance", &["finance", "stock", "crypto", "trading", "payment", "invoice", "accounting", "bank", "stripe", "market data", "defi", "blockchain"]),
    ("communication", &["slack", "email", "gmail", "discord", "telegram", "whatsapp", "message", "sms", "chat", "meeting", "calendar"]),
    ("web-search", &["search", "scrap", "crawl", "browser", "web page", "serp", "news"]),
    ("files-documents", &["file", "pdf", "document", "spreadsheet", "excel", "drive", "storage", "notion", "markdown", "docs"]),
    ("smart-home", &["home assistant", "smart home", "iot", "zigbee", "sensor", "tuya", "mqtt"]),
    ("media-design", &["image", "video", "audio", "music", "design", "figma", "photo", "3d", "youtube", "speech"]),
    ("data-analytics", &["analytics", "data", "chart", "dashboard", "report", "statistics", "metrics"]),
    ("productivity", &["task", "todo", "project management", "jira", "linear", "note", "crm", "workflow", "automation"]),
    ("commerce-travel", &["shop", "store", "product", "ecommerce", "e-commerce", "travel", "hotel", "flight", "price", "booking"]),
    ("ai-memory", &["memory", "agent", "llm", "rag", "embedding", "knowledge", "model"]),
    ("security", &["security", "vulnerab", "threat", "compliance", "malware", "audit"]),
];

/// A best guess from the name and description. The registries do not publish categories.
fn categorize(text: &str) -> &'static str {
    // Words match from their start: "test" must not match "latest".
    let words: Vec<String> = text.to_lowercase().split(|c: char| !c.is_alphanumeric() && c != '/' && c != '-').map(String::from).collect();
    let t = format!(" {} ", words.join(" "));
    CATEGORIES
        .iter()
        .map(|(c, words)| (*c, words.iter().filter(|w| t.contains(&format!(" {w}"))).count()))
        .max_by_key(|(c, n)| (*n, std::cmp::Reverse(CATEGORIES.iter().position(|(k, _)| k == c))))
        .filter(|(_, n)| *n > 0)
        .map_or("other", |(c, _)| c)
}
pub fn category_names() -> Vec<&'static str> {
    CATEGORIES.iter().map(|c| c.0).chain(["other"]).collect()
}

fn repo_key(url: &str) -> String {
    let u = url.trim_start_matches("git+").trim_end_matches('/').trim_end_matches(".git").to_lowercase();
    format!("repo:{}", u.split_once("://").map_or(u.as_str(), |x| x.1).trim_start_matches("www."))
}

/// Reads one server.json object. `None` when it lacks the required fields.
pub fn normalize(server: &Value, meta: &Value) -> Option<Entry> {
    let name = server["name"].as_str().filter(|n| !n.is_empty() && n.len() <= 300)?.to_string();
    let version = cut(server["version"].as_str().unwrap_or(""), 255);
    let description = cut(server["description"].as_str().unwrap_or(""), 2000);
    let title = server["title"].as_str().filter(|t| !t.trim().is_empty()).map_or_else(|| name.rsplit('/').next().unwrap_or(&name).to_string(), |t| cut(t, 200));
    let packages: Vec<&Value> = server["packages"].as_array().into_iter().flatten().collect();
    let remotes: Vec<&Value> = server["remotes"].as_array().into_iter().flatten().collect();
    let mut transports: Vec<String> = packages.iter().map(|p| p["transport"]["type"].as_str().unwrap_or("stdio").to_string()).collect();
    transports.extend(remotes.iter().filter_map(|r| r["type"].as_str()).map(String::from));
    transports.sort();
    transports.dedup();
    let mut kinds: Vec<String> = packages.iter().filter_map(|p| p["registryType"].as_str()).map(String::from).collect();
    kinds.sort();
    kinds.dedup();
    let secret = |v: &Value, k: &str| v[k].as_array().into_iter().flatten().any(|x| x["isSecret"] == true || x["isRequired"] == true);
    let repo_url = https(&server["repository"]["url"]);
    let dedupe_key = packages
        .first()
        .and_then(|p| {
            let id = p["identifier"].as_str()?.to_lowercase();
            let id = if p["registryType"] == "oci" {
                let id = id.split('@').next()?;
                // The part after the last colon is a tag, unless it is a port followed by a path.
                id.rsplit_once(':').filter(|(_, tag)| !tag.contains('/')).map_or(id, |(name, _)| name).to_string()
            } else {
                id
            };
            Some(format!("{}:{}", p["registryType"].as_str()?, id.trim_start_matches("docker.io/")))
        })
        .or_else(|| remotes.first().and_then(|r| r["url"].as_str()).map(|u| format!("url:{}", u.trim_end_matches('/').to_lowercase())))
        .or_else(|| repo_url.as_deref().map(repo_key))
        .unwrap_or_else(|| format!("name:{}", name.to_lowercase()));
    Some(Entry {
        category: categorize(&format!("{title} {} {description}", name.rsplit('/').next().unwrap_or(&name))),
        // Most names start with io.github, which would make every search for "github" useless.
        keywords: name.trim_start_matches("io.github.").to_string(),
        needs_auth: packages.iter().any(|p| secret(p, "environmentVariables")) || remotes.iter().any(|r| secret(r, "headers")),
        installable: packages.iter().any(|p| install::supported(p).is_ok())
            || remotes.iter().any(|r| matches!(r["type"].as_str(), Some("streamable-http" | "sse"))),
        publisher: cut(name.split('/').next().unwrap_or(&name).trim_start_matches("io.github."), 200),
        icon: server["icons"].as_array().and_then(|i| i.iter().find_map(|i| https(&i["src"]))),
        status: meta["status"].as_str().unwrap_or("active").to_string(),
        published_at: meta["publishedAt"].as_str().map(String::from),
        updated_at: meta["updatedAt"].as_str().map(String::from),
        is_latest: meta["isLatest"].as_bool(),
        packages: kinds,
        server: server.clone(),
        name,
        version,
        title,
        description,
        transports,
        repo_url,
        dedupe_key,
    })
}

/// Operating systems a server runs on, as far as its metadata tells.
pub fn platforms(server: &Value) -> Vec<&'static str> {
    let has = |k: &str| server["packages"].as_array().into_iter().flatten().any(|p| p["registryType"] == k);
    if server["remotes"].as_array().is_some_and(|r| !r.is_empty()) || has("npm") || has("pypi") || has("nuget") {
        vec!["linux", "windows", "macos"]
    } else if has("oci") {
        vec!["linux", "windows", "macos", "docker"]
    } else {
        vec![]
    }
}

pub fn from_npm(p: &Value) -> Option<Entry> {
    let pkg = &p["package"];
    let name = pkg["name"].as_str()?;
    let repo = pkg["links"]["repository"].as_str().map(|r| r.trim_start_matches("git+").trim_end_matches(".git").to_string());
    let server = json!({
        "name": format!("npm/{name}"), "title": name, "description": pkg["description"], "version": pkg["version"],
        "repository": repo.map(|r| json!({"url": r, "source": "github"})),
        "packages": [{"registryType": "npm", "identifier": name, "version": pkg["version"], "transport": {"type": "stdio"}}],
    });
    let mut e = normalize(&server, &json!({"status": "active", "updatedAt": p["updated"].as_str().or(pkg["date"].as_str()), "publishedAt": pkg["date"]}))?;
    e.publisher = pkg["publisher"]["username"].as_str().unwrap_or("npm").into();
    Some(e)
}

pub fn from_pypi(v: &Value) -> Option<Entry> {
    let i = &v["info"];
    let name = i["name"].as_str()?;
    let repo = i["project_urls"].as_object().and_then(|m| m.values().find_map(|u| u.as_str().filter(|u| u.contains("github.com") || u.contains("gitlab.com"))));
    let server = json!({
        "name": format!("pypi/{name}"), "title": name, "description": i["summary"], "version": i["version"],
        "repository": repo.map(|r| json!({"url": r})),
        "packages": [{"registryType": "pypi", "identifier": name, "version": i["version"], "transport": {"type": "stdio"}}],
    });
    let mut e = normalize(&server, &json!({"status": "active", "updatedAt": v["urls"][0]["upload_time_iso_8601"]}))?;
    e.publisher = i["author"].as_str().or(i["author_email"].as_str()).unwrap_or("PyPI").into();
    Some(e)
}

pub fn from_github(r: &Value) -> Option<Entry> {
    let server = json!({
        "name": format!("github/{}", r["full_name"].as_str()?), "title": r["name"], "description": r["description"], "version": "",
        "websiteUrl": r["homepage"], "repository": {"url": r["html_url"], "source": "github"}, "icons": [{"src": r["owner"]["avatar_url"]}],
    });
    let mut e = normalize(
        &server,
        &json!({"status": if r["archived"] == true { "deprecated" } else { "active" }, "updatedAt": r["pushed_at"], "publishedAt": r["created_at"]}),
    )?;
    e.publisher = r["owner"]["login"].as_str()?.into();
    Some(e)
}

pub fn from_docker(name: &str, v: &Value) -> Option<Entry> {
    let env: Vec<Value> = v["secrets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| json!({"name": s["env"], "description": s["name"], "isRequired": true, "isSecret": true}))
        .chain(v["env"].as_array().into_iter().flatten().map(|e| {
            let templated = e["value"].as_str().is_some_and(|x| x.contains("{{"));
            json!({"name": e["name"], "default": if templated { Value::Null } else { e["value"].clone() }})
        }))
        .collect();
    let mut server = json!({
        "name": format!("docker/{name}"), "title": v["title"], "description": v["description"], "version": "",
        "repository": {"url": v["upstream"].as_str().or(v["source"].as_str())}, "icons": [{"src": v["icon"]}],
        "_tools": v["tools"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect::<Vec<_>>(),
    });
    if let Some(image) = v["image"].as_str() {
        let args: Vec<Value> = v["command"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|a| !a.contains("{{"))
            .map(|a| json!({"type": "positional", "value": a}))
            .collect();
        server["packages"] =
            json!([{"registryType": "oci", "identifier": image, "transport": {"type": "stdio"}, "environmentVariables": env, "packageArguments": args}]);
        server["version"] = json!(image.rsplit_once("@sha256:").map_or("", |(_, d)| &d[..d.len().min(12)]));
    } else if let Some(url) = v["remote"]["url"].as_str() {
        let kind = if v["remote"]["transport_type"] == "sse" { "sse" } else { "streamable-http" };
        server["remotes"] = json!([{"type": kind, "url": url}]);
    }
    let mut e = normalize(&server, &json!({"status": "active", "updatedAt": v["dateAdded"]}))?;
    e.publisher = v["metadata"]["owner"].as_str().unwrap_or("Docker").into();
    Some(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_dedupes() {
        let npm = json!({"name": "io.github.a/x", "version": "1.0.0", "description": "Query a Postgres database",
            "packages": [{"registryType": "npm", "identifier": "@a/X", "version": "1.0.0", "transport": {"type": "stdio"}, "environmentVariables": [{"name": "K", "isSecret": true}]}]});
        let e = normalize(&npm, &json!({"status": "active", "isLatest": true})).unwrap();
        assert_eq!((e.dedupe_key.as_str(), e.category, e.title.as_str(), e.needs_auth, e.installable), ("npm:@a/x", "databases", "x", true, true));
        let other = from_npm(&json!({"package": {"name": "@a/x", "version": "1.0.0", "description": "d"}})).unwrap();
        assert_eq!(other.dedupe_key, e.dedupe_key);
        assert!(normalize(&json!({"version": "1"}), &Value::Null).is_none());
    }

    #[test]
    fn category_words_start_at_word_boundaries() {
        assert_eq!(categorize("The latest weather"), "other");
        assert_eq!(categorize("Run tests on GitHub"), "developer-tools");
        let e = normalize(&json!({"name": "io.github.sam/weather", "description": "Weather"}), &Value::Null).unwrap();
        assert_eq!((e.category, e.keywords.as_str()), ("other", "sam/weather"));
    }

    #[test]
    fn docker_catalog_entry() {
        let e = from_docker("time", &json!({"title": "Time", "description": "d", "image": "mcp/time@sha256:0123456789abcdef", "secrets": [{"name": "t.k", "env": "K"}], "tools": [{"name": "now"}], "metadata": {"owner": "o"}})).unwrap();
        assert_eq!((e.version.as_str(), e.installable, e.needs_auth, e.dedupe_key.as_str()), ("0123456789ab", true, true, "oci:mcp/time"));
    }

    #[test]
    fn icons_must_be_https() {
        let e = normalize(&json!({"name": "a/b", "icons": [{"src": "javascript:x"}, {"src": "https://a.example/i.png"}]}), &Value::Null).unwrap();
        assert_eq!(e.icon.as_deref(), Some("https://a.example/i.png"));
    }
}
