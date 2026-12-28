//! Turning a catalog entry into a server: plan, preview, approval, install, upgrade.
//!
//! Nothing here runs a package. A server is only saved after an administrator sends back the
//! approval code of the exact command they were shown, and the gateway starts it afterwards.
use super::sync::newer;
use crate::{
    app::Hub,
    bail, crypto,
    error::{
        ApiError, ApiResult,
        anyhow_lite::{Context, Result},
    },
    gateway::{
        config::{Kind, Secrets, ServerConfig, validate},
        store,
    },
    net::ssrf,
};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc, time::Duration};

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Field {
    /// Key to use in `values`.
    pub id: String,
    pub label: String,
    pub description: String,
    pub required: bool,
    pub secret: bool,
    pub default: Option<String>,
    pub choices: Vec<String>,
    /// string, number, boolean or filepath
    pub format: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Dependency {
    pub name: String,
    pub found: Option<String>,
    pub help: String,
}

/// One way to install an entry: a package or a remote address.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Choice {
    pub index: usize,
    /// npm, pypi, oci, nuget, mcpb, streamable-http or sse
    pub kind: String,
    pub source: String,
    pub version: Option<String>,
    pub transport: String,
    /// Why this cannot be installed with one click.
    pub unsupported: Option<String>,
    pub fields: Vec<Field>,
    pub dependencies: Vec<Dependency>,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn list<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}

fn exact_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() < 100
        && v != "latest"
        && v.chars().any(|c| c.is_ascii_digit())
        && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_' | '!'))
}

/// Whether a package can be installed with one click.
pub fn supported(p: &Value) -> std::result::Result<(), String> {
    let (id, kind) = (s(p, "identifier"), s(p, "registryType"));
    let plain = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~')) && !x.starts_with(['-', '.']);
    let base = s(p, "registryBaseUrl").trim_end_matches('/');
    let transport = p["transport"]["type"].as_str().unwrap_or("stdio");
    match kind {
        "npm" => {
            let ok = match id.strip_prefix('@') {
                Some(r) => r.split_once('/').is_some_and(|(a, b)| plain(a) && plain(b)),
                None => plain(id),
            };
            if !ok {
                return Err("the package name is not valid".into());
            }
            if !base.is_empty() && base != "https://registry.npmjs.org" {
                return Err(format!("it comes from another npm registry ({base})"));
            }
        }
        "pypi" => {
            if !plain(id) {
                return Err("the package name is not valid".into());
            }
            if !base.is_empty() && base != "https://pypi.org" {
                return Err(format!("it comes from another Python index ({base})"));
            }
        }
        "nuget" => {
            if !plain(id) {
                return Err("the package name is not valid".into());
            }
        }
        "oci" => {
            if id.is_empty() || id.starts_with(['-', '/']) || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':' | '@')) {
                return Err("the image name is not valid".into());
            }
        }
        "mcpb" => return Err("MCP bundles (.mcpb) are made for desktop apps; add the program by hand".into()),
        k => return Err(format!("{k} packages are not supported")),
    }
    if transport != "stdio" {
        return Err("it starts its own web server; run it yourself and add its address as a remote server".into());
    }
    if kind != "oci" && !exact_version(s(p, "version")) {
        return Err("the registry entry names no exact version".into());
    }
    Ok(())
}

fn field(id: String, label: &str, v: &Value) -> Field {
    Field {
        id,
        label: label.into(),
        description: s(v, "description").chars().take(1000).collect(),
        required: v["isRequired"] == true,
        secret: v["isSecret"] == true,
        default: v["default"].as_str().map(String::from).or_else(|| (!v["default"].is_null()).then(|| v["default"].to_string())),
        choices: list(v, "choices").filter_map(|c| c.as_str().map(String::from)).collect(),
        format: v["format"].as_str().unwrap_or("string").into(),
    }
}

