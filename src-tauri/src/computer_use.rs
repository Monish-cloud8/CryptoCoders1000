//! Host-owned computer use for Agent Mode.
//!
//! FlagForge AI embeds cua-driver as a daemon child so Accessibility and Screen
//! Recording stay attributed to this app. Agent CLIs receive only an MCP proxy
//! pointed at that daemon's private socket — they never spawn `serve`.

use crate::plugins::{self, PluginLaunch};
use crate::session::LaunchPlan;
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::GenericImageView;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const SERVER_ID: &str = "computer-use";
pub const HOST_BUNDLE_ID: &str = "com.proofstack.desktop";
pub const SESSION_LABEL: &str = "proofstack";

const STATE_FILE: &str = "state.json";
const SOCKET_NAME: &str = "cua.sock";
const DAEMON_READY_TIMEOUT: Duration = Duration::from_secs(8);
const REMOTE_DRIVER_CALL_TIMEOUT: Duration = Duration::from_secs(15);
const REMOTE_SNAPSHOT_TTL: Duration = Duration::from_secs(90);
const REMOTE_SESSION_LABEL: &str = "proofstack-remote";
pub const MAX_REMOTE_TYPE_TEXT_BYTES: usize = 4 * 1024;
pub const MAX_REMOTE_SCROLL_AMOUNT: u8 = 20;
pub const MAX_REMOTE_SNAPSHOT_JPEG_BYTES: usize = 160 * 1024;

/// Where an Agent Mode launch came from. Remote is gated separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComputerUseOrigin {
    LocalAgentMode,
    RemoteAgentMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
struct PersistedState {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    allow_remote_computer_use: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ComputerUseStatus {
    pub enabled: bool,
    pub allow_remote_computer_use: bool,
    pub accessibility: bool,
    pub screen_recording: bool,
    pub driver_path: Option<String>,
    pub daemon_running: bool,
    pub ready: bool,
    /// Safe for the UI. Never invents a grant.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteComputerStatus {
    pub enabled: bool,
    pub allow_remote_computer_use: bool,
    pub accessibility: bool,
    pub screen_recording: bool,
    pub daemon_running: bool,
    pub ready: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteComputerSnapshot {
    pub snapshot_id: String,
    pub mime_type: String,
    pub image_base64: String,
    pub width: u32,
    pub height: u32,
    pub desktop_width: u32,
    pub desktop_height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteComputerError {
    PermissionDenied,
    NotReady,
    InvalidInput,
    StaleSnapshot,
    MessageTooLarge,
    DriverFailed,
    Internal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteClickKind {
    Tap,
    DoubleClick,
    RightClick,
}

struct DaemonSlot {
    child: Option<Child>,
    socket: PathBuf,
}

#[derive(Debug, Clone)]
struct RemoteSnapshotGeometry {
    id: String,
    image_width: u32,
    image_height: u32,
    desktop_width: u32,
    desktop_height: u32,
    captured_at: Instant,
}

#[derive(Debug, Clone, Copy)]
enum RemoteDriverTool {
    DesktopState,
    Click,
    Scroll,
    TypeText,
    PressKey,
    Hotkey,
}

impl RemoteDriverTool {
    const fn name(self) -> &'static str {
        match self {
            Self::DesktopState => "get_desktop_state",
            Self::Click => "click",
            Self::Scroll => "scroll",
            Self::TypeText => "type_text",
            Self::PressKey => "press_key",
            Self::Hotkey => "hotkey",
        }
    }
}

fn root_slot() -> &'static Mutex<Option<PathBuf>> {
    static ROOT: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    ROOT.get_or_init(|| Mutex::new(None))
}

fn daemon_slot() -> &'static Mutex<Option<DaemonSlot>> {
    static DAEMON: OnceLock<Mutex<Option<DaemonSlot>>> = OnceLock::new();
    DAEMON.get_or_init(|| Mutex::new(None))
}

fn remote_snapshot_slot() -> &'static Mutex<Option<RemoteSnapshotGeometry>> {
    static SNAPSHOT: OnceLock<Mutex<Option<RemoteSnapshotGeometry>>> = OnceLock::new();
    SNAPSHOT.get_or_init(|| Mutex::new(None))
}

