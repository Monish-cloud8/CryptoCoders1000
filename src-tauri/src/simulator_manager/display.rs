//! Simulator window capture.
//!
//! Temporary path: locate the Simulator.app window for the chosen device and
//! grab JPEG frames at an adaptive FPS. Frames stay capped; hidden/minimized
//! capture is 0 FPS. A native ScreenCaptureKit + IOSurface path should replace
//! this JPEG event bridge.

use super::simctl;
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

const TEMPORARY_CAPTURE: &str = "jpeg-event-bridge";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CapturePolicy {
    Hidden,
    Minimized,
    Unfocused,
    Idle,
    Interactive,
}

impl CapturePolicy {
    pub fn fps(self) -> u32 {
        match self {
            Self::Hidden | Self::Minimized => 0,
            Self::Unfocused => 3,
            Self::Idle => 15,
            Self::Interactive => 30,
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "hidden" => Ok(Self::Hidden),
            "minimized" => Ok(Self::Minimized),
            "unfocused" => Ok(Self::Unfocused),
            "idle" => Ok(Self::Idle),
            "interactive" => Ok(Self::Interactive),
            other => Err(format!("Unknown capture policy `{other}`.")),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayStatus {
    pub udid: Option<String>,
    pub running: bool,
    pub policy: CapturePolicy,
    pub fps: u32,
    pub window_id: Option<u32>,
    pub width: u32,
    pub height: u32,
    pub path: &'static str,
    pub screen_recording: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayFrame {
    pub udid: String,
    pub mime_type: String,
    pub image_base64: String,
    pub width: u32,
    pub height: u32,
    pub window_id: u32,
    pub captured_at_ms: u64,
    pub path: &'static str,
}

struct DisplayState {
    udid: Option<String>,
    policy: CapturePolicy,
    window_id: Option<u32>,
    width: u32,
    height: u32,
    max_edge: u32,
}

fn state() -> &'static Mutex<DisplayState> {
    static STATE: OnceLock<Mutex<DisplayState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(DisplayState {
            udid: None,
            policy: CapturePolicy::Hidden,
            window_id: None,
            width: 0,
            height: 0,
            max_edge: 720,
        })
    })
}

fn running_flag() -> &'static AtomicBool {
    static FLAG: OnceLock<AtomicBool> = OnceLock::new();
    FLAG.get_or_init(|| AtomicBool::new(false))
}

fn generation() -> &'static AtomicU32 {
    static GEN: OnceLock<AtomicU32> = OnceLock::new();
    GEN.get_or_init(|| AtomicU32::new(0))
}

pub fn status() -> DisplayStatus {
    let slot = state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    DisplayStatus {
        udid: slot.udid.clone(),
        running: running_flag().load(Ordering::SeqCst),
        policy: slot.policy,
        fps: slot.policy.fps(),
        window_id: slot.window_id,
        width: slot.width,
        height: slot.height,
        path: TEMPORARY_CAPTURE,
        screen_recording: super::permissions::screen_recording_granted(),
    }
}

pub fn set_policy(policy: CapturePolicy) {
    let mut slot = state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    slot.policy = policy;
}

pub fn snapshot(udid: &str, max_edge: u32) -> Result<DisplayFrame, String> {
    let edge = max_edge.max(240).min(1280);
    let mut last = None;
    for _ in 0..10 {
        match grab_frame(udid, 0, edge) {
            Ok(frame) => return Ok(frame),
            Err(error) => {
                last = Some(error);
                thread::sleep(Duration::from_millis(400));
            }
        }
    }
    Err(last.unwrap_or_else(|| "Could not capture the simulator.".into()))
}

pub fn open_simulator_app(udid: &str) {
    let _ = std::process::Command::new("/usr/bin/open")
        .args(["-a", "Simulator", "--args", "-CurrentDeviceUDID", udid])
        .status();
}

pub fn start<R: tauri::Runtime>(
    app: AppHandle<R>,
    udid: String,
    max_edge: Option<u32>,
) -> Result<DisplayStatus, String> {
    simctl::validate_udid(&udid)?;
    open_simulator_app(&udid);
    let window = match find_simulator_window(&udid) {
        Ok(window) => window,
        Err(_) => {
            std::thread::sleep(Duration::from_millis(800));
            find_simulator_window(&udid).unwrap_or(WindowInfo {
                id: 0,
                width: 390,
                height: 844,
                x: 0.0,
                y: 0.0,
                name: "Simulator".into(),
            })
        }
    };
    {
        let mut slot = state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        slot.udid = Some(udid.clone());
        slot.window_id = Some(window.id);
        slot.width = window.width;
        slot.height = window.height;
        slot.max_edge = max_edge.unwrap_or(720).clamp(240, 1280);
        if slot.policy == CapturePolicy::Hidden {
            slot.policy = CapturePolicy::Idle;
        }
    }
    let gen = generation().fetch_add(1, Ordering::SeqCst) + 1;
    running_flag().store(true, Ordering::SeqCst);
    let _ = super::pool::set_watched(&udid, true);
    thread::spawn(move || capture_loop(app, gen));
    Ok(status())
}

