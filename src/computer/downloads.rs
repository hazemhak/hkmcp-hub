//! The agent's files, compiled into the hub, so that a computer gets the agent that fits this hub.
use hkcua_protocol::ToAgent;
use serde::Serialize;

#[derive(rust_embed::RustEmbed)]
#[folder = "agent-dist/"]
struct Files;

pub const NAMES: [&str; 4] = ["HKCUA-Setup-x64.exe", "HKCUA-Portable-x64.zip", "HKCUA.exe", "SHA256SUMS.txt"];

#[derive(Serialize)]
pub struct File {
    pub name: &'static str,
    pub size: usize,
    pub sha256: String,
}

/// The version of the agent in this hub. A hub that was built without the agent has none.
pub fn version() -> Option<String> {
    let f = Files::get("version.txt")?;
    Some(String::from_utf8_lossy(&f.data).trim().to_string()).filter(|v| semver::Version::parse(v).is_ok())
}
pub fn list() -> Vec<File> {
    NAMES.iter().filter_map(|n| Files::get(n).map(|f| File { name: n, size: f.data.len(), sha256: hex::encode(f.metadata.sha256_hash()) })).collect()
}
pub fn get(name: &str) -> Option<Vec<u8>> {
    NAMES.contains(&name).then(|| Files::get(name))?.map(|f| f.data.into_owned())
}
/// The new program for an agent, in pieces. `None` when this hub has no signed one.
pub fn update() -> Option<Vec<ToAgent>> {
    let signature = String::from_utf8(Files::get("HKCUA.exe.minisig")?.data.into_owned()).ok()?;
    let (version, program) = (version()?, get("HKCUA.exe")?);
    let total = program.len() as u64;
    let piece = |(i, d): (usize, &[u8])| ToAgent::Update {
        version: version.clone(),
        signature: signature.clone(),
        total,
        offset: (i * hkcua_protocol::PIECE) as u64,
        data: d.to_vec(),
    };
    Some(program.chunks(hkcua_protocol::PIECE).enumerate().map(piece).collect())
}
pub fn signed() -> bool {
    Files::get("HKCUA.exe.minisig").is_some()
}