/// Published once at startup beside the plugins root.
pub fn publish_root(app_data: &Path) {
    if let Ok(mut slot) = root_slot().lock() {
        *slot = Some(app_data.join("computer-use"));
    }
}

fn root() -> Result<PathBuf, String> {
    root_slot()
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| "The computer-use folder is not available yet.".to_string())
}

fn state_path() -> Result<PathBuf, String> {
    Ok(root()?.join(STATE_FILE))
}

fn socket_path() -> Result<PathBuf, String> {
    Ok(root()?.join(SOCKET_NAME))
}

fn load_state() -> PersistedState {
    let Ok(path) = state_path() else {
        return PersistedState::default();
    };
    let Ok(text) = fs::read_to_string(&path) else {
        return PersistedState::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn save_state(state: &PersistedState) -> Result<(), String> {
    let dir = root()?;
    fs::create_dir_all(&dir)
        .map_err(|_| "The computer-use folder could not be created.".to_string())?;
    let path = dir.join(STATE_FILE);
    let body = serde_json::to_string_pretty(state)
        .map_err(|_| "The computer-use settings could not be encoded.".to_string())?;
    let tmp = dir.join("state.json.tmp");
    {
        let mut file = fs::File::create(&tmp)
            .map_err(|_| "The computer-use settings could not be written.".to_string())?;
        file.write_all(body.as_bytes())
            .map_err(|_| "The computer-use settings could not be written.".to_string())?;
        let _ = file.sync_all();
    }
    fs::rename(&tmp, &path)
        .map_err(|_| "The computer-use settings could not be saved.".to_string())?;
    Ok(())
}

/// Resolve cua-driver: env override, then PATH, then common install locations.
pub fn resolve_driver() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("CUA_DRIVER_PATH") {
        let candidate = PathBuf::from(path);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    if let Some(path) = which("cua-driver") {
        return Some(path);
    }
    #[cfg(target_os = "macos")]
    {
        let nested = PathBuf::from("/Applications/CuaDriver.app/Contents/MacOS/cua-driver");
        if is_executable(&nested) {
            return Some(nested);
        }
    }
    None
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|meta| meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(target_os = "macos")]
mod tcc {
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;
    use std::ffi::c_void;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> u8;
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightScreenCaptureAccess() -> u8;
        fn CGRequestScreenCaptureAccess() -> u8;
    }

    pub fn accessibility_granted() -> bool {
        unsafe { AXIsProcessTrusted() != 0 }
    }

    pub fn request_accessibility() -> bool {
        let key = CFString::new("AXTrustedCheckOptionPrompt");
        let value = CFBoolean::true_value();
        let dict = CFDictionary::from_CFType_pairs(&[(key.as_CFType(), value.as_CFType())]);
        unsafe { AXIsProcessTrustedWithOptions(dict.as_concrete_TypeRef() as *const c_void) != 0 }
    }

    pub fn screen_recording_granted() -> bool {
        unsafe { CGPreflightScreenCaptureAccess() != 0 }
    }

    pub fn request_screen_recording() -> bool {
        unsafe { CGRequestScreenCaptureAccess() != 0 }
    }
}

#[cfg(not(target_os = "macos"))]
mod tcc {
    pub fn accessibility_granted() -> bool {
        true
    }
    pub fn request_accessibility() -> bool {
        true
    }
    pub fn screen_recording_granted() -> bool {
        true
    }
    pub fn request_screen_recording() -> bool {
        true
    }
}

fn daemon_is_running() -> bool {
    let Ok(mut guard) = daemon_slot().lock() else {
        return false;
    };
    let Some(slot) = guard.as_mut() else {
        return false;
    };
    if !slot.socket.exists() {
        return false;
    }
    match slot.child.as_mut() {
        Some(child) => match child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) | Err(_) => {
                slot.child = None;
                false
            }
        },
        None => false,
    }
}