pub fn stop() -> DisplayStatus {
    generation().fetch_add(1, Ordering::SeqCst);
    running_flag().store(false, Ordering::SeqCst);
    let mut slot = state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(udid) = slot.udid.clone() {
        let _ = super::pool::set_watched(&udid, false);
    }
    slot.udid = None;
    slot.window_id = None;
    slot.policy = CapturePolicy::Hidden;
    drop(slot);
    status()
}

fn capture_loop<R: tauri::Runtime>(app: AppHandle<R>, gen: u32) {
    loop {
        if generation().load(Ordering::SeqCst) != gen {
            break;
        }
        let (policy, udid, window_id, max_edge) = {
            let slot = state()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (
                slot.policy,
                slot.udid.clone(),
                slot.window_id,
                slot.max_edge,
            )
        };
        let fps = policy.fps();
        if fps == 0 || udid.is_none() || window_id.is_none() {
            thread::sleep(Duration::from_millis(200));
            continue;
        }
        let started = Instant::now();
        if let (Some(udid), Some(window_id)) = (udid, window_id) {
            if let Ok(frame) = grab_frame(&udid, window_id, max_edge) {
                let _ = app.emit("simulator-frame", &frame);
                let mut slot = state()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                slot.width = frame.width;
                slot.height = frame.height;
            }
        }
        let frame_budget = Duration::from_millis(1000 / u64::from(fps.max(1)));
        if let Some(rest) = frame_budget.checked_sub(started.elapsed()) {
            thread::sleep(rest);
        }
    }
    running_flag().store(false, Ordering::SeqCst);
}

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub x: f64,
    pub y: f64,
    pub name: String,
}

pub fn find_simulator_window(udid: &str) -> Result<WindowInfo, String> {
    let device = simctl::find_device(udid)?;
    let windows = list_windows()?;
    windows
        .into_iter()
        .find(|window| {
            let owner_ok = window.owner.eq_ignore_ascii_case("Simulator")
                || window.owner.contains("Simulator");
            let name_ok = window.name.contains(&device.name)
                || window.name.contains(&device.os_version)
                || window.name.contains("iPhone")
                || window.name.contains("iPad");
            owner_ok && name_ok && window.width > 100 && window.height > 100
        })
        .map(|window| WindowInfo {
            id: window.id,
            width: window.width,
            height: window.height,
            x: window.x,
            y: window.y,
            name: window.name,
        })
        .ok_or_else(|| {
            "Could not find the Simulator window for this device. Boot it and grant Screen Recording.".into()
        })
}

#[derive(Debug, Clone)]
struct ListedWindow {
    id: u32,
    owner: String,
    name: String,
    width: u32,
    height: u32,
    x: f64,
    y: f64,
}

#[cfg(target_os = "macos")]
fn list_windows() -> Result<Vec<ListedWindow>, String> {
    macos::list_windows()
}

#[cfg(not(target_os = "macos"))]
fn list_windows() -> Result<Vec<ListedWindow>, String> {
    Err("Simulator display is only available on macOS.".into())
}

#[cfg(target_os = "macos")]
fn grab_frame(udid: &str, window_id: u32, max_edge: u32) -> Result<DisplayFrame, String> {
    macos::grab_frame(udid, window_id, max_edge)
}

