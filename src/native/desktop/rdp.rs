//! One Remote Desktop connection. The hub is the client: it signs in, decodes the picture and sends the browser what changed.
//!
//! A connection has its own thread, because decoding a full screen would hold up everything else in the hub.
use super::picture::{self, Piece, Screen};
use crate::native::Fail;
use bytes::Bytes;
use ironrdp_cliprdr::{
    CliprdrClient,
    backend::CliprdrBackend,
    pdu::{
        ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest, FileContentsResponse, FormatDataRequest, FormatDataResponse,
        LockDataId, OwnedFormatDataResponse,
    },
};
use ironrdp_connector::{
    BitmapConfig, ClientConnector, Config, ConnectionOutcome, ConnectorError, ConnectorErrorKind, ConnectorResult, Credentials, DesktopSize,
    connection_activation::ConnectionActivationState, sspi,
};
use ironrdp_core::WriteBuf;
use ironrdp_displaycontrol::{client::DisplayControlClient, pdu::MonitorLayoutEntry};
use ironrdp_dvc::DrdynvcClient;
use ironrdp_egfx::client::{GraphicsPipelineClient, GraphicsPipelineHandler};
use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_input::{Database, MouseButton, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp_pdu::{
    gcc::{ConnectionType, KeyboardType, RdpVersion},
    input::fast_path::{FastPathInputEvent, SynchronizeFlags},
    rdp::{
        capability_sets::{MajorPlatformType, RailSupportLevel, client_codecs_capabilities},
        client_info::{CompressionType, PerformanceFlags, TimezoneInfo},
        server_error_info::{ErrorInfo, ProtocolIndependentCode as Code},
    },
};
use ironrdp_rdpdr::{Rdpdr, backend::noop::NoopRdpdrBackend};
use ironrdp_rdpsnd::{
    client::{DVC_CHANNEL_NAME, Rdpsnd, RdpsndClientHandler, RdpsndDvcState},
    pdu::{AudioFormat, PitchPdu, VolumePdu, WaveFormat},
};
use ironrdp_session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput, image::DecodedImage};
use ironrdp_tokio::{FramedWrite, NetworkClient, TokioFramed, single_sequence_step_read};
use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{mpsc, oneshot},
};

/// Pictures on their way to the browser that it has not drawn yet.
const AHEAD: usize = 3;
/// Sound that waits for a slow browser, in messages. What is older is not worth hearing.
const SOUND_AHEAD: usize = 24;
/// Longest text the clipboard carries between the browser and the computer.
pub const CLIP: usize = 1 << 20;

pub trait Stream: AsyncRead + AsyncWrite + Send + Sync + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Sync + Unpin> Stream for T {}

pub struct Wish {
    /// What the computer calls itself does not matter: the connection already ends at it.
    pub host: String,
    pub username: String,
    pub domain: Option<String>,
    pub password: String,
    pub width: u16,
    pub height: u16,
    /// Size of text and windows in percent.
    pub scale: u32,
    pub sound: bool,
}

/// What the browser asks for.
#[derive(Debug, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum Hand {
    Move {
        x: u16,
        y: u16,
    },
    /// Numbered the way browsers do: 0 left, 1 middle, 2 right, 3 back, 4 forward.
    Button {
        x: u16,
        y: u16,
        button: u8,
        down: bool,
    },
    /// In notches. Positive is down and right.
    Wheel {
        x: u16,
        y: u16,
        dx: f32,
        dy: f32,
    },
    /// A key by its place, as browsers name it, such as `KeyA`.
    Key {
        code: String,
        down: bool,
    },
    Text {
        text: String,
    },
    Locks {
        caps: bool,
        num: bool,
        scroll: bool,
    },
    Release,
    Clip {
        text: String,
    },
    Size {
        width: u16,
        height: u16,
        scale: u32,
    },
    Shown {
        seq: u32,
    },
}

/// What the browser gets.
pub enum Show {
    Text(Value),
    Data(Bytes),
    /// The last one.
    Over(Fail),
}

#[derive(Clone)]
pub struct Out {
    to: mpsc::UnboundedSender<Show>,
    sounds: Arc<AtomicUsize>,
}
impl Out {
    fn say(&self, v: Value) {
        let _ = self.to.send(Show::Text(v));
    }
}

