//! Keeps the programs the hub starts away from the hub's own files, with Linux Landlock.
//!
//! They run as the same user as the hub, so file permissions alone cannot protect the master key and
//! the database from them. Landlock can. On kernels without it (before 5.13) nothing is restricted.
use crate::error::anyhow_lite::Result;
use landlock::{ABI, Access, AccessFs, Ruleset, RulesetAttr, RulesetCreated, RulesetCreatedAttr, Scope, path_beneath_rules};
use std::path::{Path, PathBuf};

/// Everything except the hub's data folder. Rules can only allow, so this lists the neighbours of
/// each folder on the way to it.
fn visible(data: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for dir in data.ancestors().skip(1) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            // Links are judged by where they lead.
            if let Ok(real) = e.path().canonicalize()
                && !data.starts_with(&real)
                && !real.starts_with(data)
            {
                out.push(real);
            }
        }
    }
    out
}

/// Rules for one server. `own` are the folders inside the data folder that it may use.
pub fn rules(data: &Path, own: &[&Path]) -> Result<RulesetCreated> {
    let data = data.canonicalize()?;
    let all = AccessFs::from_all(ABI::V6);
    let paths = visible(&data).into_iter().chain(own.iter().map(|p| p.to_path_buf()));
    Ok(Ruleset::default()
        .handle_access(all)?
        // It cannot send signals to the hub either.
        .scope(Scope::Signal)?
        .create()?
        .add_rules(path_beneath_rules(paths, all))?)
}
