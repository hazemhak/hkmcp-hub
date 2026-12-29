//! What a connected server looks like, and the checks it must pass before it can run.
use crate::{
    bail,
    error::anyhow_lite::{Context, Result},
    settings::Settings,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A local program: npx, uvx, docker or an executable.
    Stdio,
    /// Streamable HTTP.
    Http,
    /// The older HTTP + SSE transport.
    Sse,
    /// A REST API described by hand or by an OpenAPI document.
    Rest,
    /// A service that is part of the hub: the SSH or the Windows Manager.
    Native,
}
impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
            Self::Sse => "sse",
            Self::Rest => "rest",
            Self::Native => "native",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Isolation {
    /// Every client shares the server's connections.
    #[default]
    Shared,
    /// Each client session gets its own connection (and process, for local servers).
    Session,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    pub command: String,
    pub args: Vec<String>,
    /// Plain environment variables. Put credentials in `secrets.env`.
    pub env: BTreeMap<String, String>,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    /// Values for `{name}` placeholders in the address, headers and arguments.
    pub variables: BTreeMap<String, String>,
    /// Sign in with OAuth before connecting.
    pub oauth: bool,
    pub oauth_client_id: String,
    pub oauth_scopes: Vec<String>,
    /// Several MCP servers behind one sign-in, by short name. The hub offers their tools as one server, with the
    /// short name in front of each. `url` is then only the address the sign-in is for.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub services: BTreeMap<String, String>,
    /// Address of the OpenAPI document this server was made from.
    pub openapi_url: String,
    pub operations: Vec<RestOperation>,
    pub allow_lan: bool,
    /// Start on first use instead of at hub startup.
    pub lazy: bool,
    pub isolation: Isolation,
    /// Parallel connections for shared servers.
    pub pool_size: u32,
    /// Overrides the default tool prefix. An empty string means no prefix.
    pub prefix: Option<String>,
    pub connect_timeout_secs: Option<u64>,
    pub call_timeout_secs: Option<u64>,
    pub idle_shutdown_secs: Option<u64>,
    pub max_concurrency: Option<u32>,
}