/// Starts a connection on a thread of its own. It ends when `hands` is dropped.
pub fn start<F>(dial: F, wish: Wish) -> std::io::Result<(mpsc::Sender<Hand>, mpsc::UnboundedReceiver<Show>, Arc<AtomicUsize>)>
where
    F: AsyncFnOnce() -> Result<Box<dyn Stream>, Fail> + Send + 'static,
{
    let (hands, orders) = mpsc::channel(256);
    let (to, show) = mpsc::unbounded_channel();
    let sounds = Arc::new(AtomicUsize::new(0));
    let out = Out { to, sounds: sounds.clone() };
    std::thread::Builder::new().name("remote-desktop".into()).stack_size(8 << 20).spawn(move || {
        let over = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => {
                let r = rt.block_on(run(dial, wish, orders, out.clone()));
                // A picture that is still being packed must not hold the thread.
                rt.shutdown_background();
                r
            }
            Err(e) => Err(Fail::internal(e)),
        };
        let over = over.err().unwrap_or_else(|| Fail::new("closed", "The connection was closed."));
        let _ = out.to.send(Show::Over(over));
    })?;
    Ok((hands, show, sounds))
}

/// The connection already ends at the computer: it runs inside SSH, whose key was checked, or inside this machine. Windows makes
/// its own certificate that nobody has signed, and the sign-in that follows proves that both sides see the same one.
#[derive(Debug)]
struct Inside(Arc<rustls::crypto::CryptoProvider>);
impl ServerCertVerifier for Inside {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// The sign-in with a password needs nobody else. Only Kerberos would ask the network.
struct Nobody;
impl NetworkClient for Nobody {
    async fn send(&mut self, _: &sspi::NetworkRequest) -> ConnectorResult<Vec<u8>> {
        Err(ironrdp_connector::general_err!("the sign-in asked for the network"))
    }
}

struct Plain;
impl GraphicsPipelineHandler for Plain {}

#[derive(Debug)]
enum Clip {
    /// The computer asks what is on this side's clipboard.
    Offer,
    /// The computer has text on its clipboard.
    Theirs,
    /// A program on the computer pastes.
    Want,
    Got(String),
}
#[derive(Debug)]
struct Board(mpsc::UnboundedSender<Clip>);
ironrdp_core::impl_as_any!(Board);
impl CliprdrBackend for Board {
    fn max_message_size(&self) -> Option<usize> {
        Some(CLIP * 4)
    }
    fn temporary_directory(&self) -> &str {
        ".cliprdr"
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {
        let _ = self.0.send(Clip::Offer);
    }
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if formats.iter().any(|f| f.id == ClipboardFormatId::CF_UNICODETEXT) {
            let _ = self.0.send(Clip::Theirs);
        }
    }
    fn on_format_data_request(&mut self, _: FormatDataRequest) {
        let _ = self.0.send(Clip::Want);
    }
    fn on_format_data_response(&mut self, r: FormatDataResponse<'_>) {
        if let Some(t) = (!r.is_error()).then(|| r.to_unicode_string().ok()).flatten() {
            let _ = self.0.send(Clip::Got(t));
        }
    }
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

struct Sound {
    out: Out,
    formats: [AudioFormat; 1],
}
impl std::fmt::Debug for Sound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sound")
    }
}
impl RdpsndClientHandler for Sound {
    fn get_formats(&self) -> &[AudioFormat] {
        &self.formats
    }
    fn choose_formats(&self, theirs: &[AudioFormat]) -> Vec<AudioFormat> {
        let fit = theirs.iter().filter(|f| f.matches_for_negotiation(&self.formats[0])).count();
        tracing::debug!("sound: {} formats offered, {fit} fit", theirs.len());
        self.formats.to_vec()
    }
    fn wave(&mut self, _: &AudioFormat, _: u32, data: Cow<'_, [u8]>) {
        if self.out.sounds.fetch_add(1, Ordering::Relaxed) >= SOUND_AHEAD {
            self.out.sounds.fetch_sub(1, Ordering::Relaxed);
            return;
        }
        let mut m = vec![2];
        m.extend_from_slice(&data);
        let _ = self.out.to.send(Show::Data(m.into()));
    }
    fn set_volume(&mut self, _: VolumePdu) {}
    fn set_pitch(&mut self, _: PitchPdu) {}
    fn close(&mut self) {}
}
/// What every Windows offers and every browser can play without a decoder: 44,100 times a second, two channels, 16 bits.
fn pcm() -> AudioFormat {
    AudioFormat {
        format: WaveFormat::PCM,
        n_channels: 2,
        n_samples_per_sec: 44_100,
        n_avg_bytes_per_sec: 176_400,
        n_block_align: 4,
        bits_per_sample: 16,
        data: None,
    }
}

fn size(w: u16, h: u16) -> DesktopSize {
    let (w, h) = MonitorLayoutEntry::adjust_display_size(w.min(3840).into(), h.min(2400).into());
    DesktopSize { width: w as u16, height: h as u16 }
}