/// An input is either a template with variables, or a value the administrator types.
fn input_fields(out: &mut Vec<Field>, id: String, label: &str, v: &Value) {
    if v["value"].is_string() {
        for (name, var) in v["variables"].as_object().into_iter().flatten() {
            let fid = format!("var:{name}");
            if !out.iter().any(|f| f.id == fid) {
                out.push(field(fid, name, var));
            }
        }
    } else {
        out.push(field(id, label, v));
    }
}
fn arg_label(a: &Value) -> String {
    ["name", "valueHint"].iter().map(|k| s(a, k)).find(|x| !x.is_empty()).unwrap_or("argument").to_string()
}

fn package_fields(p: &Value) -> Vec<Field> {
    let mut f = vec![];
    for e in list(p, "environmentVariables") {
        input_fields(&mut f, format!("env:{}", s(e, "name")), s(e, "name"), e);
    }
    for (group, key) in [("run", "runtimeArguments"), ("arg", "packageArguments")] {
        for (i, a) in list(p, key).enumerate() {
            // A named argument without a value is a switch the publisher always sets.
            let switch = s(a, "type") == "named" && a["value"].is_null() && a["default"].is_null() && a["isRequired"] != true && a["description"].is_null();
            if !switch {
                input_fields(&mut f, format!("{group}:{i}"), &arg_label(a), a);
            }
        }
    }
    f
}
fn remote_fields(r: &Value) -> Vec<Field> {
    let mut f = vec![];
    for (name, var) in r["variables"].as_object().into_iter().flatten() {
        f.push(field(format!("var:{name}"), name, var));
    }
    for h in list(r, "headers") {
        input_fields(&mut f, format!("header:{}", s(h, "name")), s(h, "name"), h);
    }
    f
}

fn dependency(name: &str) -> Dependency {
    let help = match name {
        "npx" => "Install Node.js 20 or newer for all users from https://nodejs.org",
        "uvx" => "Install uv from https://docs.astral.sh/uv/ and make uvx available to the hub's service user",
        "docker" => "Install Docker Engine and give the hub's service user access to it",
        _ => "Install the .NET 10 SDK, which includes dnx",
    };
    Dependency { name: name.into(), found: which::which(name).ok().map(|p| p.display().to_string()), help: help.into() }
}
fn launcher(kind: &str) -> &'static str {
    match kind {
        "npm" => "npx",
        "pypi" => "uvx",
        "oci" => "docker",
        _ => "dnx",
    }
}

pub fn choices(server: &Value) -> Vec<Choice> {
    let mut out = vec![];
    for p in list(server, "packages") {
        let kind = s(p, "registryType");
        let unsupported = supported(p).err();
        out.push(Choice {
            index: out.len(),
            kind: kind.into(),
            source: match kind {
                "npm" => format!("https://www.npmjs.com/package/{}", s(p, "identifier")),
                "pypi" => format!("https://pypi.org/project/{}/", s(p, "identifier")),
                "nuget" => format!("https://www.nuget.org/packages/{}", s(p, "identifier")),
                _ => s(p, "identifier").into(),
            },
            version: p["version"].as_str().map(String::from).or_else(|| s(p, "identifier").rsplit_once(':').map(|x| x.1.to_string())),
            transport: p["transport"]["type"].as_str().unwrap_or("stdio").into(),
            dependencies: if unsupported.is_none() { vec![dependency(launcher(kind))] } else { vec![] },
            fields: package_fields(p),
            unsupported,
        });
    }
    for r in list(server, "remotes") {
        let kind = s(r, "type");
        out.push(Choice {
            index: out.len(),
            kind: kind.into(),
            source: s(r, "url").into(),
            version: None,
            transport: kind.into(),
            unsupported: (!matches!(kind, "streamable-http" | "sse")).then(|| format!("{kind} connections are not supported")),
            fields: remote_fields(r),
            dependencies: vec![],
        });
    }
    out
}

