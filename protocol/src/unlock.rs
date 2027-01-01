//! Unlocking a computer. What the hub signs, the agent carries, and the add-on for the sign-in screen checks.
//!
//! The add-on makes a random number and shows it to the agent through a pipe. The hub signs it with a key that it has for
//! this computer alone, and the add-on knows the public half since an administrator of the computer set it up. So neither
//! the agent nor another program on the computer can unlock it, and no request can be used a second time.
use serde::{Deserialize, Serialize};

/// Whether a computer can be unlocked from the hub.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unlock {
    /// Nobody has set it up on this computer for this hub.
    Off,
    Ready,
    /// Windows refused the stored password. It was deleted, and has to be entered again.
    Refused,
    /// An older agent, one without the add-on, or a computer that cannot load it.
    #[default]
    #[serde(other)]
    Unsupported,
}

pub const NONCE: usize = 32;
pub const SIGNATURE: usize = 64;

/// The bytes that are signed.
pub fn text(computer_id: &str, nonce: &[u8]) -> Vec<u8> {
    [b"HKCUA unlock 1\0", computer_id.as_bytes(), b"\0", nonce].concat()
}
/// The bytes that are signed to sign one account in, whoever was there before.
pub fn text_for(computer_id: &str, account: &str, nonce: &[u8]) -> Vec<u8> {
    [b"HKCUA sign-in 1\0", computer_id.as_bytes(), b"\0", account.as_bytes(), b"\0", nonce].concat()
}
/// The pipe between the agent and the add-on. Every session of Windows has a sign-in screen of its own.
pub fn pipe(session: u32) -> String {
    format!(r"\\.\pipe\HKCUA-unlock-{session}")
}
/// The first byte that the agent sends. The add-on answers with the number.
pub const HELLO: u8 = 1;
/// The first byte that the service sends, which is Windows itself. After it come the length of an account's id and the id.
pub const HELLO_FOR: u8 = 2;
/// The add-on's last words: one of these, and a status of Windows in four bytes.
pub const BAD_SIGNATURE: u8 = 1;
pub const NOT_NOW: u8 = 2;
pub const REFUSED: u8 = 3;
pub const ACCEPTED: u8 = 4;