#[allow(deprecated, reason = "a literal names every field")]
fn config(w: &Wish) -> Config {
    Config {
        credentials: Credentials::UsernamePassword { username: w.username.clone(), password: w.password.clone() },
        domain: w.domain.clone(),
        // Only with Network Level Authentication: the computer proves itself before it gets the password.
        enable_tls: false,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        // The layout that the account uses on the computer.
        keyboard_layout: 0,
        keyboard_functional_keys_count: 12,
        connection_type: ConnectionType::Lan,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: size(w.width, w.height),
        monitor_layout: None,
        monitor_extended_layout: None,
        desktop_scale_factor: w.scale.clamp(100, 500),
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        bitmap: client_codecs_capabilities(&[]).ok().map(|codecs| BitmapConfig { lossy_compression: true, color_depth: 32, codecs, drawing_orders: false }),
        client_build: 0,
        client_name: "HKMCP-Hub".into(),
        client_dir: String::new(),
        platform: MajorPlatformType::UNSPECIFIED,
        enable_server_pointer: true,
        pointer_software_rendering: false,
        request_data: None,
        autologon: true,
        enable_audio_playback: w.sound,
        enable_audio_capture: false,
        redirect_multiple_audio_devices: false,
        audio_playback_mode: None,
        compression_type: Some(CompressionType::Rdp61),
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: true,
        rdp_version: RdpVersion::V5_PLUS,
        performance_flags: PerformanceFlags::DISABLE_FULLWINDOWDRAG | PerformanceFlags::DISABLE_MENUANIMATIONS | PerformanceFlags::ENABLE_FONT_SMOOTHING,
        relative_mouse_input: false,
        hardware_id: None,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        dynamic_time_zone: None,
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: RailSupportLevel::empty(),
    }
}

/// Windows' codes for sign-ins that fail, in words.
fn refused(status: u32) -> Option<Fail> {
    let (code, text) = match status {
        0xC000_006D | 0xC000_006A | 0xC000_0064 => (
            "auth_failed",
            "Windows did not accept the user name or password. A PIN does not work here. For a Microsoft account, enter its e-mail address and its password.",
        ),
        0xC000_0234 => ("auth_failed", "Windows has locked this account after too many wrong passwords. Wait some minutes, or unlock it on the computer."),
        0xC000_0072 => ("auth_failed", "This account is turned off on the computer."),
        0xC000_0071 | 0xC000_0224 => ("auth_failed", "The password of this account has expired. Change it at the computer first."),
        0xC000_006E => ("auth_failed", "Windows does not allow this account to sign in from elsewhere. An account without a password cannot be used."),
        0xC000_015B | 0xC000_0413 => ("not_allowed", NOT_ALLOWED),
        _ => return None,
    };
    Some(Fail::new(code, text))
}
const NOT_ALLOWED: &str =
    "This account may not use Remote Desktop on this computer. Use an administrator, or add the account to the group \"Remote Desktop Users\" there.";

fn connect_fail(e: &ConnectorError) -> Fail {
    match e.kind() {
        ConnectorErrorKind::Credssp(e) => {
            if let Some(f) = e.nstatus.and_then(|s| refused(s.0)) {
                return f;
            }
            if matches!(e.error_type, sspi::ErrorKind::LogonDenied | sspi::ErrorKind::NoCredentials | sspi::ErrorKind::UnknownCredentials) {
                return refused(0xC000_006D).expect("is in the list");
            }
            Fail::new("auth_failed", format!("The sign-in at Remote Desktop failed: {}", e.description))
        }
        ConnectorErrorKind::AccessDenied => Fail::new("not_allowed", NOT_ALLOWED),
        ConnectorErrorKind::Negotiation(n) => {
            Fail::new("unsupported", format!("Remote Desktop on this computer does not accept Network Level Authentication, which the hub needs: {n}."))
        }
        _ => {
            let mut text = e.to_string();
            let mut cause: Option<&dyn std::error::Error> = std::error::Error::source(e);
            while let Some(c) = cause {
                text = format!("{text}: {c}");
                cause = c.source();
            }
            Fail::new("rdp", format!("Remote Desktop did not open: {text}"))
        }
    }
}