struct Values<'a> {
    given: &'a BTreeMap<String, String>,
    fields: Vec<Field>,
}
impl Values<'_> {
    fn get(&self, id: &str) -> Result<Option<String>> {
        let f = self.fields.iter().find(|f| f.id == id);
        let v = self.given.get(id).filter(|v| !v.is_empty()).cloned().or_else(|| f.and_then(|f| f.default.clone()).filter(|v| !v.is_empty()));
        let Some(f) = f else { return Ok(v) };
        match &v {
            None if f.required => bail!("{} is required", f.label),
            Some(v) if !f.choices.is_empty() && !f.choices.contains(v) => bail!("{} must be one of: {}", f.label, f.choices.join(", ")),
            Some(v) if v.contains(['\0', '\n', '\r']) => bail!("{} must be a single line", f.label),
            _ => Ok(v),
        }
    }
    /// Resolves an input. Returns the value and whether it holds a secret.
    fn input(&self, id: &str, v: &Value) -> Result<Option<(String, bool)>> {
        let Some(template) = v["value"].as_str() else {
            return Ok(self.get(id)?.map(|x| (x, v["isSecret"] == true)));
        };
        let (mut out, mut secret) = (template.to_string(), v["isSecret"] == true);
        for name in v["variables"].as_object().into_iter().flat_map(|m| m.keys()) {
            let hole = format!("{{{name}}}");
            if out.contains(&hole) {
                match self.get(&format!("var:{name}"))? {
                    Some(x) => out = out.replace(&hole, &x),
                    // An optional variable without a value drops the whole input.
                    None => return Ok(None),
                }
                secret |= self.fields.iter().any(|f| f.id == format!("var:{name}") && f.secret);
            }
        }
        Ok(Some((out, secret)))
    }
    fn args(&self, p: &Value, group: &str, key: &str, secrets: &mut Secrets) -> Result<Vec<String>> {
        let mut out = vec![];
        for (i, a) in list(p, key).enumerate() {
            let id = format!("{group}:{i}");
            let named = s(a, "type") == "named";
            let value = self.input(&id, a)?;
            let name = s(a, "name").to_string();
            let value = value.map(|(v, secret)| {
                if secret {
                    let var = format!("{group}-{i}");
                    let hole = format!("{{{var}}}");
                    secrets.variables.insert(var, v);
                    hole
                } else {
                    v
                }
            });
            match (named, value) {
                (true, Some(v)) => out.extend([name, v]),
                (true, None) if !self.fields.iter().any(|f| f.id == id) && a["value"].is_null() => out.push(name),
                (false, Some(v)) => out.push(v),
                _ => {}
            }
        }
        Ok(out)
    }
}

/// The package reference that goes on the command line, always with an exact version.
fn reference(p: &Value) -> String {
    match s(p, "registryType") {
        "oci" => s(p, "identifier").trim_start_matches("docker.io/").to_string(),
        _ => format!("{}@{}", s(p, "identifier"), s(p, "version")),
    }
}