fn embedded_env(driver_ignored: &Path) -> Vec<(String, String)> {
    let _ = driver_ignored;
    vec![
        ("CUA_DRIVER_EMBEDDED".to_string(), "1".to_string()),
        (
            "CUA_DRIVER_HOST_BUNDLE_ID".to_string(),
            HOST_BUNDLE_ID.to_string(),
        ),
        (
            "CUA_DRIVER_PERMISSION_MODE".to_string(),
            "standard".to_string(),
        ),
    ]
}

/// Start the host-owned daemon when enablement and grants allow it.
pub fn ensure_daemon() -> Result<(), String> {
    let state = load_state();
    if !state.enabled {
        stop_daemon();
        return Ok(());
    }
    if !tcc::accessibility_granted() || !tcc::screen_recording_granted() {
        stop_daemon();
        return Ok(());
    }
    let driver =
        resolve_driver().ok_or_else(|| "cua-driver is not installed on this Mac.".to_string())?;
    if daemon_is_running() {
        return Ok(());
    }
    start_daemon(&driver)
}

fn start_daemon(driver: &Path) -> Result<(), String> {
    let dir = root()?;
    fs::create_dir_all(&dir)
        .map_err(|_| "The computer-use folder could not be created.".to_string())?;
    let socket = dir.join(SOCKET_NAME);
    let _ = fs::remove_file(&socket);

    let mut command = crate::process::command(driver);
    command
        .args(["serve", "--embedded", "--socket"])
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .envs(embedded_env(driver));
    let child = command
        .spawn()
        .map_err(|_| "The computer-use driver could not be started.".to_string())?;

    let deadline = Instant::now() + DAEMON_READY_TIMEOUT;
    while Instant::now() < deadline {
        if socket.exists() {
            if let Ok(mut guard) = daemon_slot().lock() {
                *guard = Some(DaemonSlot {
                    child: Some(child),
                    socket,
                });
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = Command::new("kill").arg(child.id().to_string()).status();
    Err("The computer-use driver did not become ready.".to_string())
}

pub fn stop_daemon() {
    if let Ok(mut guard) = daemon_slot().lock() {
        if let Some(mut slot) = guard.take() {
            if let Some(mut child) = slot.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            let _ = fs::remove_file(&slot.socket);
        }
    }
    if let Ok(socket) = socket_path() {
        let _ = fs::remove_file(socket);
    }
}

/// Best-effort end of the shared agent session, then leave the daemon up.
pub fn stop_session() {
    let Some(driver) = resolve_driver() else {
        return;
    };
    let Ok(socket) = socket_path() else {
        return;
    };
    if !socket.exists() {
        return;
    }
    let args = format!(r#"{{"session":"{SESSION_LABEL}"}}"#);
    let mut command = crate::process::command(&driver);
    command
        .args(["end_session", &args])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .envs(embedded_env(&driver));
    // Prefer the private socket when the CLI accepts it.
    command.env("CUA_DRIVER_SOCKET", socket.display().to_string());
    let _ = command.status();
}

pub fn status() -> ComputerUseStatus {
    let state = load_state();
    let accessibility = tcc::accessibility_granted();
    let screen_recording = tcc::screen_recording_granted();
    let driver_path = resolve_driver().map(|path| path.display().to_string());
    let daemon_running = daemon_is_running();
    let (ready, reason) = if !state.enabled {
        (false, Some("Computer use is turned off.".to_string()))
    } else if driver_path.is_none() {
        (
            false,
            Some("cua-driver is not installed. Install it, or set CUA_DRIVER_PATH.".to_string()),
        )
    } else if !accessibility && !screen_recording {
        (
            false,
            Some(
                "Grant Accessibility and Screen Recording to FlagForge AI in System Settings."
                    .to_string(),
            ),
        )
    } else if !accessibility {
        (
            false,
            Some("Grant Accessibility to FlagForge AI in System Settings.".to_string()),
        )
    } else if !screen_recording {
        (
            false,
            Some("Grant Screen Recording to FlagForge AI in System Settings.".to_string()),
        )
    } else if !daemon_running {
        (
            false,
            Some("The computer-use driver is not running yet.".to_string()),
        )
    } else {
        (true, None)
    };
    ComputerUseStatus {
        enabled: state.enabled,
        allow_remote_computer_use: state.allow_remote_computer_use,
        accessibility,
        screen_recording,
        driver_path,
        daemon_running,
        ready,
        reason,
    }
}

pub fn set_enabled(enabled: bool) -> Result<ComputerUseStatus, String> {
    let mut state = load_state();
    state.enabled = enabled;
    save_state(&state)?;
    if enabled {
        reconcile_skill(true);
        let _ = ensure_daemon();
    } else {
        reconcile_skill(false);
        stop_daemon();
    }
    Ok(status())
}

pub fn set_allow_remote(allow: bool) -> Result<ComputerUseStatus, String> {
    let mut state = load_state();
    state.allow_remote_computer_use = allow;
    save_state(&state)?;
    Ok(status())
}

pub fn request_permissions() -> ComputerUseStatus {
    let _ = tcc::request_accessibility();
    let _ = tcc::request_screen_recording();
    // Fresh TCC answers need a restarted daemon child.
    if load_state().enabled {
        stop_daemon();
        let _ = ensure_daemon();
    }
    status()
}

pub fn open_privacy_settings(kind: &str) -> Result<(), String> {
    let url = match kind {
        "accessibility" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        }
        "screenRecording" | "screen_recording" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        }
        _ => return Err("Unknown privacy pane.".to_string()),
    };
    Command::new("open")
        .arg(url)
        .status()
        .map_err(|_| "System Settings could not be opened.".to_string())?;
    Ok(())
}

fn injection_allowed(origin: ComputerUseOrigin) -> bool {
    let state = load_state();
    if !state.enabled {
        return false;
    }
    match origin {
        ComputerUseOrigin::LocalAgentMode => true,
        ComputerUseOrigin::RemoteAgentMode => state.allow_remote_computer_use,
    }
}

/// Enablement, origin gate, OS grants, and a resolved driver — before daemon up.
pub fn can_inject(origin: ComputerUseOrigin) -> bool {
    injection_allowed(origin)
        && tcc::accessibility_granted()
        && tcc::screen_recording_granted()
        && resolve_driver().is_some()
}

/// Whether Agent Mode may receive the computer-use MCP server right now.
pub fn ready_for(origin: ComputerUseOrigin) -> bool {
    can_inject(origin) && daemon_is_running()
}

pub fn remote_status() -> RemoteComputerStatus {
    let local = status();
    let ready = local.ready && local.allow_remote_computer_use;
    let reason = if ready {
        None
    } else if local.enabled && !local.allow_remote_computer_use {
        Some("Remote computer control is turned off on this desktop.".to_string())
    } else {
        local.reason.clone()
    };
    RemoteComputerStatus {
        enabled: local.enabled,
        allow_remote_computer_use: local.allow_remote_computer_use,
        accessibility: local.accessibility,
        screen_recording: local.screen_recording,
        daemon_running: local.daemon_running,
        ready,
        reason,
    }
}

fn prepare_remote_control() -> Result<(), RemoteComputerError> {
    let state = load_state();
    if !state.enabled
        || !state.allow_remote_computer_use
        || !tcc::accessibility_granted()
        || !tcc::screen_recording_granted()
    {
        return Err(RemoteComputerError::PermissionDenied);
    }
    if resolve_driver().is_none() {
        return Err(RemoteComputerError::NotReady);
    }
    ensure_daemon().map_err(|_| RemoteComputerError::NotReady)?;
    if !ready_for(ComputerUseOrigin::RemoteAgentMode) {
        return Err(RemoteComputerError::NotReady);
    }
    Ok(())
}

fn remote_desktop_target() -> serde_json::Value {
    serde_json::json!({ "kind": "desktop", "display_id": "primary" })
}

fn run_remote_driver_call(
    tool: RemoteDriverTool,
    args: serde_json::Value,
    screenshot_out: Option<&Path>,
) -> Result<(), RemoteComputerError> {
    let driver = resolve_driver().ok_or(RemoteComputerError::NotReady)?;
    let socket = socket_path().map_err(|_| RemoteComputerError::NotReady)?;
    if !socket.exists() {
        return Err(RemoteComputerError::NotReady);
    }
    let encoded = serde_json::to_string(&args).map_err(|_| RemoteComputerError::Internal)?;
    let mut command = crate::process::command(&driver);
    command
        .arg("call")
        .arg(tool.name())
        .arg(encoded)
        .arg("--socket")
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .envs(embedded_env(&driver));
    if let Some(path) = screenshot_out {
        command.arg("--screenshot-out-file").arg(path);
    }
    let mut child = command
        .spawn()
        .map_err(|_| RemoteComputerError::DriverFailed)?;
    let deadline = Instant::now() + REMOTE_DRIVER_CALL_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout = Vec::new();
                let mut stderr = Vec::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_end(&mut stdout);
                }
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_end(&mut stderr);
                }
                return if status.success() {
                    Ok(())
                } else {
                    Err(RemoteComputerError::DriverFailed)
                };
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RemoteComputerError::DriverFailed);
            }
            Err(_) => return Err(RemoteComputerError::DriverFailed),
        }
    }
}

