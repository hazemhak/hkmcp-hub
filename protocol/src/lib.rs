//! What HKMCP Hub and its computer use agents say to each other.
//!
//! MessagePack with field names, so either side may add fields and messages that an older one ignores. Nothing here
//! belongs to one operating system: an agent says in [`Info`] what it can do.
mod action;
pub mod unlock;
pub use action::*;
pub use unlock::Unlock;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

/// Raised when an older agent or hub could misunderstand a message.
pub const PROTOCOL: u32 = 1;
/// The largest message either side accepts. Updates are sent in pieces.
pub const MAX_MESSAGE: usize = 32 << 20;
/// How an agent signs in: `Authorization: Bearer <computer id>.<token>`. A new agent sends `Pair <code>` instead.
pub const PAIR_SCHEME: &str = "Pair";
pub const SOCKET_PATH: &str = "/api/v1/computers/agent";
pub const PIECE: usize = 1 << 20;

pub fn encode<T: Serialize>(v: &T) -> Vec<u8> {
    rmp_serde::to_vec_named(v).expect("messages can always be written")
}
pub fn decode<T: DeserializeOwned>(b: &[u8]) -> Result<T, String> {
    rmp_serde::from_slice(b).map_err(|e| e.to_string())
}

/// What the owner of the computer or the hub allows. Both have one, and only what both allow happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Permissions {
    pub view: bool,
    pub input: bool,
    pub apps: bool,
    pub clipboard: bool,
    pub browser: bool,
    /// Unlock the computer with the password that a person stored on it. Off until somebody turns it on, on both sides.
    pub unlock: bool,
}
impl Default for Permissions {
    fn default() -> Self {
        Self { view: true, input: true, apps: true, clipboard: true, browser: true, unlock: false }
    }
}
impl Permissions {
    pub fn and(self, o: Self) -> Self {
        Self {
            view: self.view && o.view,
            input: self.input && o.input,
            apps: self.apps && o.apps,
            clipboard: self.clipboard && o.clipboard,
            browser: self.browser && o.browser,
            unlock: self.unlock && o.unlock,
        }
    }
    pub fn allows(self, n: Need) -> bool {
        match n {
            Need::View => self.view,
            Need::Input => self.input,
            Need::Apps => self.apps,
            Need::Clipboard => self.clipboard,
            Need::Browser => self.browser,
            Need::Nothing => true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    UltraFast,
    #[default]
    Balanced,
    HighQuality,
    LowBandwidth,
    Custom,
}

/// How pictures are made. A profile is a set of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Picture {
    /// Longest side in pixels. 0 keeps the size of the screen.
    pub max_side: u32,
    /// JPEG quality, 20 to 100.
    pub quality: u8,
    /// Pictures a second while somebody watches.
    pub fps: u8,
    /// Lower quality and size by itself when the connection cannot keep up.
    pub adaptive: bool,
}
impl Default for Picture {
    fn default() -> Self {
        Profile::Balanced.picture()
    }
}
impl Profile {
    pub fn picture(self) -> Picture {
        match self {
            Self::UltraFast => Picture { max_side: 1280, quality: 60, fps: 30, adaptive: true },
            Self::Balanced | Self::Custom => Picture { max_side: 1600, quality: 75, fps: 15, adaptive: true },
            Self::HighQuality => Picture { max_side: 0, quality: 90, fps: 15, adaptive: false },
            Self::LowBandwidth => Picture { max_side: 960, quality: 45, fps: 5, adaptive: true },
        }
    }
}

/// The hub's rules for one computer, sent when it connects and after every change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub permissions: Permissions,
    /// When this has entries, only these programs may be started or controlled. Names such as `notepad.exe`.
    pub allowed_apps: Vec<String>,
    /// These may never be started or controlled.
    pub blocked_apps: Vec<String>,
    /// Shells and registry editors stay out of reach unless an administrator turns this on.
    pub allow_shells: bool,
    /// Wait while a person uses the mouse or keyboard of the computer.
    pub pause_on_user: bool,
    /// How long the person must be quiet before the work goes on.
    pub user_quiet_ms: u32,
    /// Show the frame and the label while an AI app works.
    pub indicator: bool,
    /// For the live view.
    pub picture: Picture,
    /// A computer that was unlocked from the hub is locked again after this long without work.
    pub relock_secs: u32,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            permissions: Permissions::default(),
            allowed_apps: vec![],
            blocked_apps: vec![],
            allow_shells: false,
            pause_on_user: true,
            user_quiet_ms: 2000,
            indicator: true,
            picture: Picture::default(),
            relock_secs: 180,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Monitor {
    pub index: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Percent, such as 150.
    pub scale: u32,
    pub primary: bool,
}

/// What an agent says about itself and its computer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Info {
    pub protocol: u32,
    pub name: String,
    pub agent_version: String,
    pub os: String,
    pub arch: String,
    pub user: String,
    pub elevated: bool,
    pub monitors: Vec<Monitor>,
    /// Allowed at the computer itself.
    pub permissions: Permissions,
    /// Kinds of actions this agent knows, so that a hub can work with several kinds of agents.
    pub features: Vec<String>,
    /// The stop hotkey works. Another program can hold the same keys.
    pub hotkey: bool,
    /// It was built with a signing key, so it can update itself.
    pub updates: bool,
    pub unlock: Unlock,
    /// This is the service that runs before anybody signs in. It has no desktop, and can only sign people in.
    pub service: bool,
    /// For the service: the accounts that a person set up at the computer.
    pub accounts: Vec<Account>,
}