/// Why the computer ended the session.
fn ended(e: Option<&ErrorInfo>) -> Fail {
    let Some(e) = e else { return Fail::new("closed", "The computer closed the connection.") };
    let (code, text) = match e {
        ErrorInfo::ProtocolIndependentCode(c) => match c {
            Code::DisconnectedByOtherconnection => ("taken", "Somebody else connected with this account, here or with another Remote Desktop program."),
            Code::LogoffByUser | Code::RpcInitiatedLogoff => ("signed_out", "The account was signed out of Windows."),
            Code::RpcInitiatedDisconnect | Code::RpcInitiatedDisconnectByuser => ("taken", "The session was disconnected at the computer."),
            Code::IdleTimeout | Code::LogonTimeout => ("idle", "Windows closed the session because nothing happened for a long time."),
            Code::ServerDeniedConnection | Code::ServerInsufficientPrivileges => ("not_allowed", NOT_ALLOWED),
            Code::ServerShutdown | Code::ServerReboot => ("restart", "The computer is shutting down or restarting."),
            _ => ("closed", ""),
        },
        _ => ("closed", ""),
    };
    if text.is_empty() { Fail::new(code, format!("The computer closed the connection: {}", e.description())) } else { Fail::new(code, text) }
}
fn broken(e: impl std::fmt::Display) -> Fail {
    Fail::new("closed", format!("The connection to Remote Desktop was lost: {e}"))
}

type Framed = TokioFramed<Box<dyn Stream>>;

async fn open(
    dial: impl AsyncFnOnce() -> Result<Box<dyn Stream>, Fail>,
    w: &Wish,
    out: &Out,
) -> Result<(ironrdp_connector::ConnectionResult, Framed, mpsc::UnboundedReceiver<Clip>), Fail> {
    let stream = dial().await?;
    out.say(json!({"state": "signing_in"}));
    let (board, clips) = mpsc::unbounded_channel();
    let mut channels = DrdynvcClient::new()
        .with_dynamic_channel(DisplayControlClient::new(|_| Ok(vec![])))
        .with_dynamic_channel(GraphicsPipelineClient::new(Box::new(Plain), None));
    let sound = || Sound { out: out.clone(), formats: [pcm()] };
    if w.sound {
        // Windows of today opens this channel for sound, older ones the fixed one below.
        let state = RdpsndDvcState::new(Box::new(sound()));
        channels = channels.with_dynamic_channel_factory(DVC_CHANNEL_NAME, move || state.channel());
    }
    let mut c = ClientConnector::new(config(w), ([127, 0, 0, 1], 0).into())
        .with_static_channel(channels)
        .with_static_channel(CliprdrClient::new(Box::new(Board(board))));
    if w.sound {
        c = c.with_static_channel(Rdpsnd::new(Box::new(sound())));
        // Windows sends no sound without the channel for devices. None are offered on it.
        c = c.with_static_channel(Rdpdr::new(Box::new(NoopRdpdrBackend), "HKMCP Hub".into()));
    }
    let mut framed = TokioFramed::new(stream);
    let upgrade = ironrdp_tokio::connect_begin(&mut framed, &mut c).await.map_err(|e| connect_fail(&e))?;
    let stream = framed.into_inner_no_leftover();

    let provider = Arc::new(crate::net::tls::crypto());
    let tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(Fail::internal)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Inside(provider)))
        .with_no_client_auth();
    let name = ServerName::try_from(w.host.clone()).unwrap_or(ServerName::IpAddress(std::net::Ipv4Addr::LOCALHOST.into()));
    let tls = tokio_rustls::TlsConnector::from(Arc::new(tls)).connect(name, stream).await.map_err(broken)?;
    let key = {
        let cert = tls.get_ref().1.peer_certificates().and_then(|c| c.first()).ok_or_else(|| broken("it sent no certificate"))?;
        let (_, cert) = x509_parser::parse_x509_certificate(cert).map_err(broken)?;
        cert.public_key().subject_public_key.data.to_vec()
    };
    let done = ironrdp_tokio::mark_as_upgraded(upgrade, &mut c);
    let mut framed: Framed = TokioFramed::new(Box::new(tls));
    let r = ironrdp_tokio::connect_finalize(done, c, &mut framed, &mut Nobody, w.host.clone().into(), key, None).await;
    match r.map_err(|e| connect_fail(&e))? {
        ConnectionOutcome::Connected(r) => Ok((r, framed, clips)),
        ConnectionOutcome::Redirected(_) => {
            Err(Fail::new("unsupported", "This computer passes the connection on to another one, which the hub does not follow."))
        }
    }
}

/// A picture that is being packed.
type Packing = oneshot::Receiver<Option<Vec<u8>>>;

struct Desk {
    framed: Framed,
    stage: ActiveStage,
    image: DecodedImage,
    screen: Screen,
    out: Out,
    keys: Database,
    /// What the browser's clipboard holds.
    ours: Option<String>,
    clips: mpsc::UnboundedReceiver<Clip>,
    clip_open: bool,
    /// The last size that was asked for, and when it goes out.
    resize: Option<(Instant, DesktopSize, u32)>,
    seq: u32,
    unseen: VecDeque<u32>,
    packing: Option<Packing>,
    wheel: (f32, f32),
    /// Keys and mouse that wait for their turn, and when that is.
    typing: VecDeque<FastPathInputEvent>,
    pause: Option<Instant>,
}
/// Four letters, pressed and released.
const AT_ONCE: usize = 8;
const PAUSE: Duration = Duration::from_millis(15);