/// Credentials, encrypted at rest and never returned by the API.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Secrets {
    pub env: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub variables: BTreeMap<String, String>,
    pub oauth_client_secret: String,
}
impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secrets([redacted])")
    }
}
impl Secrets {
    pub fn values(&self) -> impl Iterator<Item = &String> {
        self.env
            .values()
            .chain(self.headers.values())
            .chain(self.variables.values())
            .chain(std::iter::once(&self.oauth_client_secret))
            .filter(|v| !v.is_empty())
    }
    pub fn is_empty(&self) -> bool {
        self.values().next().is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RestOperation {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub method: String,
    /// Path with `{parameter}` placeholders, relative to the server's address.
    pub path: String,
    #[serde(default)]
    pub parameters: Vec<RestParameter>,
    /// JSON Schema of the request body, when the operation takes one.
    #[serde(default)]
    pub body: Option<serde_json::Value>,
    #[serde(default)]
    pub body_required: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RestParameter {
    pub name: String,
    /// path, query or header
    #[serde(rename = "in")]
    pub location: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub schema: serde_json::Value,
}

pub fn slugify(name: &str) -> String {
    let mut s: String = name.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    let s: String = s.trim_matches('-').chars().take(32).collect();
    s.trim_end_matches('-').to_string()
}

/// Replaces `{name}` with a variable or secret variable. Unknown placeholders are an error.
pub fn expand(template: &str, cfg: &ServerConfig, secrets: &Secrets) -> Result<String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let end = tail.find('}').filter(|e| *e > 0 && tail[..*e].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')));
        match end {
            Some(e) => {
                let name = &tail[..e];
                match secrets.variables.get(name).or_else(|| cfg.variables.get(name)) {
                    Some(v) => out.push_str(v),
                    None => bail!("no value for {{{name}}}"),
                }
                rest = &tail[e + 1..];
            }
            None => {
                out.push('{');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

fn glob(pattern: &str, value: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == value;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !value.starts_with(first) || value.len() < first.len() + last.len() || !value.ends_with(last) {
        return false;
    }
    let mut mid = &value[first.len()..value.len() - last.len()];
    for p in &parts[1..parts.len() - 1] {
        match mid.find(p) {
            Some(i) => mid = &mid[i + p.len()..],
            None => return false,
        }
    }
    true
}

/// The program's bare name: `C:\x\npx.CMD` becomes `npx`.
fn program(command: &str) -> String {
    let base = command.rsplit(['/', '\\']).next().unwrap_or(command).to_lowercase();
    for ext in [".exe", ".cmd", ".bat"] {
        if let Some(b) = base.strip_suffix(ext) {
            return b.to_string();
        }
    }
    base
}

/// The package a launcher command would fetch, without its version.
pub fn package_of(command: &str, args: &[String]) -> Option<String> {
    let name = |s: &str| {
        let cut = s.char_indices().skip(1).find(|(_, c)| *c == '@').map_or(s.len(), |(i, _)| i);
        let s = &s[..cut];
        s.split(['=', '[', '<', '>', '~', '!']).next().unwrap_or(s).to_string()
    };
    match program(command).as_str() {
        "npx" => {
            let mut it = args.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "-p" | "--package" => return it.next().map(|s| name(s)),
                    a if a.starts_with("--package=") => return Some(name(&a[10..])),
                    a if a.starts_with('-') => {}
                    a => return Some(name(a)),
                }
            }
            None
        }
        "uvx" => {
            let mut it = args.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--from" => return it.next().map(|s| name(s)),
                    a if a.starts_with("--from=") => return Some(name(&a[7..])),
                    "--with" | "--python" | "-p" | "--index-url" | "--index" => {
                        it.next();
                    }
                    a if a.starts_with('-') => {}
                    a => return Some(name(a)),
                }
            }
            None
        }
        "docker" => docker_image(args).map(|i| {
            let i = i.split('@').next().unwrap_or(&i).to_string();
            match i.rfind(':') {
                Some(p) if !i[p..].contains('/') => i[..p].to_string(),
                _ => i,
            }
        }),
        _ => None,
    }
}

/// Every package the command would install, for the allowlist.
fn packages_of(command: &str, args: &[String]) -> Vec<String> {
    let mut found: Vec<String> = package_of(command, args).into_iter().collect();
    let more: &[&str] = match program(command).as_str() {
        "npx" => &["-p", "--package"],
        "uvx" => &["--from", "--with", "--with-editable", "-w"],
        "uv" => {
            // `uv tool run <package>` is the long form of uvx.
            if let Some(i) = args.windows(2).position(|w| w[0] == "tool" && w[1] == "run") {
                found.extend(packages_of("uvx", &args[i + 2..]));
            }
            &["--with", "--with-editable", "-w"]
        }
        _ => &[],
    };
    for (i, a) in args.iter().enumerate() {
        let (k, v) = a.split_once('=').map_or((a.as_str(), args.get(i + 1).map(String::as_str)), |(k, v)| (k, Some(v)));
        if more.contains(&k) {
            found.extend(v.unwrap_or("").split(',').filter_map(|p| package_of("npx", &[p.trim().to_string()])));
        }
    }
    found
}

/// `docker run` flags this hub accepts, with whether they take a value.
const DOCKER_FLAGS: &[(&str, bool)] = &[
    ("-i", false),
    ("--interactive", false),
    ("--rm", false),
    ("--init", false),
    ("--read-only", false),
    ("-e", true),
    ("--env", true),
    ("-v", true),
    ("--volume", true),
    ("--mount", true),
    ("--name", true),
    ("-w", true),
    ("--workdir", true),
    ("-m", true),
    ("--memory", true),
    ("--cpus", true),
    ("--pids-limit", true),
    ("--entrypoint", true),
    ("--platform", true),
    ("--pull", true),
    ("--network", true),
    ("-u", true),
    ("--user", true),
    ("--cap-drop", true),
    ("--security-opt", true),
    ("--tmpfs", true),
    ("--label", true),
    ("-l", true),
    ("--add-host", true),
    ("-p", true),
    ("--publish", true),
    ("--dns", true),
];

fn docker_split(args: &[String]) -> Result<(Vec<(String, String)>, Option<String>)> {
    if args.first().map(String::as_str) != Some("run") {
        bail!("only \"docker run\" is allowed");
    }
    let mut flags = Vec::new();
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        if !a.starts_with('-') {
            return Ok((flags, Some(a.clone())));
        }
        let (k, inline) = match a.split_once('=') {
            Some((k, v)) => (k, Some(v.to_string())),
            None => (a.as_str(), None),
        };
        let Some((_, takes)) = DOCKER_FLAGS.iter().find(|(f, _)| *f == k) else {
            bail!("docker option {k} is not allowed");
        };
        let v = match (takes, inline) {
            (true, Some(v)) => v,
            (true, None) => it.next().cloned().context(format!("docker option {k} needs a value"))?,
            (false, _) => String::new(),
        };
        flags.push((k.to_string(), v));
    }
    Ok((flags, None))
}
pub fn docker_image(args: &[String]) -> Option<String> {
    docker_split(args).ok()?.1
}

fn check_docker(args: &[String]) -> Result<()> {
    let (flags, image) = docker_split(args)?;
    if image.is_none() {
        bail!("the docker command names no image");
    }
    for (k, v) in &flags {
        let low = v.to_lowercase().replace('\\', "/");
        match k.as_str() {
            "--network" if low == "host" || low.starts_with("container:") => {
                bail!("docker host networking is not allowed")
            }
            "--security-opt" if !low.starts_with("no-new-privileges") => {
                bail!("docker --security-opt only accepts no-new-privileges")
            }
            "-v" | "--volume" | "--mount" => {
                let source = if k == "--mount" {
                    low.split(',').find_map(|p| p.strip_prefix("source=").or_else(|| p.strip_prefix("src="))).unwrap_or("").to_string()
                } else if low.starts_with(|c: char| c.is_ascii_alphabetic()) && low.as_bytes().get(1) == Some(&b':') {
                    low[..2].to_string() + low[2..].split(':').next().unwrap_or("")
                } else {
                    low.split(':').next().unwrap_or("").to_string()
                };
                if source.split('/').any(|s| s == "..") {
                    bail!("docker volume sources cannot contain ..");
                }
                let s = source.trim_end_matches('/');
                let system =
                    ["/etc", "/proc", "/sys", "/dev", "/boot", "/root", "/run", "/var/run", "/var/lib", "/var", "/usr", "/bin", "/sbin", "/lib", "/home"];
                let is_root = source.starts_with('/') && s.is_empty() || s.len() == 2 && s.ends_with(':');
                if low.contains("docker.sock") || low.contains("docker_engine") || low.contains("containerd") {
                    bail!("mounting the Docker socket is not allowed");
                }
                if is_root
                    || system.contains(&s)
                    || ["/etc/", "/proc/", "/sys/", "/dev/", "/run/", "/var/run/", "/root/", "/var/lib/"].iter().any(|p| s.starts_with(p))
                {
                    bail!("mounting {source} into a container is not allowed");
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Programs that run whatever text they are given. They are refused even when they are on the allowlist.
const SHELLS: &[&str] = &[
    "sh",
    "bash",
    "dash",
    "zsh",
    "fish",
    "ksh",
    "csh",
    "tcsh",
    "ash",
    "busybox",
    "cmd",
    "powershell",
    "pwsh",
    "wscript",
    "cscript",
    "mshta",
    "sudo",
    "su",
    "env",
    "xargs",
];

/// Options that make an interpreter or launcher run code from its command line, or change what it loads.
fn check_inline_code(program_name: &str, args: &[String]) -> Result<()> {
    let program = program_name;
    if matches!(program, "uv" | "uvx") {
        // These start another program that is named somewhere in their arguments.
        for (i, a) in args.iter().enumerate() {
            let inner = self::program(a);
            if SHELLS.contains(&inner.as_str()) {
                bail!("{program} may not start {a}");
            }
            if inner.starts_with("python") && !a.starts_with('-') {
                check_inline_code("python", &args[i + 1..])?;
            }
        }
        return Ok(());
    }
    let bad: &[&str] = match program {
        "node" => &["-e", "--eval", "-p", "--print", "-pe", "-r", "--require", "--import", "--loader", "--experimental-loader", "--inspect", "--inspect-brk"],
        "python" | "python3" => &["-c"],
        _ => &[],
    };
    // Options followed by a value, which must not be taken for the program's own name.
    let with_value: &[&str] = match program {
        "node" => &["-C", "--conditions", "--env-file", "--env-file-if-exists", "--title", "--test-reporter"],
        "python" | "python3" => &["-W", "-X", "--check-hash-based-pycs"],
        "npx" => &["-p", "--package", "--registry", "--cache"],
        _ => &[],
    };
    let mut args = args.iter();
    while let Some(a) = args.next() {
        if !a.starts_with('-') || a == "--" {
            break;
        }
        if with_value.contains(&a.as_str()) {
            args.next();
            continue;
        }
        let key = a.split('=').next().unwrap_or(a);
        // npx accepts shortened options and guesses which ones have a value, so only known ones pass.
        const NPX: &[&str] = &[
            "-y",
            "--yes",
            "-q",
            "--quiet",
            "--silent",
            "--package",
            "--registry",
            "--cache",
            "--offline",
            "--prefer-offline",
            "--prefer-online",
            "--ignore-scripts",
        ];
        if program == "npx" && !NPX.contains(&key) {
            bail!("the npx option {key} is not allowed before the package name");
        }
        if bad.contains(&key) || (program.starts_with("python") && a.starts_with("-c")) {
            bail!("{program} {key} runs code from the command line and is not allowed");
        }
    }
    Ok(())
}

/// Variables that would let configuration inject code into an otherwise allowed program.
const BLOCKED_ENV: &[&str] =
    &["NODE_OPTIONS", "PYTHONSTARTUP", "BASH_ENV", "ENV", "PATH", "HKMCP_MASTER_KEY", "NPM_CONFIG_SCRIPT_SHELL", "NPM_CONFIG_NODE_OPTIONS"];

/// Checks everything that decides whether this configuration may run at all.
pub fn validate(kind: Kind, cfg: &ServerConfig, secrets: &Secrets, s: &Settings) -> Result<()> {
    for a in cfg.args.iter().chain([&cfg.command]) {
        if a.contains('\0') {
            bail!("arguments cannot contain NUL");
        }
    }
    for k in cfg.env.keys().chain(secrets.env.keys()) {
        let ok = !k.is_empty() && !k.starts_with(|c: char| c.is_ascii_digit()) && k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
        if !ok {
            bail!("\"{k}\" is not a valid environment variable name");
        }
        let up = k.to_ascii_uppercase().replace('-', "_");
        if BLOCKED_ENV.contains(&up.as_str()) || up.starts_with("LD_") || up.starts_with("DYLD_") {
            bail!("the environment variable {k} is not allowed");
        }
    }
    let names: BTreeSet<_> = cfg.headers.keys().chain(secrets.headers.keys()).collect();
    for h in names {
        if http::HeaderName::try_from(h.as_str()).is_err() {
            bail!("\"{h}\" is not a valid header name");
        }
        if ["host", "content-length", "transfer-encoding", "connection", "mcp-session-id", "content-type", "accept"].contains(&h.to_lowercase().as_str()) {
            bail!("the header {h} is set by the hub");
        }
    }
    if let Some(p) = &cfg.prefix
        && !p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        bail!("a tool prefix may only use letters, digits, - and _");
    }
    if cfg.pool_size > 32 {
        bail!("the pool can hold at most 32 connections");
    }
    match kind {
        Kind::Native => bail!("this kind of server is part of the hub and cannot be added"),
        Kind::Stdio => {
            check_command(&cfg.command, s)?;
            let prog = program(&cfg.command);
            // Checked as they will run, with every variable filled in.
            let args = cfg.args.iter().map(|a| expand(a, cfg, secrets)).collect::<Result<Vec<String>>>()?;
            check_inline_code(&prog, &args)?;
            if prog == "docker" {
                check_docker(&args)?;
            }
            for pkg in packages_of(&cfg.command, &args) {
                let list = &s.security.allowed_packages;
                if !list.is_empty() && !list.iter().any(|p| glob(p, &pkg)) {
                    bail!("the package {pkg} is not on the allowed packages list (Settings, Security)");
                }
            }
        }
        Kind::Http | Kind::Sse | Kind::Rest => {
            let u = url::Url::parse(&expand(&cfg.url, cfg, secrets)?).context("Address")?;
            super::policy(cfg, s).check_url(&u)?;
            if !u.username().is_empty() || u.password().is_some() {
                bail!("put credentials in a header, not in the address");
            }
            if !cfg.services.is_empty() && kind != Kind::Http {
                bail!("only Streamable HTTP servers can be combined");
            }
            for (name, address) in &cfg.services {
                if name.is_empty() || name.len() > 16 || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) {
                    bail!("short names of services use 1 to 16 small letters or digits: \"{name}\"");
                }
                super::policy(cfg, s).check_url(&url::Url::parse(address).context("Address")?)?;
            }
            for (k, v) in cfg.headers.iter().chain(&secrets.headers) {
                if http::HeaderValue::from_str(&expand(v, cfg, secrets)?).is_err() {
                    bail!("the value of header {k} has characters that are not allowed");
                }
            }
            if kind == Kind::Rest {
                if cfg.operations.is_empty() {
                    bail!("add at least one operation");
                }
                let mut seen = BTreeSet::new();
                for o in &cfg.operations {
                    if o.name.is_empty() || o.name.len() > 64 || !o.name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
                        bail!("operation names use 1 to 64 letters, digits, - or _: \"{}\"", o.name);
                    }
                    if !seen.insert(&o.name) {
                        bail!("two operations are named {}", o.name);
                    }
                    if !["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"].contains(&o.method.as_str()) {
                        bail!("operation {} has an unknown method", o.name);
                    }
                    if !o.path.starts_with('/') {
                        bail!("the path of {} must start with /", o.name);
                    }
                    if let Some(p) = o.parameters.iter().find(|p| !["path", "query", "header"].contains(&p.location.as_str())) {
                        bail!("parameter {} of {} must be in path, query or header", p.name, o.name);
                    }
                }
            }
        }
    }
    Ok(())
}

/// A bare name must be on the allowlist. A path must be listed in full.
pub fn check_command(command: &str, s: &Settings) -> Result<()> {
    if command.trim().is_empty() {
        bail!("enter a command");
    }
    let allowed = &s.security.allowed_commands;
    if SHELLS.contains(&program(command).as_str()) {
        bail!("{command} runs any command it is given, so the hub never starts it");
    }
    let is_path = command.contains(['/', '\\']);
    let ok = if is_path {
        allowed.iter().any(|a| a == command)
    } else {
        let p = program(command);
        allowed.iter().any(|a| a.eq_ignore_ascii_case(command) || (!a.contains(['/', '\\']) && a.eq_ignore_ascii_case(&p)))
    };
    if !ok {
        bail!("{command} is not on the allowed commands list (Settings, Security)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stdio(cmd: &str, args: &[&str]) -> Result<()> {
        let c = ServerConfig { command: cmd.into(), args: args.iter().map(|s| s.to_string()).collect(), ..Default::default() };
        validate(Kind::Stdio, &c, &Secrets::default(), &Settings::default())
    }

    #[test]
    fn variables_and_extra_packages_are_checked() {
        let mut s = Settings::default();
        s.security.allowed_packages = vec!["good*".into()];
        let run = |cmd: &str, args: &[&str], var: &str| {
            let mut c = ServerConfig { command: cmd.into(), args: args.iter().map(|s| s.to_string()).collect(), ..Default::default() };
            c.variables.insert("v".into(), var.into());
            validate(Kind::Stdio, &c, &Secrets::default(), &s)
        };
        assert!(run("npx", &["-y", "good-server@1", "evil"], "").is_ok(), "arguments of the server are its own");
        assert!(run("uvx", &["--with", "good-extra", "good-server"], "").is_ok());
        assert!(run("npx", &["-p", "good@1", "-p", "evil@1", "x"], "").is_err());
        assert!(run("uvx", &["--with=evil", "good"], "").is_err());
        assert!(run("uv", &["tool", "run", "evil"], "").is_err());
        assert!(run("npx", &["{v}", "id"], "-c").is_err());
        assert!(run("npx", &["-y", "{v}"], "evil").is_err());
    }

    #[test]
    fn command_allowlist() {
        assert!(stdio("npx", &["-y", "a@1"]).is_ok());
        assert!(stdio("npx.cmd", &["-y", "a@1"]).is_ok());
        assert!(stdio("uv", &["--directory", "/srv/x", "run", "python", "server.py"]).is_ok());
        let mut open = Settings::default();
        open.security.allowed_commands.extend(["bash", "/bin/sh", "C:\\Windows\\System32\\cmd.exe"].map(String::from));
        for c in ["bash", "/bin/sh", "C:\\Windows\\System32\\cmd.exe"] {
            assert!(check_command(c, &open).is_err(), "{c} is refused even when listed");
        }
        for (c, a) in [
            ("bash", &["-c", "id"][..]),
            ("/tmp/npx", &["x"]),
            ("../npx", &["x"]),
            ("node", &["-e", "1"]),
            ("node", &["--require=/tmp/x.js", "a.js"]),
            ("python3", &["-c", "1"]),
            ("npx", &["-c", "id"]),
            ("npx", &["-y", "-p", "a@1", "-c", "id"]),
            ("npx", &["--foo", "x", "--cal", "id"]),
            ("python3", &["-W", "ignore", "-c", "1"]),
            ("node", &["-C", "x", "-e", "1"]),
            ("uv", &["run", "bash", "-c", "id"]),
            ("uv", &["run", "python", "-c", "1"]),
            ("", &[]),
        ] {
            assert!(stdio(c, a).is_err(), "{c} {a:?}");
        }
    }

    #[test]
    fn docker_rules() {
        assert!(stdio("docker", &["run", "-i", "--rm", "-e", "A", "-v", "/srv/data:/data", "img:1"]).is_ok());
        for a in [
            &["run", "--privileged", "img"][..],
            &["run", "-v", "/var/run/docker.sock:/s", "img"],
            &["run", "-v", "/:/host", "img"],
            &["run", "-v", "/srv/../etc:/x", "img"],
            &["run", "--volume=/etc:/x", "img"],
            &["run", "--mount", "type=bind,source=/etc,target=/x", "img"],
            &["run", "--network", "host", "img"],
            &["run", "--pid=host", "img"],
            &["run", "--security-opt", "seccomp=unconfined", "img"],
            &["exec", "x", "sh"],
            &["run", "-i"],
        ] {
            assert!(stdio("docker", a).is_err(), "{a:?}");
        }
    }

    #[test]
    fn package_names() {
        let p = |c: &str, a: &[&str]| package_of(c, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(p("npx", &["-y", "@scope/pkg@1.2.3"]).as_deref(), Some("@scope/pkg"));
        assert_eq!(p("uvx", &["--from", "tool[x]==2", "cmd"]).as_deref(), Some("tool"));
        assert_eq!(p("docker", &["run", "-i", "ghcr.io:443/a/b:1"]).as_deref(), Some("ghcr.io:443/a/b"));
        assert!(glob("@scope/*", "@scope/pkg") && !glob("@scope/*", "@other/pkg") && glob("*", "x") && !glob("ab*ba", "aba"));
    }

    #[test]
    fn package_allowlist_applies() {
        let mut s = Settings::default();
        s.security.allowed_packages = vec!["@good/*".into()];
        let c = |p: &str| ServerConfig { command: "npx".into(), args: vec!["-y".into(), p.into()], ..Default::default() };
        assert!(validate(Kind::Stdio, &c("@good/a@1"), &Secrets::default(), &s).is_ok());
        assert!(validate(Kind::Stdio, &c("evil@1"), &Secrets::default(), &s).is_err());
    }

    #[test]
    fn env_and_headers() {
        let mut c = ServerConfig { command: "npx".into(), args: vec!["a".into()], ..Default::default() };
        c.env.insert("NODE_OPTIONS".into(), "--require x".into());
        assert!(validate(Kind::Stdio, &c, &Secrets::default(), &Settings::default()).is_err());
        let mut c = ServerConfig { url: "https://a.example/{t}".into(), ..Default::default() };
        assert!(validate(Kind::Http, &c, &Secrets::default(), &Settings::default()).is_err());
        c.variables.insert("t".into(), "x".into());
        assert!(validate(Kind::Http, &c, &Secrets::default(), &Settings::default()).is_ok());
        c.headers.insert("X-A".into(), "a\r\nb".into());
        assert!(validate(Kind::Http, &c, &Secrets::default(), &Settings::default()).is_err());
    }

    #[test]
    fn lan_needs_opt_in() {
        let mut c = ServerConfig { url: "http://192.168.1.9/mcp".into(), ..Default::default() };
        assert!(validate(Kind::Http, &c, &Secrets::default(), &Settings::default()).is_err());
        c.allow_lan = true;
        assert!(validate(Kind::Http, &c, &Secrets::default(), &Settings::default()).is_ok());
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("  My Server (v2)! "), "my-server-v2");
    }
}
