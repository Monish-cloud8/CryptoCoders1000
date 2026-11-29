//! Narrow simulator input API. No arbitrary command strings.

use super::display::{self, map_point};
use super::permissions;
use super::simctl;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SimulatorInput {
    Tap {
        x: f64,
        y: f64,
    },
    Drag {
        from_x: f64,
        from_y: f64,
        to_x: f64,
        to_y: f64,
        duration_ms: u32,
    },
    Scroll {
        dx: f64,
        dy: f64,
    },
    Text {
        value: String,
    },
    Key {
        key: String,
    },
    Home,
    Lock,
    Rotate {
        orientation: String,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequest {
    pub udid: String,
    pub input: SimulatorInput,
    #[serde(default)]
    pub view_width: f64,
    #[serde(default)]
    pub view_height: f64,
    #[serde(default)]
    pub capture_width: f64,
    #[serde(default)]
    pub capture_height: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InputResult {
    pub ok: bool,
}

const ALLOWED_KEYS: &[&str] = &[
    "return",
    "enter",
    "tab",
    "escape",
    "delete",
    "backspace",
    "space",
    "up",
    "down",
    "left",
    "right",
];

pub fn send(request: InputRequest) -> Result<InputResult, String> {
    simctl::validate_udid(&request.udid)?;
    match request.input {
        SimulatorInput::Tap { x, y } => {
            let (sx, sy) = map_to_screen(&request, x, y)?;
            click(sx, sy)?;
        }
        SimulatorInput::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
            duration_ms,
        } => {
            let (x1, y1) = map_to_screen(&request, from_x, from_y)?;
            let (x2, y2) = map_to_screen(&request, to_x, to_y)?;
            drag(x1, y1, x2, y2, duration_ms.min(2_000))?;
        }
        SimulatorInput::Scroll { dx, dy } => {
            if !dx.is_finite() || !dy.is_finite() || dx.abs() > 10_000.0 || dy.abs() > 10_000.0 {
                return Err("That scroll delta is not valid.".into());
            }
            scroll(dx, dy)?;
        }
        SimulatorInput::Text { value } => {
            if value.len() > 4_096 {
                return Err("Typed text is too large.".into());
            }
            type_text(&value)?;
        }
        SimulatorInput::Key { key } => {
            let normalized = key.to_ascii_lowercase();
            if !ALLOWED_KEYS.contains(&normalized.as_str()) && normalized.len() != 1 {
                return Err("That key is not allowed.".into());
            }
            press_key(&normalized)?;
        }
        SimulatorInput::Home => simulator_shortcut("h", true, true, false)?,
        SimulatorInput::Lock => simulator_shortcut("l", true, false, false)?,
        SimulatorInput::Rotate { orientation } => match orientation.as_str() {
            "left" | "landscape-left" => simulator_shortcut("left", true, false, false)?,
            "right" | "landscape-right" => simulator_shortcut("right", true, false, false)?,
            "portrait" => simulator_shortcut("up", true, false, false)?,
            "upside-down" | "portrait-upside-down" => {
                simulator_shortcut("down", true, false, false)?
            }
            other => return Err(format!("Unknown orientation `{other}`.")),
        },
    }
    Ok(InputResult { ok: true })
}

fn map_to_screen(request: &InputRequest, x: f64, y: f64) -> Result<(f64, f64), String> {
    let view_w = if request.view_width > 0.0 {
        request.view_width
    } else {
        1.0
    };
    let view_h = if request.view_height > 0.0 {
        request.view_height
    } else {
        1.0
    };
    let cap_w = if request.capture_width > 0.0 {
        request.capture_width
    } else {
        view_w
    };
    let cap_h = if request.capture_height > 0.0 {
        request.capture_height
    } else {
        view_h
    };
    let (local_x, local_y) = map_point(x, y, view_w, view_h, cap_w, cap_h)?;
    let window = display::find_simulator_window(&request.udid)?;
    let scale_x = window.width as f64 / cap_w.max(1.0);
    let scale_y = window.height as f64 / cap_h.max(1.0);
    Ok((window.x + local_x * scale_x, window.y + local_y * scale_y))
}

#[cfg(target_os = "macos")]
fn click(x: f64, y: f64) -> Result<(), String> {
    macos_events::click(x, y)
}
#[cfg(not(target_os = "macos"))]
fn click(_: f64, _: f64) -> Result<(), String> {
    Err("Simulator input is only available on macOS.".into())
}

#[cfg(target_os = "macos")]
fn drag(x1: f64, y1: f64, x2: f64, y2: f64, duration_ms: u32) -> Result<(), String> {
    macos_events::drag(x1, y1, x2, y2, duration_ms)
}
#[cfg(not(target_os = "macos"))]
fn drag(_: f64, _: f64, _: f64, _: f64, _: u32) -> Result<(), String> {
    Err("Simulator input is only available on macOS.".into())
}

#[cfg(target_os = "macos")]
fn scroll(dx: f64, dy: f64) -> Result<(), String> {
    macos_events::scroll(dx, dy)
}
#[cfg(not(target_os = "macos"))]
fn scroll(_: f64, _: f64) -> Result<(), String> {
    Err("Simulator input is only available on macOS.".into())
}

#[cfg(target_os = "macos")]
fn type_text(value: &str) -> Result<(), String> {
    macos_events::type_text(value)
}
#[cfg(not(target_os = "macos"))]
fn type_text(_: &str) -> Result<(), String> {
    Err("Simulator input is only available on macOS.".into())
}

#[cfg(target_os = "macos")]
fn press_key(key: &str) -> Result<(), String> {
    macos_events::press_key(key)
}
#[cfg(not(target_os = "macos"))]
fn press_key(_: &str) -> Result<(), String> {
    Err("Simulator input is only available on macOS.".into())
}

fn simulator_shortcut(key: &str, command: bool, shift: bool, option: bool) -> Result<(), String> {
    if !permissions::accessibility_granted() {
        return Err("Accessibility permission is required to send simulator keys.".into());
    }
    #[cfg(target_os = "macos")]
    {
        macos_events::hotkey(key, command, shift, option)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (key, command, shift, option);
        Err("Simulator input is only available on macOS.".into())
    }
}

#[cfg(target_os = "macos")]
mod macos_events {
    use super::permissions;
    use core_graphics::event::{
        CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGKeyCode, CGMouseButton, KeyCode,
    };
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use core_graphics::geometry::CGPoint;
    use std::thread;
    use std::time::Duration;

    fn source() -> Result<CGEventSource, String> {
        if !permissions::accessibility_granted() {
            return Err("Accessibility permission is required to send simulator input.".into());
        }
        CGEventSource::new(CGEventSourceStateID::HIDSystemState)
            .map_err(|_| "Could not create an input event source.".to_string())
    }

    pub fn click(x: f64, y: f64) -> Result<(), String> {
        let source = source()?;
        let point = CGPoint::new(x, y);
        let down = CGEvent::new_mouse_event(
            source.clone(),
            CGEventType::LeftMouseDown,
            point,
            CGMouseButton::Left,
        )
        .map_err(|_| "Could not build a mouse event.".to_string())?;
        let up =
            CGEvent::new_mouse_event(source, CGEventType::LeftMouseUp, point, CGMouseButton::Left)
                .map_err(|_| "Could not build a mouse event.".to_string())?;
        down.post(CGEventTapLocation::HID);
        up.post(CGEventTapLocation::HID);
        Ok(())
    }

    pub fn drag(x1: f64, y1: f64, x2: f64, y2: f64, duration_ms: u32) -> Result<(), String> {
        let source = source()?;
        let start = CGPoint::new(x1, y1);
        let down = CGEvent::new_mouse_event(
            source.clone(),
            CGEventType::LeftMouseDown,
            start,
            CGMouseButton::Left,
        )
        .map_err(|_| "Could not build a mouse event.".to_string())?;
        down.post(CGEventTapLocation::HID);
        let steps = (duration_ms / 16).clamp(2, 40);
        for step in 1..=steps {
            let t = f64::from(step) / f64::from(steps);
            let point = CGPoint::new(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t);
            let move_event = CGEvent::new_mouse_event(
                source.clone(),
                CGEventType::LeftMouseDragged,
                point,
                CGMouseButton::Left,
            )
            .map_err(|_| "Could not build a mouse event.".to_string())?;
            move_event.post(CGEventTapLocation::HID);
            thread::sleep(Duration::from_millis(16));
        }
        let up = CGEvent::new_mouse_event(
            source,
            CGEventType::LeftMouseUp,
            CGPoint::new(x2, y2),
            CGMouseButton::Left,
        )
        .map_err(|_| "Could not build a mouse event.".to_string())?;
        up.post(CGEventTapLocation::HID);
        Ok(())
    }

    pub fn scroll(dx: f64, dy: f64) -> Result<(), String> {
        drag(0.0, 0.0, dx, dy, 240)
    }

    pub fn type_text(value: &str) -> Result<(), String> {
        let source = source()?;
        let event = CGEvent::new_keyboard_event(source, 0, true)
            .map_err(|_| "Could not build a keyboard event.".to_string())?;
        event.set_string(value);
        event.post(CGEventTapLocation::HID);
        Ok(())
    }

    pub fn press_key(key: &str) -> Result<(), String> {
        let code = key_code(key).ok_or_else(|| "That key is not allowed.".to_string())?;
        post_key(code, false, false, false)
    }

    pub fn hotkey(key: &str, command: bool, shift: bool, option: bool) -> Result<(), String> {
        let code = key_code(key).ok_or_else(|| "That key is not allowed.".to_string())?;
        post_key(code, command, shift, option)
    }

    fn post_key(code: CGKeyCode, command: bool, shift: bool, option: bool) -> Result<(), String> {
        let source = source()?;
        let down = CGEvent::new_keyboard_event(source.clone(), code, true)
            .map_err(|_| "Could not build a keyboard event.".to_string())?;
        let up = CGEvent::new_keyboard_event(source, code, false)
            .map_err(|_| "Could not build a keyboard event.".to_string())?;
        let mut flags = CGEventFlags::CGEventFlagNull;
        if command {
            flags |= CGEventFlags::CGEventFlagCommand;
        }
        if shift {
            flags |= CGEventFlags::CGEventFlagShift;
        }
        if option {
            flags |= CGEventFlags::CGEventFlagAlternate;
        }
        if flags != CGEventFlags::CGEventFlagNull {
            down.set_flags(flags);
            up.set_flags(flags);
        }
        down.post(CGEventTapLocation::HID);
        up.post(CGEventTapLocation::HID);
        Ok(())
    }

    fn key_code(key: &str) -> Option<CGKeyCode> {
        Some(match key {
            "return" | "enter" => KeyCode::RETURN,
            "tab" => KeyCode::TAB,
            "escape" => 53,
            "delete" | "backspace" => KeyCode::DELETE,
            "space" => KeyCode::SPACE,
            "up" => 126,
            "down" => 125,
            "left" => 123,
            "right" => 124,
            "h" => 4,
            "l" => 37,
            other if other.len() == 1 => {
                let ch = other.chars().next()?;
                letter_code(ch)?
            }
            _ => return None,
        })
    }

    fn letter_code(ch: char) -> Option<CGKeyCode> {
        Some(match ch {
            'a' => 0,
            'h' => 4,
            'l' => 37,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_key_rejected() {
        let request = InputRequest {
            udid: "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE".into(),
            input: SimulatorInput::Key { key: "F13".into() },
            view_width: 100.0,
            view_height: 100.0,
            capture_width: 100.0,
            capture_height: 100.0,
        };
        assert!(send(request).is_err());
    }
}