async fn run(dial: impl AsyncFnOnce() -> Result<Box<dyn Stream>, Fail>, w: Wish, mut hands: mpsc::Receiver<Hand>, out: Out) -> Result<(), Fail> {
    let told = out.clone();
    // Owns the password, so that it is gone once the connection is open.
    let opening = async move { open(dial, &w, &told).await };
    let mut opening = Box::pin(tokio::time::timeout(Duration::from_secs(45), opening));
    let (r, framed, clips) = loop {
        tokio::select! {
            r = &mut opening => break r.map_err(|_| Fail::new("timeout", "Remote Desktop on this computer did not answer in time."))??,
            h = hands.recv() => if h.is_none() { return Ok(()) },
        }
    };
    drop(opening);
    let factory = r.activation_factory;
    let stage = ActiveStageBuilder {
        static_channels: r.static_channels,
        user_channel_id: r.user_channel_id,
        io_channel_id: r.io_channel_id,
        message_channel_id: r.message_channel_id,
        share_id: r.share_id,
        compression_type: r.compression_type,
        enable_server_pointer: r.enable_server_pointer,
        pointer_software_rendering: r.pointer_software_rendering,
    }
    .build();
    let (width, height) = (r.desktop_size.width, r.desktop_size.height);
    let mut d = Desk {
        framed,
        stage,
        image: DecodedImage::new(PixelFormat::RgbA32, width, height),
        screen: Screen::new(width.into(), height.into()),
        out,
        keys: Database::new(),
        ours: None,
        clips,
        clip_open: false,
        resize: None,
        seq: 0,
        unseen: VecDeque::new(),
        packing: None,
        wheel: (0.0, 0.0),
        typing: VecDeque::new(),
        pause: None,
    };
    d.out.say(json!({"state": "open"}));
    // The first picture of a session is black until Windows draws, which says nothing.
    d.screen.take(d.image.data());
    loop {
        d.pack();
        let wake = [d.pause, d.resize.as_ref().map(|r| r.0), d.screen.polish_at().filter(|_| d.packing.is_none() && d.unseen.is_empty())];
        let wake = wake.into_iter().flatten().min();
        tokio::select! {
            f = d.framed.read_pdu() => {
                let (action, data) = match f {
                    Ok(f) => f,
                    Err(e) => return Err(match d.stage.take_server_error_info() { Some(i) => ended(Some(&i)), None => broken(e) }),
                };
                let at = d.framed.last_read_at();
                let outputs = d.stage.process(&mut d.image, action, &data, at).map_err(broken)?;
                if d.show(outputs).await? {
                    d.activate(&factory).await?;
                }
                d.clipboard().await?;
            }
            h = hands.recv() => {
                let Some(h) = h else {
                    // Windows keeps the programs open, so that the next connection finds them as they were.
                    return Ok(());
                };
                d.hand(h).await?;
            }
            m = async { d.packing.as_mut().expect("checked").await }, if d.packing.is_some() => {
                d.packing = None;
                let m = m.ok().flatten().ok_or_else(|| broken("the picture could not be packed"))?;
                let _ = d.out.to.send(Show::Data(m.into()));
            }
            () = tokio::time::sleep_until(wake.unwrap_or_else(Instant::now).into()), if wake.is_some() => d.due().await?,
        }
    }
}

impl Desk {
    async fn write(&mut self, b: &[u8]) -> Result<(), Fail> {
        if b.is_empty() { Ok(()) } else { self.framed.write_all(b).await.map_err(broken) }
    }

    /// Starts to pack what changed, when the browser is ready for more.
    fn pack(&mut self) {
        if self.packing.is_some() || self.unseen.len() >= AHEAD {
            return;
        }
        let pieces = if self.screen.waiting() {
            self.screen.take(self.image.data())
        } else if self.unseen.is_empty() && self.screen.polish_at().is_some_and(|t| t <= Instant::now()) {
            self.screen.polish(self.image.data())
        } else {
            return;
        };
        if pieces.is_empty() {
            return;
        }
        self.seq = self.seq.wrapping_add(1);
        self.unseen.push_back(self.seq);
        let (seq, w, h) = (self.seq, self.screen.w, self.screen.h);
        let (tx, rx) = oneshot::channel();
        self.packing = Some(rx);
        tokio::task::spawn_blocking(move || {
            let pieces: Vec<Piece> = pieces;
            let _ = tx.send(picture::message(seq, w, h, &pieces));
        });
    }