pub fn build(server: &Value, index: usize, given: &BTreeMap<String, String>) -> Result<(Kind, ServerConfig, Secrets)> {
    let packages: Vec<&Value> = list(server, "packages").collect();
    let mut cfg = ServerConfig { lazy: true, ..Default::default() };
    let mut secrets = Secrets::default();
    if let Some(p) = packages.get(index) {
        if let Err(e) = supported(p) {
            bail!("This package cannot be installed with one click: {e}");
        }
        let v = Values { given, fields: package_fields(p) };
        for e in list(p, "environmentVariables") {
            let name = s(e, "name").to_string();
            if let Some((val, secret)) = v.input(&format!("env:{name}"), e)? {
                if secret { &mut secrets.env } else { &mut cfg.env }.insert(name, val);
            }
        }
        let mut run = v.args(p, "run", "runtimeArguments", &mut secrets)?;
        let args = v.args(p, "arg", "packageArguments", &mut secrets)?;
        let kind = s(p, "registryType");
        cfg.command = launcher(kind).into();
        match kind {
            "npm" => {
                run.retain(|a| a != "-y" && a != "--yes");
                run.insert(0, "-y".into());
            }
            "oci" => {
                if run.first().is_some_and(|a| a == "run") {
                    run.remove(0);
                }
                run.retain(|a| !matches!(a.as_str(), "-i" | "--rm" | "--init" | "--interactive"));
                let mut head: Vec<String> =
                    ["run", "-i", "--rm", "--init", "--security-opt", "no-new-privileges", "--pids-limit", "512"].map(String::from).into();
                // Only names go on the command line; docker reads the values from its environment.
                for name in cfg.env.keys().chain(secrets.env.keys()) {
                    head.extend(["-e".into(), name.clone()]);
                }
                head.append(&mut run);
                run = head;
            }
            _ => {}
        }
        run.push(reference(p));
        if kind == "nuget" {
            run.extend(["--yes".into(), "--".into()]);
        }
        run.extend(args);
        cfg.args = run;
        return Ok((Kind::Stdio, cfg, secrets));
    }
    let Some(r) = list(server, "remotes").nth(index - packages.len()) else { bail!("choose how to install this server") };
    let v = Values { given, fields: remote_fields(r) };
    cfg.url = s(r, "url").into();
    cfg.lazy = false;
    for name in r["variables"].as_object().into_iter().flat_map(|m| m.keys()) {
        if let Some(x) = v.get(&format!("var:{name}"))? {
            let secret = v.fields.iter().any(|f| f.id == format!("var:{name}") && f.secret);
            if secret { &mut secrets.variables } else { &mut cfg.variables }.insert(name.clone(), x);
        }
    }
    for h in list(r, "headers") {
        let name = s(h, "name").to_string();
        if let Some((val, secret)) = v.input(&format!("header:{name}"), h)? {
            if secret { &mut secrets.headers } else { &mut cfg.headers }.insert(name, val);
        }
    }
    cfg.oauth = given.get("oauth").is_some_and(|o| o == "true");
    Ok((if s(r, "type") == "sse" { Kind::Sse } else { Kind::Http }, cfg, secrets))
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Preview {
    pub kind: Kind,
    /// The command line, with secrets hidden.
    pub command: Option<String>,
    pub url: Option<String>,
    pub environment: Vec<String>,
    pub headers: Vec<String>,
    pub source: String,
    pub version: String,
    pub warnings: Vec<String>,
    /// Reasons this cannot be installed yet.
    pub problems: Vec<String>,
    /// Send this back to approve exactly what is shown here.
    pub approval: String,
}

/// Quotes an argument for display only; nothing is ever run through a shell.
fn show(arg: &str) -> String {
    if !arg.is_empty() && arg.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@=+,%{}\\".contains(c)) { arg.into() } else { format!("{arg:?}") }
}
pub fn command_line(c: &ServerConfig) -> String {
    std::iter::once(&c.command).chain(&c.args).map(|a| show(a)).collect::<Vec<_>>().join(" ")
}

/// Fills in the plain variables. Secret ones stay as `{name}`.
fn filled(text: String, c: &ServerConfig) -> String {
    c.variables.iter().fold(text, |t, (k, v)| t.replace(&format!("{{{k}}}"), v))
}

fn approval(entry: &str, kind: Kind, c: &ServerConfig, secrets: &Secrets) -> Result<String> {
    // Names of secrets are part of what is approved, values are not shown and so are not.
    let names: Vec<&String> = secrets.env.keys().chain(secrets.headers.keys()).chain(secrets.variables.keys()).collect();
    Ok(crypto::sha256_hex(serde_json::to_vec(&(entry, kind, c, names))?))
}

fn public_client(hub: &Hub) -> Result<reqwest::Client> {
    ssrf::client(ssrf::Policy { allow_lan: false, lan: hub.settings.load().lan_allowlist() }, ssrf::Redirects::Any, Duration::from_secs(8))
}
async fn fetch(hub: &Hub, url: String) -> Result<(u16, Value)> {
    let r = public_client(hub)?.get(url).timeout(Duration::from_secs(15)).send().await?;
    let st = r.status().as_u16();
    Ok((st, r.json().await.unwrap_or(Value::Null)))
}

/// Asks the package's own registry about the exact version.
async fn inspect_package(hub: &Hub, p: &Value, warnings: &mut Vec<String>, problems: &mut Vec<String>) {
    let (id, ver) = (s(p, "identifier"), s(p, "version"));
    let (kind, url) = match s(p, "registryType") {
        "npm" => ("npm", format!("https://registry.npmjs.org/{}/{ver}", id.replace('/', "%2f"))),
        "pypi" => ("PyPI", format!("https://pypi.org/pypi/{id}/{ver}/json")),
        _ => return,
    };
    match fetch(hub, url).await {
        Ok((200, v)) if kind == "npm" => {
            if let Some(d) = v["deprecated"].as_str() {
                warnings.push(format!("The author marked this version as deprecated: {d}"));
            }
            if ["preinstall", "install", "postinstall"].iter().any(|k| v["scripts"][k].is_string()) {
                warnings.push("This package runs an install script when it is downloaded.".into());
            }
        }
        Ok((200, v)) => {
            if v["info"]["yanked"] == true {
                problems.push("PyPI lists this version as withdrawn.".into());
            }
        }
        Ok((404, _)) => problems.push(format!("{kind} has no {id} {ver}.")),
        Ok((st, _)) => warnings.push(format!("{kind} could not confirm this version (HTTP {st}).")),
        Err(e) => warnings.push(format!("{kind} could not confirm this version: {e}")),
    }
}

/// Finds the digest an image tag points to now, so the approved image cannot change later.
pub async fn resolve_digest(hub: &Hub, image: &str) -> Result<String> {
    if image.contains("@sha256:") {
        return Ok(image.to_string());
    }
    let (host, path) = match image.split_once('/') {
        Some((h, rest)) if h.contains(['.', ':']) => (h, rest.to_string()),
        Some(_) => ("registry-1.docker.io", image.to_string()),
        None => ("registry-1.docker.io", format!("library/{image}")),
    };
    let (repo, tag) = path.rsplit_once(':').unwrap_or((&path, "latest"));
    let http = public_client(hub)?;
    let url = format!("https://{host}/v2/{repo}/manifests/{tag}");
    let get = |token: Option<String>| {
        let mut r = http.head(&url).timeout(Duration::from_secs(15)).header(
            "accept",
            "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json",
        );
        if let Some(t) = token {
            r = r.bearer_auth(t);
        }
        r.send()
    };
    let mut res = get(None).await?;
    if res.status().as_u16() == 401 {
        let ask = res.headers().get("www-authenticate").and_then(|v| v.to_str().ok()).context("the image registry refused access")?.to_string();
        let part = |k: &str| regex::Regex::new(&format!("{k}=\"([^\"]*)\"")).ok()?.captures(&ask).map(|c| c[1].to_string());
        let mut u = url::Url::parse(&part("realm").context("the image registry needs a sign-in")?)?;
        u.query_pairs_mut().append_pair("scope", &format!("repository:{repo}:pull"));
        if let Some(svc) = part("service") {
            u.query_pairs_mut().append_pair("service", &svc);
        }
        let t: Value = http.get(u).timeout(Duration::from_secs(15)).send().await?.json().await?;
        res = get(t["token"].as_str().or(t["access_token"].as_str()).map(String::from)).await?;
    }
    if !res.status().is_success() {
        bail!("the image registry answered HTTP {}", res.status());
    }
    let d = res
        .headers()
        .get("docker-content-digest")
        .and_then(|v| v.to_str().ok())
        .filter(|d| d.starts_with("sha256:"))
        .context("the image registry sent no digest")?;
    Ok(format!("{image}@{d}"))
}

/// Everything needed to install, ready to be shown or saved.
pub struct Ready {
    pub kind: Kind,
    pub config: ServerConfig,
    pub secrets: Secrets,
    pub preview: Preview,
}

pub async fn prepare(hub: &Hub, server: &Value, index: usize, values: &BTreeMap<String, String>) -> Result<Ready> {
    let (kind, mut config, secrets) = build(server, index, values)?;
    let (mut warnings, mut problems) = (vec![], vec![]);
    let package = list(server, "packages").nth(index);
    if let Some(p) = package {
        inspect_package(hub, p, &mut warnings, &mut problems).await;
        let dep = dependency(&config.command);
        if dep.found.is_none() {
            problems.push(format!("{} was not found on this machine. {}.", dep.name, dep.help));
        }
        if s(p, "registryType") == "oci" {
            pin_image(hub, &mut config, &reference(p), &mut warnings).await;
            if dep.found.is_some() {
                problems.extend(docker_ready().await);
            }
        }
    }
    if let Err(e) = validate(kind, &config, &secrets, &hub.settings.load()) {
        problems.push(e.to_string());
    }
    let name = s(server, "name");
    Ok(Ready {
        preview: Preview {
            kind,
            command: (kind == Kind::Stdio).then(|| filled(command_line(&config), &config)),
            url: (kind != Kind::Stdio).then(|| filled(config.url.clone(), &config)),
            environment: config.env.keys().chain(secrets.env.keys()).cloned().collect(),
            headers: config.headers.keys().chain(secrets.headers.keys()).cloned().collect(),
            source: choices(server).get(index).map(|c| c.source.clone()).unwrap_or_default(),
            version: package.and_then(|p| p["version"].as_str()).unwrap_or(s(server, "version")).into(),
            warnings,
            problems,
            approval: approval(name, kind, &config, &secrets)?,
        },
        kind,
        config,
        secrets,
    })
}

async fn pin_image(hub: &Hub, config: &mut ServerConfig, image: &str, warnings: &mut Vec<String>) {
    match resolve_digest(hub, image).await {
        Ok(pinned) => {
            if let Some(a) = config.args.iter_mut().find(|a| *a == image) {
                *a = pinned;
            }
        }
        Err(e) => warnings.push(format!("The image could not be pinned to a digest, so its tag may change later: {e}")),
    }
}

async fn docker_ready() -> Option<String> {
    let run = tokio::process::Command::new("docker")
        .args(["version", "--format", "{{.Server.Version}}"])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(Duration::from_secs(5), run).await {
        Ok(Ok(o)) if o.status.success() => None,
        Ok(Ok(o)) => {
            Some(format!("Docker is installed but not usable by the hub: {}", String::from_utf8_lossy(&o.stderr).trim().chars().take(200).collect::<String>()))
        }
        _ => Some("Docker is installed but does not answer.".into()),
    }
}

pub async fn entry(hub: &Hub, registry: &str, name: &str) -> ApiResult<Value> {
    let d: Option<String> =
        sqlx::query_scalar("SELECT data FROM catalog WHERE registry_id=? AND name=?").bind(registry).bind(name).fetch_optional(&hub.db).await?;
    Ok(serde_json::from_str(&d.ok_or_else(|| ApiError::not_found("Catalog entry"))?)?)
}

pub struct Update {
    pub server_id: String,
    pub server_name: String,
    pub registry_id: String,
    pub registry_name: String,
    pub installed: String,
    pub latest: String,
    pub data: Value,
}

/// Installed servers whose catalog entry has a newer version.
pub async fn updates(hub: &Hub) -> Result<Vec<Update>> {
    type Row = (String, String, String, String, String, String, String);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT s.id,s.name,c.registry_id,c.name,coalesce(s.installed_version,''),c.version,c.data
         FROM servers s JOIN catalog c ON c.registry_id=s.registry_id AND c.name=s.registry_name
         WHERE c.version<>coalesce(s.installed_version,'') ORDER BY s.name",
    )
    .fetch_all(&hub.db)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|r| newer(&r.5, &r.4))
        .filter_map(|r| {
            Some(Update {
                server_id: r.0,
                server_name: r.1,
                registry_id: r.2,
                registry_name: r.3,
                installed: r.4,
                latest: r.5,
                data: serde_json::from_str(&r.6).ok()?,
            })
        })
        .collect())
}