/// An account of the computer that the hub may sign in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    /// Windows' own id of the account (SID).
    pub id: String,
    /// `COMPUTER\\person`
    pub name: String,
    /// It is signed in, perhaps behind another one.
    pub signed_in: bool,
    /// Its desktop is the one that the agent uses now.
    pub front: bool,
    /// Windows refused the stored password. It was deleted, and has to be entered again.
    pub refused: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mood {
    #[default]
    Ready,
    Working,
    /// Waits for the person at the computer to be quiet.
    Waiting,
    /// Paused in the dashboard, by an app or at the tray icon.
    Paused,
    /// Somebody pressed stop. Only a person can let the work go on.
    Stopped,
    /// A person controls it from the dashboard.
    Manual,
    /// Nobody can use the desktop: it is locked or shows a prompt of Windows.
    Locked,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub mood: Mood,
    /// Program and title of the window in front.
    pub app: String,
    pub title: String,
    pub cpu: f32,
    pub memory_used: u64,
    pub memory_total: u64,
    /// The agent itself.
    pub agent_cpu: f32,
    pub agent_memory: u64,
    pub task: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shot {
    pub monitor: Option<u32>,
    /// x, y, width and height in screen pixels.
    pub region: Option<[i32; 4]>,
    /// Part of a window's title.
    pub window: Option<String>,
    pub max_side: Option<u32>,
    pub quality: Option<u8>,
    /// `jpeg` or `webp`, which loses nothing.
    pub format: Option<String>,
    /// The `hash` of the last picture. The same picture is not sent again.
    pub unless: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Image {
    pub mime: String,
    #[serde(with = "serde_bytes")]
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Where the picture lies on the desktop, in screen pixels.
    pub area: [i32; 4],
    pub hash: String,
    /// Nothing changed since the picture named in `unless`.
    pub same: bool,
    /// dxgi, wgc or gdi
    pub source: String,
    pub capture_us: u64,
    pub encode_us: u64,
}

/// What `computer_state` asks for.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// windows, elements, monitors, browser, apps
    pub include: Vec<String>,
    pub window: Option<String>,
    pub filter: Option<String>,
    pub limit: Option<u32>,
}

/// One changed part of the live view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub mime: String,
    #[serde(with = "serde_bytes")]
    pub data: Vec<u8>,
}

/// Mouse and keyboard of a person in the dashboard. Positions are parts of the shown monitor, from 0 to 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum Hand {
    Move {
        x: f32,
        y: f32,
    },
    Button {
        x: f32,
        y: f32,
        button: Button,
        down: bool,
    },
    Wheel {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    /// `code` as browsers name keys, such as `KeyA`.
    Key {
        code: String,
        down: bool,
    },
    Text {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "m", rename_all = "snake_case")]
pub enum ToAgent {
    /// The first message. `token` is only there right after pairing.
    Welcome {
        computer_id: String,
        #[serde(default)]
        token: Option<String>,
        #[serde(default)]
        name: Option<String>,
        policy: Policy,
        /// Set when the hub has a newer agent.
        #[serde(default)]
        newer: Option<String>,
        /// What the hub signs unlock requests for this computer with, as the public key in hex.
        #[serde(default)]
        unlock_key: Option<String>,
        /// The hub knows the service that signs people in.
        #[serde(default)]
        sign_in: bool,
    },
    Policy {
        policy: Policy,
    },
    /// `id` runs at most once, whatever happens to the connection.
    Execute {
        id: String,
        request: Request,
        timeout_ms: u64,
        #[serde(default)]
        who: String,
    },
    State {
        id: String,
        look: Look,
    },
    Screenshot {
        id: String,
        shot: Shot,
    },
    Cancel {
        id: String,
    },
    /// Ends all work at once and stays stopped.
    Stop,
    Pause,
    /// Goes on after a pause. `person` also ends an emergency stop.
    Resume {
        person: bool,
    },
    /// A person takes the mouse and keyboard, or gives them back.
    Manual {
        on: bool,
    },
    Hands {
        events: Vec<Hand>,
    },
    /// Starts the live view, changes it, or ends it without a monitor.
    Watch {
        monitor: Option<u32>,
        #[serde(default)]
        picture: Option<Picture>,
    },
    /// The next picture has to be a whole one.
    Whole,
    /// Pictures up to this number have arrived.
    Shown {
        seq: u64,
    },
    Ping {
        t: u64,
    },
    /// A piece of a new version. The agent checks the signature before it uses anything.
    Update {
        version: String,
        signature: String,
        total: u64,
        offset: u64,
        #[serde(with = "serde_bytes")]
        data: Vec<u8>,
    },
    /// Asks the sign-in screen for a number to sign. The answer is a `Challenge`.
    Unlock {
        id: String,
    },
    /// The same for the service, and for one account. `account` is the id of an [`Account`].
    SignIn {
        id: String,
        account: String,
    },
    /// The signature over that number. Now the sign-in screen signs the person in.
    UnlockProof {
        id: String,
        #[serde(with = "serde_bytes")]
        signature: Vec<u8>,
    },
    /// Locks the desktop, as Win+L does.
    Lock {
        id: String,
    },
    /// The access was taken away. The agent forgets its token.
    Revoked,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "m", rename_all = "snake_case")]
