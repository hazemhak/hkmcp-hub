//! HKCUA: lets a HKMCP Hub control this Windows computer, with the consent of the person who runs it.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod account;
#[cfg(any(windows, test))]
mod ai;
#[cfg(windows)]
mod apps;
#[cfg(windows)]
mod brain;
#[cfg(windows)]
mod browser;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod chat;
#[cfg(windows)]
mod clip;
#[cfg(windows)]
mod config;
#[cfg(any(windows, test))]
mod ears;
#[cfg(windows)]
mod exec;
#[cfg(windows)]
mod input;
#[cfg(windows)]
mod live;
#[cfg(windows)]
mod net;
#[cfg(windows)]
mod picture;
#[cfg(windows)]
mod service;
#[cfg(windows)]
mod shared;
#[cfg(windows)]
#[path = "../unlock/src/store.rs"]
mod store;
#[cfg(windows)]
mod sys;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod uia;
#[cfg(windows)]
mod unlock;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod voice;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = unlock::command(&args).or_else(|| service::command(&args)) {
        std::process::exit(code);
    }
    ui::main(&args);
}
#[cfg(not(windows))]
fn main() {
    eprintln!("HKCUA only runs on Windows 10 and 11.");
    std::process::exit(1);
}
