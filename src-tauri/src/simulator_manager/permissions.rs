//! macOS permission probes for simulator display and input.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PermissionStatus {
    pub screen_recording: bool,
    pub accessibility: bool,
    pub xcode: bool,
    pub ios_runtime: bool,
    pub macos: bool,
}

#[cfg(target_os = "macos")]
mod tcc {
    use super::super::simctl;
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;
    use std::ffi::c_void;
    use std::path::Path;
    use std::process::Command;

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

    pub fn xcode_available() -> bool {
        Path::new("/Applications/Xcode.app").exists()
            || Command::new("/usr/bin/xcode-select")
                .arg("-p")
                .output()
                .map(|output| output.status.success())
                .unwrap_or(false)
    }

    pub fn ios_runtime_available() -> bool {
        simctl::list_runtimes()
            .map(|runtimes| runtimes.iter().any(|runtime| runtime.is_available))
            .unwrap_or(false)
    }
}

#[cfg(not(target_os = "macos"))]
mod tcc {
    pub fn accessibility_granted() -> bool {
        false
    }
    pub fn request_accessibility() -> bool {
        false
    }
    pub fn screen_recording_granted() -> bool {
        false
    }
    pub fn request_screen_recording() -> bool {
        false
    }
    pub fn xcode_available() -> bool {
        false
    }
    pub fn ios_runtime_available() -> bool {
        false
    }
}

pub fn screen_recording_granted() -> bool {
    tcc::screen_recording_granted()
}

pub fn accessibility_granted() -> bool {
    tcc::accessibility_granted()
}

pub fn snapshot() -> PermissionStatus {
    PermissionStatus {
        screen_recording: tcc::screen_recording_granted(),
        accessibility: tcc::accessibility_granted(),
        xcode: tcc::xcode_available(),
        ios_runtime: tcc::ios_runtime_available(),
        macos: cfg!(target_os = "macos"),
    }
}

pub fn request() -> PermissionStatus {
    let _ = tcc::request_screen_recording();
    let _ = tcc::request_accessibility();
    snapshot()
}

pub fn open_settings(kind: &str) -> Result<(), String> {
    let url = match kind {
        "screenRecording" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        }
        "accessibility" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        }
        _ => return Err("Unknown privacy pane.".into()),
    };
    std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .map_err(|error| format!("Could not open System Settings: {error}"))?;
    Ok(())
}