struct RemoteCaptureFile(PathBuf);

impl Drop for RemoteCaptureFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn encode_remote_snapshot(
    image: &image::DynamicImage,
) -> Result<(Vec<u8>, u32, u32), RemoteComputerError> {
    const CANDIDATES: &[(u32, u8)] = &[
        (1280, 58),
        (1120, 54),
        (960, 50),
        (800, 46),
        (640, 42),
        (512, 36),
        (384, 30),
        (320, 26),
        (256, 22),
    ];
    for &(max_dimension, quality) in CANDIDATES {
        let resized = image.thumbnail(max_dimension, max_dimension).to_rgb8();
        let width = resized.width();
        let height = resized.height();
        let mut encoded = Vec::new();
        JpegEncoder::new_with_quality(&mut encoded, quality)
            .encode(
                resized.as_raw(),
                width,
                height,
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|_| RemoteComputerError::Internal)?;
        if encoded.len() <= MAX_REMOTE_SNAPSHOT_JPEG_BYTES {
            return Ok((encoded, width, height));
        }
    }
    Err(RemoteComputerError::MessageTooLarge)
}

pub fn remote_snapshot() -> Result<RemoteComputerSnapshot, RemoteComputerError> {
    prepare_remote_control()?;
    let capture = RemoteCaptureFile(
        root()
            .map_err(|_| RemoteComputerError::Internal)?
            .join(format!("remote-snapshot-{}.png", Uuid::new_v4())),
    );
    run_remote_driver_call(
        RemoteDriverTool::DesktopState,
        serde_json::json!({ "session": REMOTE_SESSION_LABEL }),
        Some(&capture.0),
    )?;
    let image = image::open(&capture.0).map_err(|_| RemoteComputerError::DriverFailed)?;
    let (desktop_width, desktop_height) = image.dimensions();
    if desktop_width == 0 || desktop_height == 0 {
        return Err(RemoteComputerError::DriverFailed);
    }
    let (jpeg, width, height) = encode_remote_snapshot(&image)?;
    let snapshot_id = format!("snap_{}", Uuid::new_v4());
    if let Ok(mut slot) = remote_snapshot_slot().lock() {
        *slot = Some(RemoteSnapshotGeometry {
            id: snapshot_id.clone(),
            image_width: width,
            image_height: height,
            desktop_width,
            desktop_height,
            captured_at: Instant::now(),
        });
    } else {
        return Err(RemoteComputerError::Internal);
    }
    Ok(RemoteComputerSnapshot {
        snapshot_id,
        mime_type: "image/jpeg".to_string(),
        image_base64: base64::engine::general_purpose::STANDARD.encode(jpeg),
        width,
        height,
        desktop_width,
        desktop_height,
    })
}