pub enum ToHub {
    Hello {
        info: Info,
    },
    /// Monitors or permissions changed.
    Info {
        info: Info,
    },
    Status {
        status: Status,
    },
    Done {
        id: String,
        outcome: Outcome,
    },
    Look {
        id: String,
        state: Value,
    },
    Picture {
        id: String,
        image: Image,
    },
    Challenge {
        id: String,
        #[serde(with = "serde_bytes")]
        nonce: Vec<u8>,
    },
    /// It is locked or unlocked now, as asked.
    Did {
        id: String,
    },
    Failed {
        id: String,
        code: String,
        message: String,
    },
    Progress {
        id: String,
        step: u32,
        of: u32,
        label: String,
    },
    Frame {
        seq: u64,
        monitor: u32,
        width: u32,
        height: u32,
        whole: bool,
        tiles: Vec<Tile>,
        capture_us: u64,
        encode_us: u64,
    },
    Pong {
        t: u64,
    },
    /// For the history: the hotkey was pressed, the tray menu was used, an update failed.
    Note {
        kind: String,
        text: String,
    },
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn messages_survive_the_way() {
        let r: Request = serde_json::from_value(json!({"mode": "auto", "return_state": "final", "actions": [
            {"action": "open_app", "name": "notepad"},
            {"action": "wait_for_window", "title": "Notepad", "timeout_ms": 5000},
            {"action": "type", "text": "مرحبا Hazem", "if": {"window": "Notepad"}},
            {"action": "click", "target": {"name": "Save", "role": "button"}, "optional": true},
            {"action": "click", "target": "e12"},
            {"action": "if", "test": {"not": {"window": "Error"}}, "then": [{"action": "key", "keys": "ctrl+s"}], "else": []}
        ]}))
        .unwrap();
        for m in [
            ToAgent::Execute { id: "a".into(), request: r, timeout_ms: 5, who: "x".into() },
            ToAgent::Hands { events: vec![Hand::Key { code: "KeyA".into(), down: true }, Hand::Move { x: 0.5, y: 0.25 }] },
            ToAgent::Update { version: "1".into(), signature: "s".into(), total: 3, offset: 0, data: vec![1, 2, 3] },
            ToAgent::Welcome { computer_id: "c".into(), token: None, name: None, policy: Policy::default(), newer: None, unlock_key: None, sign_in: true },
        ] {
            assert_eq!(decode::<ToAgent>(&encode(&m)).unwrap(), m);
        }
        let tile = Tile { x: 0, y: 0, w: 8, h: 8, mime: "image/jpeg".into(), data: vec![0; 5000] };
        let f = ToHub::Frame { seq: 1, monitor: 0, width: 8, height: 8, whole: true, tiles: vec![tile], capture_us: 1, encode_us: 1 };
        let b = encode(&f);
        assert!(b.len() < 5200, "bytes stay bytes: {}", b.len());
        assert_eq!(decode::<ToHub>(&b).unwrap(), f);
    }

    #[test]
    fn unlocking_is_off_for_everybody_who_does_not_know_it() {
        // Rules and agents from before 0.14 have no such field.
        let p: Permissions = serde_json::from_value(json!({"view": true, "input": true, "apps": true, "clipboard": true, "browser": true})).unwrap();
        assert!(!p.unlock && p.view);
        assert!(!Permissions { unlock: true, ..p }.and(p).unlock);
        assert_eq!(decode::<Info>(&encode(&json!({"name": "old"}))).unwrap().unlock, Unlock::Unsupported);
        assert_ne!(unlock::text("a", &[1; 32]), unlock::text("b", &[1; 32]));
        // A yes for one account is none for another, and none for unlocking.
        assert_ne!(unlock::text_for("a", "S-1", &[1; 32]), unlock::text_for("a", "S-2", &[1; 32]));
        assert_ne!(unlock::text_for("a", "S-1", &[1; 32]), unlock::text("a", &[1; 32]));
    }

    #[test]
    fn newer_messages_and_fields_are_ignored() {
        assert_eq!(decode::<ToAgent>(&encode(&json!({"m": "from_the_future", "x": 1}))).unwrap(), ToAgent::Unknown);
        assert_eq!(decode::<ToAgent>(&encode(&json!({"m": "cancel", "id": "1", "why": "later"}))).unwrap(), ToAgent::Cancel { id: "1".into() });
    }
}