    /// Handles what the computer sent. Returns whether it starts the session again, such as after a new size.
    async fn show(&mut self, outputs: Vec<ActiveStageOutput>) -> Result<bool, Fail> {
        let mut again = false;
        for o in outputs {
            match o {
                ActiveStageOutput::ResponseFrame(b) => self.write(&b).await?,
                ActiveStageOutput::GraphicsUpdate(r) => {
                    let (w, h) = (usize::from(self.image.width()), usize::from(self.image.height()));
                    if (w, h) != (self.screen.w, self.screen.h) {
                        self.screen = Screen::new(w, h);
                    }
                    let all = self.stage.take_damage_regions();
                    for r in if all.is_empty() { vec![r] } else { all } {
                        self.screen.touch(r.left.into(), r.top.into(), r.right.into(), r.bottom.into());
                    }
                }
                ActiveStageOutput::PointerDefault => self.out.say(json!({"pointer": "default"})),
                ActiveStageOutput::PointerHidden => self.out.say(json!({"pointer": "none"})),
                ActiveStageOutput::PointerPosition { x, y } => self.out.say(json!({"at": [x, y]})),
                ActiveStageOutput::PointerBitmap(p) => {
                    use base64::{Engine, engine::general_purpose::STANDARD};
                    self.out.say(
                        json!({"pointer": {"width": p.width, "height": p.height, "x": p.hotspot_x, "y": p.hotspot_y, "rgba": STANDARD.encode(&p.bitmap_data)}}),
                    );
                }
                ActiveStageOutput::DeactivateAll => again = true,
                ActiveStageOutput::Terminate(r) => {
                    let i = self.stage.take_server_error_info();
                    return Err(match i {
                        Some(i) => ended(Some(&i)),
                        None => Fail::new("closed", format!("The computer closed the connection: {}", r.description())),
                    });
                }
                ActiveStageOutput::ServerRedirection(_) => {
                    return Err(Fail::new("unsupported", "This computer passes the connection on to another one, which the hub does not follow."));
                }
                _ => {}
            }
        }
        Ok(again)
    }

    async fn activate(&mut self, factory: &ironrdp_connector::connection_activation::ConnectionActivationFactory) -> Result<(), Fail> {
        let mut a = factory.create();
        let mut buf = WriteBuf::new();
        let work = async {
            loop {
                let n = single_sequence_step_read(&mut self.framed, &mut a, &mut buf).await.map_err(|e| connect_fail(&e))?;
                if n.size().is_some() {
                    self.framed.write_all(buf.filled()).await.map_err(broken)?;
                }
                if let ConnectionActivationState::Finalized {
                    desktop_size,
                    share_id,
                    enable_server_pointer,
                    pointer_software_rendering,
                    static_channel_chunk_size,
                    ..
                } = a.connection_activation_state()
                {
                    return Ok::<_, Fail>((desktop_size, share_id, enable_server_pointer, pointer_software_rendering, static_channel_chunk_size));
                }
            }
        };
        let (size, share, pointer, software, chunk) = tokio::time::timeout(Duration::from_secs(20), work).await.map_err(|_| broken("no answer"))??;
        if !self.stage.reactivate(a.io_channel_id(), a.user_channel_id(), share, pointer, software, chunk) {
            return Err(broken("the channels do not fit"));
        }
        self.image = DecodedImage::new(PixelFormat::RgbA32, size.width, size.height);
        self.screen = Screen::new(size.width.into(), size.height.into());
        Ok(())
    }

    async fn clipboard(&mut self) -> Result<(), Fail> {
        while let Ok(c) = self.clips.try_recv() {
            let Some(b) = self.stage.get_svc_processor_mut::<CliprdrClient>() else { return Ok(()) };
            let m = match c {
                Clip::Offer => {
                    self.clip_open = true;
                    b.initiate_copy(offer(self.ours.as_ref()))
                }
                Clip::Theirs => b.initiate_paste(ClipboardFormatId::CF_UNICODETEXT),
                Clip::Want => b.submit_format_data(match &self.ours {
                    Some(t) => OwnedFormatDataResponse::new_unicode_string(&t.replace("\r\n", "\n").replace('\n', "\r\n")),
                    None => OwnedFormatDataResponse::new_error(),
                }),
                Clip::Got(t) => {
                    let t = t.replace("\r\n", "\n");
                    if t.len() <= CLIP {
                        self.out.say(json!({"clip": t}));
                    }
                    continue;
                }
            };
            let m = m.map_err(broken)?;
            let b = self.stage.process_svc_processor_messages(m).map_err(broken)?;
            self.write(&b).await?;
        }
        Ok(())
    }