fn map_remote_snapshot_point(
    snapshot_id: &str,
    x: f64,
    y: f64,
) -> Result<(f64, f64), RemoteComputerError> {
    if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
        return Err(RemoteComputerError::InvalidInput);
    }
    let slot = remote_snapshot_slot()
        .lock()
        .map_err(|_| RemoteComputerError::Internal)?;
    let snapshot = slot.as_ref().ok_or(RemoteComputerError::StaleSnapshot)?;
    if snapshot.id != snapshot_id || snapshot.captured_at.elapsed() > REMOTE_SNAPSHOT_TTL {
        return Err(RemoteComputerError::StaleSnapshot);
    }
    if x >= f64::from(snapshot.image_width) || y >= f64::from(snapshot.image_height) {
        return Err(RemoteComputerError::InvalidInput);
    }
    Ok((
        x * f64::from(snapshot.desktop_width) / f64::from(snapshot.image_width),
        y * f64::from(snapshot.desktop_height) / f64::from(snapshot.image_height),
    ))
}

pub fn remote_click(
    snapshot_id: &str,
    x: f64,
    y: f64,
    kind: RemoteClickKind,
) -> Result<(), RemoteComputerError> {
    prepare_remote_control()?;
    let (x, y) = map_remote_snapshot_point(snapshot_id, x, y)?;
    let (button, count) = match kind {
        RemoteClickKind::Tap => ("left", 1),
        RemoteClickKind::DoubleClick => ("left", 2),
        RemoteClickKind::RightClick => ("right", 1),
    };
    run_remote_driver_call(
        RemoteDriverTool::Click,
        serde_json::json!({
            "target": remote_desktop_target(),
            "scope": "desktop",
            "x": x,
            "y": y,
            "button": button,
            "count": count,
            "session": REMOTE_SESSION_LABEL
        }),
        None,
    )
}