/// Works out the upgraded configuration: the same settings with the new package version or address.
pub async fn prepare_upgrade(hub: &Hub, id: &str) -> ApiResult<(Ready, Update)> {
    let u = updates(hub).await?.into_iter().find(|u| u.server_id == id).ok_or_else(|| ApiError::conflict("This server is already up to date"))?;
    let (kind, config): (String, String) = sqlx::query_as("SELECT kind,config FROM servers WHERE id=?").bind(id).fetch_one(&hub.db).await?;
    let kind: Kind = serde_json::from_value(kind.into())?;
    let mut config: ServerConfig = serde_json::from_str(&config)?;
    let secrets = store::secrets(hub, id).await?;
    let (mut warnings, mut problems) = (vec![], vec![]);
    let mut source = config.url.clone();
    if kind == Kind::Stdio {
        // The same package as now, whatever else the entry offers.
        let current = crate::gateway::config::package_of(&config.command, &config.args).unwrap_or_default();
        let p = list(&u.data, "packages").find(|p| {
            supported(p).is_ok() && launcher(s(p, "registryType")) == config.command && {
                let r = reference(p);
                crate::gateway::config::package_of(&config.command, &if config.command == "docker" { vec!["run".into(), r] } else { vec![r] })
                    .is_some_and(|x| x == current)
            }
        });
        let Some(p) = p else {
            return Err(ApiError::conflict("The new version uses a different package. Install it from the marketplace as a new server."));
        };
        let new = reference(p);
        let slot = config.args.iter().position(|a| {
            let one = if config.command == "docker" { vec!["run".to_string(), a.clone()] } else { vec![a.clone()] };
            !a.starts_with('-') && crate::gateway::config::package_of(&config.command, &one).is_some_and(|x| x == current)
        });
        let Some(slot) = slot else { return Err(ApiError::conflict("The package was not found in this server's command")) };
        config.args[slot] = new.clone();
        source = choices(&u.data)
            .iter()
            .find(|c| c.version.as_deref() == p["version"].as_str() && c.kind == s(p, "registryType"))
            .map(|c| c.source.clone())
            .unwrap_or_default();
        inspect_package(hub, p, &mut warnings, &mut problems).await;
        if config.command == "docker" {
            pin_image(hub, &mut config, &new, &mut warnings).await;
        }
        for f in package_fields(p).iter().filter(|f| f.required && f.default.is_none()) {
            if let Some(name) = f.id.strip_prefix("env:")
                && !config.env.contains_key(name)
                && !secrets.env.contains_key(name)
            {
                problems.push(format!("The new version needs {name}. Add it to the server first."));
            }
        }
    } else if !list(&u.data, "remotes").any(|r| s(r, "url").trim_end_matches('/') == config.url.trim_end_matches('/')) {
        warnings.push("The publisher now lists a different address. The current one is kept; edit the server to change it.".into());
    }
    if let Err(e) = validate(kind, &config, &secrets, &hub.settings.load()) {
        problems.push(e.to_string());
    }
    let preview = Preview {
        kind,
        command: (kind == Kind::Stdio).then(|| filled(command_line(&config), &config)),
        url: (kind != Kind::Stdio).then(|| filled(config.url.clone(), &config)),
        environment: config.env.keys().chain(secrets.env.keys()).cloned().collect(),
        headers: config.headers.keys().chain(secrets.headers.keys()).cloned().collect(),
        source,
        version: u.latest.clone(),
        warnings,
        problems,
        approval: approval(&format!("{id}:{}", u.latest), kind, &config, &secrets)?,
    };
    Ok((Ready { kind, config, secrets, preview }, u))
}