#[cfg(not(target_os = "macos"))]
fn grab_frame(_udid: &str, _window_id: u32, _max_edge: u32) -> Result<DisplayFrame, String> {
    Err("Simulator display is only available on macOS.".into())
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use core_graphics::display::{kCGNullWindowID, kCGWindowListOptionOnScreenOnly};
    use std::ffi::c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *const c_void;
    }

    const K_CG_WINDOW_NUMBER: &str = "kCGWindowNumber";
    const K_CG_WINDOW_OWNER_NAME: &str = "kCGWindowOwnerName";
    const K_CG_WINDOW_NAME: &str = "kCGWindowName";

    pub fn list_windows() -> Result<Vec<ListedWindow>, String> {
        unsafe {
            let info = CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID);
            if info.is_null() {
                return Err("Could not list windows.".into());
            }
            let array = CFArray::<CFType>::wrap_under_create_rule(info as _);
            let bounds = window_bounds_via_osascript().unwrap_or((0.0, 0.0, 0, 0));
            let mut out = Vec::new();
            for item in array.iter() {
                let dict =
                    CFDictionary::<CFString, CFType>::wrap_under_get_rule(item.as_CFTypeRef() as _);
                let id = dict_u32(&dict, K_CG_WINDOW_NUMBER).unwrap_or(0);
                let owner = dict_string(&dict, K_CG_WINDOW_OWNER_NAME).unwrap_or_default();
                let name = dict_string(&dict, K_CG_WINDOW_NAME).unwrap_or_default();
                let (x, y, width, height) = bounds;
                if id == 0 {
                    continue;
                }
                out.push(ListedWindow {
                    id,
                    owner,
                    name,
                    width,
                    height,
                    x,
                    y,
                });
            }
            Ok(out)
        }
    }

    fn dict_u32(dict: &CFDictionary<CFString, CFType>, key: &str) -> Option<u32> {
        let key = CFString::new(key);
        let value = dict.find(&key)?;
        let number = value.downcast::<CFNumber>()?;
        number.to_i64().map(|n| n as u32)
    }

    fn dict_string(dict: &CFDictionary<CFString, CFType>, key: &str) -> Option<String> {
        let key = CFString::new(key);
        let value = dict.find(&key)?;
        value.downcast::<CFString>().map(|s| s.to_string())
    }

    fn window_bounds_via_osascript() -> Option<(f64, f64, u32, u32)> {
        const SCRIPT: &str = r#"tell application "System Events" to tell process "Simulator"
          set p to position of window 1
          set s to size of window 1
          return (item 1 of p as text) & "," & (item 2 of p as text) & "," & (item 1 of s as text) & "," & (item 2 of s as text)
        end tell"#;
        let output = std::process::Command::new("/usr/bin/osascript")
            .args(["-e", SCRIPT])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut parts = text.trim().split(',');
        let x = parts.next()?.parse().ok()?;
        let y = parts.next()?.parse().ok()?;
        let w = parts.next()?.parse().ok()?;
        let h = parts.next()?.parse().ok()?;
        Some((x, y, w, h))
    }

    pub fn grab_frame(udid: &str, window_id: u32, max_edge: u32) -> Result<DisplayFrame, String> {
        // Temporary JPEG bridge: simctl screenshot of the device framebuffer.
        // ScreenCaptureKit + IOSurface should replace this path.
        let dest = std::env::temp_dir().join(format!("proofstack-sim-{udid}.png"));
        simctl::screenshot(udid, &dest)?;
        let decoded = image::open(&dest)
            .map_err(|_| "Could not read the simulator screenshot.".to_string())?;
        let resized = decoded.thumbnail(max_edge, max_edge);
        let rgb = resized.to_rgb8();
        let mut encoded = Vec::new();
        JpegEncoder::new_with_quality(&mut encoded, 55)
            .encode(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|_| "Could not encode the simulator frame.".to_string())?;
        Ok(DisplayFrame {
            udid: udid.to_string(),
            mime_type: "image/jpeg".to_string(),
            image_base64: base64::engine::general_purpose::STANDARD.encode(encoded),
            width: rgb.width(),
            height: rgb.height(),
            window_id,
            captured_at_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            path: TEMPORARY_CAPTURE,
        })
    }
}

pub fn map_point(
    x: f64,
    y: f64,
    view_width: f64,
    view_height: f64,
    capture_width: f64,
    capture_height: f64,
) -> Result<(f64, f64), String> {
    if ![x, y, view_width, view_height, capture_width, capture_height]
        .iter()
        .all(|value| value.is_finite() && *value >= 0.0)
        || view_width == 0.0
        || view_height == 0.0
    {
        return Err("Those coordinates are not valid.".into());
    }
    let nx = (x / view_width).clamp(0.0, 1.0);
    let ny = (y / view_height).clamp(0.0, 1.0);
    Ok((nx * capture_width, ny * capture_height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_policy_is_zero_fps() {
        assert_eq!(CapturePolicy::Hidden.fps(), 0);
        assert_eq!(CapturePolicy::Minimized.fps(), 0);
        assert_eq!(CapturePolicy::Interactive.fps(), 30);
        assert_eq!(CapturePolicy::Idle.fps(), 15);
        assert_eq!(CapturePolicy::Unfocused.fps(), 3);
    }

    #[test]
    fn coordinate_mapping_scales_and_clamps() {
        let (x, y) = map_point(50.0, 25.0, 100.0, 50.0, 400.0, 200.0).unwrap();
        assert!((x - 200.0).abs() < f64::EPSILON);
        assert!((y - 100.0).abs() < f64::EPSILON);
        assert!(map_point(-1.0, 0.0, 100.0, 100.0, 10.0, 10.0).is_err());
    }
}