pub fn remote_scroll(
    snapshot_id: &str,
    x: f64,
    y: f64,
    direction: &str,
    amount: u8,
) -> Result<(), RemoteComputerError> {
    prepare_remote_control()?;
    if !matches!(direction, "up" | "down" | "left" | "right")
        || !(1..=MAX_REMOTE_SCROLL_AMOUNT).contains(&amount)
    {
        return Err(RemoteComputerError::InvalidInput);
    }
    let (x, y) = map_remote_snapshot_point(snapshot_id, x, y)?;
    run_remote_driver_call(
        RemoteDriverTool::Scroll,
        serde_json::json!({
            "target": remote_desktop_target(),
            "scope": "desktop",
            "x": x,
            "y": y,
            "direction": direction,
            "amount": amount,
            "by": "line",
            "session": REMOTE_SESSION_LABEL
        }),
        None,
    )
}

pub fn remote_type_text(text: &str) -> Result<(), RemoteComputerError> {
    prepare_remote_control()?;
    if text.is_empty() || text.len() > MAX_REMOTE_TYPE_TEXT_BYTES {
        return Err(RemoteComputerError::InvalidInput);
    }
    run_remote_driver_call(
        RemoteDriverTool::TypeText,
        serde_json::json!({
            "target": remote_desktop_target(),
            "scope": "desktop",
            "text": text,
            "session": REMOTE_SESSION_LABEL
        }),
        None,
    )
}