/// Upgrades and starts the new version. Returns to the old one when it does not start.
pub async fn upgrade(hub: &Arc<Hub>, id: &str, ready: Ready, version: &str, by: &str) -> ApiResult<usize> {
    if let Some(p) = ready.preview.problems.first() {
        return Err(ApiError::conflict(p.clone()));
    }
    store::update(hub, id, ready.kind, &ready.config, &ready.secrets, Some(version), by).await?;
    hub.gateway.reload().await?;
    match hub.gateway.discover(id).await {
        Ok(n) => Ok(n),
        Err(e) => {
            store::rollback(hub, id, by).await?;
            hub.gateway.reload().await?;
            Err(ApiError::upstream(format!("Version {version} did not start, so the earlier version was restored: {e}")))
        }
    }
}

pub async fn auto_upgrade(hub: &Arc<Hub>) {
    for u in updates(hub).await.unwrap_or_default() {
        // One failed attempt per version is enough.
        let tag = format!("{} {}", u.server_id, u.latest);
        let tried: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action='server.auto_upgrade' AND target=?")
            .bind(&tag)
            .fetch_one(&hub.db)
            .await
            .unwrap_or(1);
        if tried > 0 {
            continue;
        }
        let r = match prepare_upgrade(hub, &u.server_id).await {
            Ok((ready, _)) => upgrade(hub, &u.server_id, ready, &u.latest, "automatic upgrade").await,
            Err(e) => Err(e),
        };
        let (ok, detail) = match r {
            Ok(_) => (true, format!("{} upgraded from {} to {}", u.server_name, u.installed, u.latest)),
            Err(e) => (false, format!("{}: {e}", u.server_name)),
        };
        hub.audit(None, "server.auto_upgrade", &tag, &detail, None, ok).await;
        let _ = hub.events.send(crate::gateway::Event::Notice { level: if ok { "info" } else { "warn" }, message: detail });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vals(v: &[(&str, &str)]) -> BTreeMap<String, String> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn npm_plan() {
        let e = json!({"packages": [{"registryType": "npm", "identifier": "@a/b", "version": "1.2.3", "transport": {"type": "stdio"},
            "runtimeArguments": [{"type": "named", "name": "-y"}],
            "packageArguments": [{"type": "positional", "value": "serve"}, {"type": "named", "name": "--root", "description": "folder", "isRequired": true}, {"type": "named", "name": "--opt", "description": "d"}],
            "environmentVariables": [{"name": "TOKEN", "isRequired": true, "isSecret": true}, {"name": "MODE", "default": "fast", "choices": ["fast", "slow"]}]}]});
        assert!(build(&e, 0, &vals(&[])).is_err());
        let (k, c, s) = build(&e, 0, &vals(&[("env:TOKEN", "t"), ("arg:1", "/data")])).unwrap();
        assert_eq!(k, Kind::Stdio);
        assert_eq!(command_line(&c), "npx -y @a/b@1.2.3 serve --root /data");
        assert_eq!((s.env["TOKEN"].as_str(), c.env["MODE"].as_str()), ("t", "fast"));
        assert!(build(&e, 0, &vals(&[("env:TOKEN", "t"), ("arg:1", "/d"), ("env:MODE", "x")])).is_err());
    }

    #[test]
    fn docker_env_stays_off_the_command_line() {
        let e = json!({"packages": [{"registryType": "oci", "identifier": "docker.io/a/b:1.0", "environmentVariables": [{"name": "K", "isSecret": true}]}]});
        let (_, c, s) = build(&e, 0, &vals(&[("env:K", "hunter2")])).unwrap();
        assert!(!command_line(&c).contains("hunter2") && command_line(&c).ends_with("-e K a/b:1.0"));
        assert_eq!(s.env["K"], "hunter2");
    }

    #[test]
    fn remote_templates() {
        let e = json!({"remotes": [{"type": "streamable-http", "url": "https://{tenant}.example.com/mcp", "variables": {"tenant": {"isRequired": true}},
            "headers": [{"name": "Authorization", "value": "Bearer {key}", "variables": {"key": {"isSecret": true, "isRequired": true}}}]}]});
        let (k, c, s) = build(&e, 0, &vals(&[("var:tenant", "acme"), ("var:key", "abc")])).unwrap();
        assert_eq!((k, c.variables["tenant"].as_str(), s.headers["Authorization"].as_str()), (Kind::Http, "acme", "Bearer abc"));
    }

    #[test]
    fn refuses_odd_packages() {
        for p in [
            json!({"registryType": "npm", "identifier": "a", "version": "latest"}),
            json!({"registryType": "npm", "identifier": "--call=x", "version": "1.0.0"}),
            json!({"registryType": "npm", "identifier": "a", "version": "1.0.0", "registryBaseUrl": "https://evil.example"}),
            json!({"registryType": "oci", "identifier": "-v/:/x"}),
            json!({"registryType": "pypi", "identifier": "a", "version": "1.0", "transport": {"type": "sse"}}),
            json!({"registryType": "mcpb", "identifier": "https://x/y.mcpb", "version": "1.0.0"}),
        ] {
            assert!(supported(&p).is_err(), "{p}");
        }
    }

    #[test]
    fn approval_covers_the_command() {
        let c = |a: &str| ServerConfig { command: "npx".into(), args: vec![a.into()], ..Default::default() };
        let f = |c: &ServerConfig| approval("x", Kind::Stdio, c, &Secrets::default()).unwrap();
        assert_ne!(f(&c("a@1.0.0")), f(&c("a@1.0.1")));
    }
}