    /// Does what was put off: the rest of a text, and a new size, which waits until the window stops changing.
    async fn due(&mut self) -> Result<(), Fail> {
        if self.pause.is_some_and(|t| t <= Instant::now()) {
            self.type_some().await?;
        }
        let Some((_, size, scale)) = self.resize.take_if(|r| r.0 <= Instant::now()) else { return Ok(()) };
        if (size.width, size.height) == (self.image.width(), self.image.height()) {
            return Ok(());
        }
        if let Some(r) = self.stage.encode_resize(size.width.into(), size.height.into(), Some(scale), None) {
            let b = r.map_err(broken)?;
            self.write(&b).await?;
        }
        Ok(())
    }

    async fn hand(&mut self, h: Hand) -> Result<(), Fail> {
        let at = |x: u16, y: u16| Operation::MouseMove(MousePosition { x: x.min(self.image.width() - 1), y: y.min(self.image.height() - 1) });
        let mut ops = vec![];
        match h {
            Hand::Move { x, y } => ops.push(at(x, y)),
            Hand::Button { x, y, button, down } => {
                let Some(b) = MouseButton::from_web_button(button) else { return Ok(()) };
                ops.extend([at(x, y), if down { Operation::MouseButtonPressed(b) } else { Operation::MouseButtonReleased(b) }]);
            }
            Hand::Wheel { x, y, dx, dy } => {
                ops.push(at(x, y));
                self.wheel.0 += dx.clamp(-20.0, 20.0) * 120.0;
                self.wheel.1 -= dy.clamp(-20.0, 20.0) * 120.0;
                for (is_vertical, n) in [(false, &mut self.wheel.0), (true, &mut self.wheel.1)] {
                    // One message carries about two notches.
                    while n.abs() >= 1.0 {
                        let part = n.clamp(-240.0, 240.0).trunc();
                        *n -= part;
                        ops.push(Operation::WheelRotations(WheelRotations { is_vertical, rotation_units: part as i16 }));
                    }
                }
            }
            Hand::Key { code, down } => {
                let Some(s) = scancode(&code).map(Scancode::from_u16) else { return Ok(()) };
                ops.push(if down { Operation::KeyPressed(s) } else { Operation::KeyReleased(s) });
            }
            Hand::Text { text } => {
                for c in text.chars().take(20_000) {
                    match c {
                        '\n' | '\t' | '\u{8}' => {
                            let s = Scancode::from_u16(match c {
                                '\n' => 0x1C,
                                '\t' => 0x0F,
                                _ => 0x0E,
                            });
                            ops.extend([Operation::KeyPressed(s), Operation::KeyReleased(s)]);
                        }
                        c if c.is_control() => {}
                        c => ops.extend([Operation::UnicodeKeyPressed(c), Operation::UnicodeKeyReleased(c)]),
                    }
                }
            }
            Hand::Locks { caps, num, scroll } => {
                let mut f = SynchronizeFlags::empty();
                f.set(SynchronizeFlags::CAPS_LOCK, caps);
                f.set(SynchronizeFlags::NUM_LOCK, num);
                f.set(SynchronizeFlags::SCROLL_LOCK, scroll);
                return self.input(&[FastPathInputEvent::SyncEvent(f)]).await;
            }
            Hand::Release => {
                let e = self.keys.release_all();
                return self.input(&e).await;
            }
            Hand::Clip { text } => {
                if text.len() > CLIP || self.ours.as_ref() == Some(&text) {
                    return Ok(());
                }
                self.ours = Some(text);
                if self.clip_open
                    && let Some(b) = self.stage.get_svc_processor_mut::<CliprdrClient>()
                {
                    let m = b.initiate_copy(offer(self.ours.as_ref())).map_err(broken)?;
                    let b = self.stage.process_svc_processor_messages(m).map_err(broken)?;
                    self.write(&b).await?;
                }
                return Ok(());
            }
            Hand::Size { width, height, scale } => {
                self.resize = Some((Instant::now() + Duration::from_millis(400), size(width, height), scale.clamp(100, 500)));
                return Ok(());
            }
            Hand::Shown { seq } => {
                while self.unseen.front().is_some_and(|s| seq.wrapping_sub(*s) < 1 << 31) {
                    self.unseen.pop_front();
                }
                return Ok(());
            }
        }
        let e = self.keys.apply(ops);
        self.input(&e).await
    }
    async fn input(&mut self, e: &[FastPathInputEvent]) -> Result<(), Fail> {
        self.typing.extend(e.iter().cloned());
        if self.pause.is_none() { self.type_some().await } else { Ok(()) }
    }
    /// Passes on a few of the waiting events. Windows loses letters of a longer text that comes at once.
    async fn type_some(&mut self) -> Result<(), Fail> {
        let n = self.typing.len().min(AT_ONCE);
        let now: Vec<_> = self.typing.drain(..n).collect();
        self.pause = (!self.typing.is_empty()).then(|| Instant::now() + PAUSE);
        if !now.is_empty() {
            let o = self.stage.process_fastpath_input(&mut self.image, &now).map_err(broken)?;
            self.show(o).await?;
        }
        Ok(())
    }
}