fn allowed_remote_key(key: &str) -> bool {
    (key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric())
        || matches!(
            key,
            "return"
                | "tab"
                | "escape"
                | "up"
                | "down"
                | "left"
                | "right"
                | "space"
                | "delete"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "f1"
                | "f2"
                | "f3"
                | "f4"
                | "f5"
                | "f6"
                | "f7"
                | "f8"
                | "f9"
                | "f10"
                | "f11"
                | "f12"
        )
}

fn allowed_remote_modifier(modifier: &str) -> bool {
    matches!(modifier, "cmd" | "shift" | "option" | "ctrl")
}

pub fn remote_press_key(key: &str) -> Result<(), RemoteComputerError> {
    prepare_remote_control()?;
    if !allowed_remote_key(key) {
        return Err(RemoteComputerError::InvalidInput);
    }
    run_remote_driver_call(
        RemoteDriverTool::PressKey,
        serde_json::json!({
            "target": remote_desktop_target(),
            "scope": "desktop",
            "key": key,
            "session": REMOTE_SESSION_LABEL
        }),
        None,
    )
}

pub fn remote_hotkey(key: &str, modifiers: &[&str]) -> Result<(), RemoteComputerError> {
    prepare_remote_control()?;
    if !allowed_remote_key(key)
        || modifiers.is_empty()
        || modifiers.len() > 4
        || modifiers
            .iter()
            .any(|value| !allowed_remote_modifier(value))
    {
        return Err(RemoteComputerError::InvalidInput);
    }
    for (index, modifier) in modifiers.iter().enumerate() {
        if modifiers[..index].contains(modifier) {
            return Err(RemoteComputerError::InvalidInput);
        }
    }
    let mut keys = modifiers
        .iter()
        .map(|value| (*value).to_string())
        .collect::<Vec<_>>();
    keys.push(key.to_string());
    run_remote_driver_call(
        RemoteDriverTool::Hotkey,
        serde_json::json!({
            "target": remote_desktop_target(),
            "scope": "desktop",
            "keys": keys,
            "session": REMOTE_SESSION_LABEL
        }),
        None,
    )
}

/// Merge computer use into an Agent Mode launch plan. No-op when not ready.
pub fn apply_to_plan(plan: &mut LaunchPlan, origin: ComputerUseOrigin) {
    if !crate::agents::manifest(&plan.runtime_id).is_some_and(|manifest| manifest.capabilities.mcp)
    {
        return;
    }
    if !can_inject(origin) {
        return;
    }
    let _ = ensure_daemon();
    if !daemon_is_running() {
        return;
    }
    let Some(driver) = resolve_driver() else {
        return;
    };
    let Ok(socket) = socket_path() else {
        return;
    };
    if !socket.exists() {
        return;
    }

    let command = vec![
        driver.display().to_string(),
        "mcp".to_string(),
        "--embedded".to_string(),
        "--socket".to_string(),
        socket.display().to_string(),
    ];

    // Rebuild the PluginLaunch view of whatever plugins already landed on this
    // plan, then append the computer-use proxy.
    let existing = PluginLaunch {
        provider_ids: plugins::launch_injection(&plan.runtime_id).provider_ids,
        environment: plan.plugin_environment.clone(),
        arguments: Vec::new(),
        mcp_config_path: plan.plugin_mcp_config.clone(),
    };
    let merged = plugins::merge_stdio_server(
        existing,
        &plan.runtime_id,
        SERVER_ID,
        command,
        embedded_env(&driver),
    );

    for (key, value) in merged.environment {
        plan.plugin_environment
            .retain(|(existing, _)| existing != &key);
        plan.plugin_environment.push((key, value));
    }
    if !merged.arguments.is_empty() {
        strip_mcp_args(&mut plan.args);
        plan.args.extend(merged.arguments);
    }
    if let Some(path) = merged.mcp_config_path {
        plan.plugin_mcp_config = Some(path);
    }
}

/// Plugin ids that Agent Mode should describe, including computer use when ready.
pub fn injected_provider_ids(runtime_id: &str, origin: ComputerUseOrigin) -> Vec<String> {
    let mut ids = plugins::launch_injection(runtime_id).provider_ids;
    if ready_for(origin) && !ids.iter().any(|id| id == SERVER_ID) {
        ids.push(SERVER_ID.to_string());
    }
    ids
}

fn strip_mcp_args(args: &mut Vec<String>) {
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--mcp-config" || arg == "--allowedTools" {
            i += 2;
            continue;
        }
        if arg == "-c" {
            let value = args.get(i + 1).map(String::as_str).unwrap_or("");
            if value.starts_with("mcp_servers.") {
                i += 2;
                continue;
            }
        }
        out.push(args[i].clone());
        i += 1;
    }
    *args = out;
}

const SKILL_BODY: &str = r#"---
name: computer-use
description: Operate the user's Mac through FlagForge AI's computer-use MCP tools. Use when the user asks to click, type, open apps, fill UI, or do anything that requires looking at or controlling the screen.
---

# Computer use

Tools live on the `computer-use` MCP server. Prefer them over Bash for any GUI work.

## Loop

1. `launch_app` (bundle id) — never `open`, osascript, or cliclick.
2. `get_window_state(pid, window_id)` — tree + screenshot. Indices from earlier turns are stale.
3. Act with `element_token` (AX). Use pixel `x,y` only when the tree is `degraded`, the action is `suspected_noop`, or the tree disagrees with the screenshot.
4. `verify_state` (or a fresh snapshot) after every action.
5. Pass `session: "proofstack"` on tools that accept it.

## Rules

- Do not steal focus. Background delivery is the default.
- Ask before `delivery_mode: "foreground"`.
- Do not delete, send, submit, quit, or discard unsaved work unless the user asked for that exact step.
- Do not drive GUIs with Bash.
"#;

fn skill_destinations() -> Vec<PathBuf> {
    let Some(home) = dirs_home() else {
        return Vec::new();
    };
    vec![
        home.join(".claude/skills/computer-use"),
        home.join(".agents/skills/computer-use"),
        home.join(".config/opencode/skills/computer-use"),
    ]
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn reconcile_skill(enabled: bool) {
    for dir in skill_destinations() {
        let file = dir.join("SKILL.md");
        if enabled {
            let _ = fs::create_dir_all(&dir);
            let _ = fs::write(&file, SKILL_BODY);
        } else if file.exists() {
            // Only remove the copy we own: match the bundled body prefix.
            if fs::read_to_string(&file)
                .ok()
                .is_some_and(|text| text.starts_with("---\nname: computer-use\n"))
            {
                let _ = fs::remove_file(&file);
                let _ = fs::remove_dir(&dir);
            }
        }
    }
}

/* --- tauri commands --- */

#[tauri::command]
pub fn computer_use_status() -> ComputerUseStatus {
    status()
}

#[tauri::command]
pub fn computer_use_set_enabled(enabled: bool) -> Result<ComputerUseStatus, String> {
    set_enabled(enabled)
}

#[tauri::command]
pub fn computer_use_set_allow_remote(allow: bool) -> Result<ComputerUseStatus, String> {
    set_allow_remote(allow)
}

#[tauri::command]
pub fn computer_use_request_permissions() -> ComputerUseStatus {
    request_permissions()
}

#[tauri::command]
pub fn computer_use_open_settings(kind: String) -> Result<(), String> {
    open_privacy_settings(&kind)
}

#[tauri::command]
pub fn computer_use_stop_session() {
    stop_session();
}

#[cfg(test)]
mod tests;