fn offer(ours: Option<&String>) -> &'static [ClipboardFormat] {
    const TEXT: &[ClipboardFormat] = &[ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)];
    if ours.is_some() { TEXT } else { &[] }
}

/// The place of a key on the keyboard, from the name browsers give it.
fn scancode(code: &str) -> Option<u16> {
    const ROWS: [(u16, &str); 4] = [(0x10, "QWERTYUIOP"), (0x1E, "ASDFGHJKL"), (0x2C, "ZXCVBNM"), (0x02, "1234567890")];
    if let Some(k) = code.strip_prefix("Key").or_else(|| code.strip_prefix("Digit")).filter(|k| k.len() == 1) {
        return ROWS.iter().find_map(|(first, row)| Some(first + row.find(k)? as u16));
    }
    if let Some(n) = code.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()) {
        return match n {
            1..=10 => Some(0x3A + n),
            11 | 12 => Some(0x4C + n),
            13..=23 => Some(0x57 + n),
            24 => Some(0x76),
            _ => None,
        };
    }
    Some(match code {
        "Escape" => 0x01,
        "Minus" => 0x0C,
        "Equal" => 0x0D,
        "Backspace" => 0x0E,
        "Tab" => 0x0F,
        "BracketLeft" => 0x1A,
        "BracketRight" => 0x1B,
        "Enter" => 0x1C,
        "ControlLeft" => 0x1D,
        "Semicolon" => 0x27,
        "Quote" => 0x28,
        "Backquote" => 0x29,
        "ShiftLeft" => 0x2A,
        "Backslash" | "IntlHash" => 0x2B,
        "Comma" => 0x33,
        "Period" => 0x34,
        "Slash" => 0x35,
        "ShiftRight" => 0x36,
        "NumpadMultiply" => 0x37,
        "AltLeft" => 0x38,
        "Space" => 0x39,
        "CapsLock" => 0x3A,
        "NumLock" => 0x45,
        "ScrollLock" => 0x46,
        "Numpad7" => 0x47,
        "Numpad8" => 0x48,
        "Numpad9" => 0x49,
        "NumpadSubtract" => 0x4A,
        "Numpad4" => 0x4B,
        "Numpad5" => 0x4C,
        "Numpad6" => 0x4D,
        "NumpadAdd" => 0x4E,
        "Numpad1" => 0x4F,
        "Numpad2" => 0x50,
        "Numpad3" => 0x51,
        "Numpad0" => 0x52,
        "NumpadDecimal" => 0x53,
        "IntlBackslash" => 0x56,
        "KanaMode" => 0x70,
        "IntlRo" => 0x73,
        "Convert" => 0x79,
        "NonConvert" => 0x7B,
        "IntlYen" => 0x7D,
        "NumpadEnter" => 0xE01C,
        "ControlRight" => 0xE01D,
        "NumpadDivide" => 0xE035,
        "PrintScreen" => 0xE037,
        "AltRight" => 0xE038,
        "Pause" => 0xE046,
        "Home" => 0xE047,
        "ArrowUp" => 0xE048,
        "PageUp" => 0xE049,
        "ArrowLeft" => 0xE04B,
        "ArrowRight" => 0xE04D,
        "End" => 0xE04F,
        "ArrowDown" => 0xE050,
        "PageDown" => 0xE051,
        "Insert" => 0xE052,
        "Delete" => 0xE053,
        "MetaLeft" => 0xE05B,
        "MetaRight" => 0xE05C,
        "ContextMenu" => 0xE05D,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_their_place() {
        for (code, want) in [
            ("KeyQ", 0x10),
            ("KeyP", 0x19),
            ("KeyA", 0x1E),
            ("KeyM", 0x32),
            ("Digit1", 2),
            ("Digit0", 11),
            ("F1", 0x3B),
            ("F10", 0x44),
            ("F11", 0x57),
            ("F12", 0x58),
            ("F13", 0x64),
            ("Delete", 0xE053),
        ] {
            assert_eq!(scancode(code), Some(want), "{code}");
        }
        assert_eq!((scancode("KeyÄ"), scancode("Key"), scancode("F99"), scancode("Power")), (None, None, None, None));
    }

    #[test]
    fn sizes_fit_what_windows_takes() {
        assert_eq!(size(1281, 719), DesktopSize { width: 1280, height: 719 });
        assert_eq!(size(10, 60000), DesktopSize { width: 200, height: 2400 });
    }
}
