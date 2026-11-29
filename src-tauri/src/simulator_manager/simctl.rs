//! Allowlisted `xcrun simctl` runner.
//!
//! The frontend never builds a shell string. Every invocation is a typed
//! subcommand plus validated arguments. Host `launchctl` is unreachable:
//! launchd verbs only run as `simctl spawn <UDID> launchctl …`.

use super::allowlist::{self, is_managed_label};
use serde::Serialize;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::thread;
use std::time::Duration;

const XCRUN: &str = "/usr/bin/xcrun";
const SIMCTL: &str = "simctl";
const BOOT_TIMEOUT: Duration = Duration::from_secs(180);
const SPAWN_TIMEOUT: Duration = Duration::from_secs(120);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(30);

const FORBIDDEN_UDID_ALIASES: &[&str] = &[
    "all",
    "booted",
    "shutdown",
    "available",
    "unavailable",
    "any",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimctlOp {
    ListDevices,
    ListRuntimes,
    ListDevicetypes,
    Boot,
    Shutdown,
    Create,
    Clone,
    Delete,
    Install,
    Launch,
    Terminate,
    IoScreenshot,
    SpawnLaunchctl,
    SpawnLogShow,
    Pbcopy,
    Pbpaste,
    Openurl,
    GetAppContainer,
    Diagnose,
}

impl SimctlOp {
    fn subcommand(self) -> &'static str {
        match self {
            Self::ListDevices | Self::ListRuntimes | Self::ListDevicetypes => "list",
            Self::Boot => "boot",
            Self::Shutdown => "shutdown",
            Self::Create => "create",
            Self::Clone => "clone",
            Self::Delete => "delete",
            Self::Install => "install",
            Self::Launch => "launch",
            Self::Terminate => "terminate",
            Self::IoScreenshot => "io",
            Self::SpawnLaunchctl | Self::SpawnLogShow => "spawn",
            Self::Pbcopy => "pbcopy",
            Self::Pbpaste => "pbpaste",
            Self::Openurl => "openurl",
            Self::GetAppContainer => "get_app_container",
            Self::Diagnose => "diagnose",
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SimulatorDevice {
    pub udid: String,
    pub name: String,
    pub state: String,
    pub is_available: bool,
    pub runtime_id: String,
    pub os_version: String,
    pub data_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SimulatorRuntime {
    pub identifier: String,
    pub name: String,
    pub version: String,
    pub is_available: bool,
    pub persistent_overrides: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SimulatorDeviceType {
    pub identifier: String,
    pub name: String,
}

pub fn validate_udid(udid: &str) -> Result<(), String> {
    let trimmed = udid.trim();
    if trimmed.is_empty() {
        return Err("A simulator UDID is required.".into());
    }
    if FORBIDDEN_UDID_ALIASES
        .iter()
        .any(|alias| trimmed.eq_ignore_ascii_case(alias))
    {
        return Err(format!(
            "`{trimmed}` is not a simulator UDID. FlagForge AI only accepts an exact device identifier."
        ));
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err("The simulator UDID is not valid.".into());
    }
    let ok = is_uuid(trimmed) || is_hex40(trimmed);
    if !ok {
        return Err(format!("`{trimmed}` is not a simulator UDID."));
    }
    Ok(())
}

fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    let positions = [8, 13, 18, 23];
    for (index, ch) in value.chars().enumerate() {
        if positions.contains(&index) {
            if ch != '-' {
                return false;
            }
        } else if !ch.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn is_hex40(value: &str) -> bool {
    value.len() == 40 && value.chars().all(|ch| ch.is_ascii_hexdigit())
}

pub fn validate_bundle_id(bundle_id: &str) -> Result<(), String> {
    if bundle_id.is_empty()
        || bundle_id.len() > 256
        || !bundle_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-')
        || bundle_id.starts_with('.')
        || bundle_id.ends_with('.')
        || bundle_id.contains("..")
    {
        return Err("That bundle identifier is not valid.".into());
    }
    Ok(())
}

pub fn validate_device_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 80 {
        return Err("Give the simulator a short name.".into());
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || "/\\:\0".contains(ch))
    {
        return Err("That simulator name is not valid.".into());
    }
    Ok(())
}

pub fn validate_identifier(kind: &str, value: &str, prefix: &str) -> Result<(), String> {
    if !value.starts_with(prefix)
        || value.len() > 200
        || !value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-')
    {
        return Err(format!("That {kind} identifier is not valid."));
    }
    Ok(())
}

pub fn validate_app_path(path: &str) -> Result<PathBuf, String> {
    let candidate = PathBuf::from(path);
    if !candidate.is_absolute() {
        return Err("The app path must be absolute.".into());
    }
    if candidate
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("The app path must not contain `..`.".into());
    }
    if candidate.extension().and_then(|ext| ext.to_str()) != Some("app") {
        return Err("Install a `.app` bundle.".into());
    }
    if !candidate.is_dir() {
        return Err("That `.app` bundle was not found.".into());
    }
    Ok(candidate)
}

pub fn validate_launchctl_label(label: &str) -> Result<(), String> {
    if !is_managed_label(label) {
        return Err(format!(
            "`{label}` is not on the simulator slim allowlist. Host launchd jobs are never modified."
        ));
    }
    if !label.starts_with("com.apple.") {
        return Err("Only Apple simulator daemons may be slimmed.".into());
    }
    Ok(())
}

fn developer_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("DEVELOPER_DIR") {
        let path = PathBuf::from(dir);
        if path.is_dir() {
            return Some(path);
        }
    }
    let output = Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .output()
        .ok()?;
    if output.status.success() {
        let path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        if path.is_dir() {
            return Some(path);
        }
    }
    let fallback = PathBuf::from("/Applications/Xcode.app/Contents/Developer");
    fallback.is_dir().then_some(fallback)
}

fn run(op: SimctlOp, args: &[&str], timeout: Duration) -> Result<Output, String> {
    if args.is_empty() || args[0] != op.subcommand() {
        return Err("Internal simulator command mismatch.".into());
    }
    let mut command = Command::new(XCRUN);
    command.arg(SIMCTL).args(args).stdin(Stdio::null());
    if let Some(dir) = developer_dir() {
        command.env("DEVELOPER_DIR", dir);
    }
    command_output(command, timeout)
}

/// Read stdout/stderr on helper threads so a large `simctl list -j` cannot
/// fill the pipe and deadlock until the timeout (which looked like "no simulators").
fn command_output(mut command: Command, timeout: Duration) -> Result<Output, String> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not run xcrun simctl: {error}"))?;
    let mut stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| "Could not capture simctl output.".to_string())?;
    let mut stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| "Could not capture simctl diagnostics.".to_string())?;
    let stdout_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf);
        buf
    });
    let stderr_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf);
        buf
    });
    let started = std::time::Instant::now();
    let status: ExitStatus = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < timeout => {
                thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The simulator command timed out.".into());
            }
            Err(error) => return Err(format!("Could not wait for simctl: {error}")),
        }
    };
    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn require_success(op: SimctlOp, output: Output) -> Result<String, String> {
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        return Ok(stdout);
    }
    if op == SimctlOp::ListDevices && stderr.contains("unable to find utility \"simctl\"") {
        return Err(
            "simctl is part of full Xcode, not the Command Line Tools. Select Xcode with xcode-select."
                .into(),
        );
    }
    if stderr.is_empty() {
        Err(format!("simctl {} failed.", op.subcommand()))
    } else {
        Err(stderr)
    }
}

pub fn list_devices() -> Result<Vec<SimulatorDevice>, String> {
    let output = run(
        SimctlOp::ListDevices,
        &["list", "devices", "-j"],
        Duration::from_secs(30),
    )?;
    let text = require_success(SimctlOp::ListDevices, output)?;
    parse_device_list(&text)
}

fn json_payload(text: &str) -> &str {
    text.find('{').map(|index| &text[index..]).unwrap_or(text)
}

pub fn parse_device_list(json: &str) -> Result<Vec<SimulatorDevice>, String> {
    let parsed: serde_json::Value = serde_json::from_str(json_payload(json))
        .map_err(|_| "Simulator listing was not valid JSON.".to_string())?;
    let devices = parsed
        .get("devices")
        .and_then(|value| value.as_object())
        .ok_or_else(|| "Simulator listing did not include devices.".to_string())?;
    let mut out = Vec::new();
    for (runtime_id, entries) in devices {
        let Some(array) = entries.as_array() else {
            continue;
        };
        if !runtime_id.contains("iOS") && !runtime_id.contains("ios") {
            continue;
        }
        for entry in array {
            let udid = entry
                .get("udid")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string();
            if validate_udid(&udid).is_err() {
                continue;
            }
            out.push(SimulatorDevice {
                name: entry
                    .get("name")
                    .and_then(|value| value.as_str())
                    .unwrap_or("Simulator")
                    .to_string(),
                state: entry
                    .get("state")
                    .and_then(|value| value.as_str())
                    .unwrap_or("Unknown")
                    .to_string(),
                is_available: entry
                    .get("isAvailable")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false),
                os_version: os_version_from_runtime(runtime_id),
                runtime_id: runtime_id.clone(),
                data_path: entry
                    .get("dataPath")
                    .and_then(|value| value.as_str())
                    .map(str::to_string),
                udid,
            });
        }
    }
    out.sort_by(|left, right| left.name.cmp(&right.name).then(left.udid.cmp(&right.udid)));
    Ok(out)
}

pub fn os_version_from_runtime(runtime: &str) -> String {
    if let Some(index) = runtime.rfind("iOS-") {
        runtime[index + 4..].replace('-', ".")
    } else if let Some((_, rest)) = runtime.split_once("iOS ") {
        rest.to_string()
    } else {
        runtime.to_string()
    }
}

pub fn list_runtimes() -> Result<Vec<SimulatorRuntime>, String> {
    let output = run(
        SimctlOp::ListRuntimes,
        &["list", "runtimes", "-j"],
        Duration::from_secs(30),
    )?;
    let text = require_success(SimctlOp::ListRuntimes, output)?;
    parse_runtime_list(&text)
}

pub fn parse_runtime_list(json: &str) -> Result<Vec<SimulatorRuntime>, String> {
    let parsed: serde_json::Value = serde_json::from_str(json_payload(json))
        .map_err(|_| "Runtime listing was not valid JSON.".to_string())?;
    let runtimes = parsed
        .get("runtimes")
        .and_then(|value| value.as_array())
        .ok_or_else(|| "Runtime listing did not include runtimes.".to_string())?;
    let mut out = Vec::new();
    for entry in runtimes {
        let identifier = entry
            .get("identifier")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        if !identifier.contains("iOS") {
            continue;
        }
        let version = entry
            .get("version")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        out.push(SimulatorRuntime {
            name: entry
                .get("name")
                .and_then(|value| value.as_str())
                .unwrap_or("iOS")
                .to_string(),
            is_available: entry
                .get("isAvailable")
                .and_then(|value| value.as_bool())
                .unwrap_or(false),
            persistent_overrides: allowlist::persistent_overrides_supported(&version),
            identifier,
            version,
        });
    }
    Ok(out)
}

pub fn list_device_types() -> Result<Vec<SimulatorDeviceType>, String> {
    let output = run(
        SimctlOp::ListDevicetypes,
        &["list", "devicetypes", "-j"],
        Duration::from_secs(30),
    )?;
    let text = require_success(SimctlOp::ListDevicetypes, output)?;
    parse_device_types(&text)
}

pub fn parse_device_types(json: &str) -> Result<Vec<SimulatorDeviceType>, String> {
    let parsed: serde_json::Value = serde_json::from_str(json)
        .map_err(|_| "Device type listing was not valid JSON.".to_string())?;
    let types = parsed
        .get("devicetypes")
        .and_then(|value| value.as_array())
        .ok_or_else(|| "Device type listing did not include devices.".to_string())?;
    Ok(types
        .iter()
        .filter_map(|entry| {
            let identifier = entry.get("identifier")?.as_str()?;
            let name = entry.get("name")?.as_str()?;
            if !identifier.contains("iPhone") && !identifier.contains("iPad") {
                return None;
            }
            Some(SimulatorDeviceType {
                identifier: identifier.to_string(),
                name: name.to_string(),
            })
        })
        .collect())
}

pub fn ensure_iphone() -> Result<SimulatorDevice, String> {
    let existing = list_devices()?;
    if let Some(device) = existing
        .into_iter()
        .find(|device| device.is_available && device.name.to_ascii_lowercase().contains("iphone"))
    {
        return Ok(device);
    }
    let runtimes = list_runtimes()?;
    let runtime = runtimes
        .iter()
        .filter(|runtime| runtime.is_available)
        .max_by(|left, right| left.version.cmp(&right.version))
        .ok_or_else(|| {
            "No iOS Simulator runtime is installed. In Xcode: Settings → Components → iOS."
                .to_string()
        })?;
    let types = list_device_types()?;
    let device_type = types
        .iter()
        .find(|entry| entry.name.contains("iPhone 17 Pro"))
        .or_else(|| types.iter().find(|entry| entry.name.contains("iPhone")))
        .ok_or_else(|| "Xcode did not list an iPhone simulator type.".to_string())?;
    let udid = create(
        "FlagForge AI iPhone 17 Pro",
        &device_type.identifier,
        &runtime.identifier,
    )?;
    find_device(&udid)
}

pub fn find_device(udid: &str) -> Result<SimulatorDevice, String> {
    validate_udid(udid)?;
    list_devices()?
        .into_iter()
        .find(|device| device.udid == udid)
        .ok_or_else(|| format!("No simulator with UDID {udid} is installed."))
}

pub fn boot(udid: &str) -> Result<SimulatorDevice, String> {
    let device = find_device(udid)?;
    if device.state == "Booted" {
        return Ok(device);
    }
    let output = run(SimctlOp::Boot, &["boot", udid], BOOT_TIMEOUT)?;
    // Already booted is success.
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.contains("current state: Booted")
            && !stderr.contains("Unable to boot device in current state: Booted")
        {
            require_success(SimctlOp::Boot, output)?;
        }
    }
    wait_until(udid, "Booted", BOOT_TIMEOUT)
}

pub fn shutdown(udid: &str) -> Result<SimulatorDevice, String> {
    let device = find_device(udid)?;
    if device.state != "Booted" {
        return Ok(device);
    }
    let output = run(SimctlOp::Shutdown, &["shutdown", udid], SHUTDOWN_TIMEOUT)?;
    let _ = require_success(SimctlOp::Shutdown, output);
    wait_until(udid, "Shutdown", SHUTDOWN_TIMEOUT)
}

fn wait_until(udid: &str, state: &str, timeout: Duration) -> Result<SimulatorDevice, String> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let device = find_device(udid)?;
        if device.state == state {
            return Ok(device);
        }
        if std::time::Instant::now() >= deadline {
            return Err(format!(
                "Timed out waiting for simulator {udid} to become {state}."
            ));
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

pub fn create(name: &str, device_type: &str, runtime: &str) -> Result<String, String> {
    validate_device_name(name)?;
    validate_identifier(
        "device type",
        device_type,
        "com.apple.CoreSimulator.SimDeviceType.",
    )?;
    validate_identifier("runtime", runtime, "com.apple.CoreSimulator.SimRuntime.")?;
    let output = run(
        SimctlOp::Create,
        &["create", name, device_type, runtime],
        Duration::from_secs(60),
    )?;
    let text = require_success(SimctlOp::Create, output)?;
    let udid = text.trim();
    validate_udid(udid)?;
    Ok(udid.to_string())
}

pub fn clone(udid: &str, name: &str) -> Result<String, String> {
    validate_udid(udid)?;
    validate_device_name(name)?;
    let output = run(
        SimctlOp::Clone,
        &["clone", udid, name],
        Duration::from_secs(180),
    )?;
    let text = require_success(SimctlOp::Clone, output)?;
    let cloned = text.trim();
    validate_udid(cloned)?;
    Ok(cloned.to_string())
}

pub fn delete(udid: &str, confirm: bool) -> Result<(), String> {
    validate_udid(udid)?;
    if !confirm {
        return Err("Deleting a simulator requires an explicit confirmation.".into());
    }
    let device = find_device(udid)?;
    if device.state == "Booted" {
        shutdown(udid)?;
    }
    let output = run(SimctlOp::Delete, &["delete", udid], Duration::from_secs(60))?;
    require_success(SimctlOp::Delete, output)?;
    Ok(())
}

pub fn install_app(udid: &str, app_path: &str) -> Result<(), String> {
    validate_udid(udid)?;
    let path = validate_app_path(app_path)?;
    let path_str = path.to_string_lossy();
    let output = run(
        SimctlOp::Install,
        &["install", udid, path_str.as_ref()],
        Duration::from_secs(120),
    )?;
    require_success(SimctlOp::Install, output)?;
    Ok(())
}

pub fn launch_app(udid: &str, bundle_id: &str) -> Result<String, String> {
    validate_udid(udid)?;
    validate_bundle_id(bundle_id)?;
    let output = run(
        SimctlOp::Launch,
        &["launch", udid, bundle_id],
        Duration::from_secs(60),
    )?;
    require_success(SimctlOp::Launch, output)
}

pub fn terminate_app(udid: &str, bundle_id: &str) -> Result<(), String> {
    validate_udid(udid)?;
    validate_bundle_id(bundle_id)?;
    let output = run(
        SimctlOp::Terminate,
        &["terminate", udid, bundle_id],
        Duration::from_secs(30),
    )?;
    require_success(SimctlOp::Terminate, output)?;
    Ok(())
}

pub fn screenshot(udid: &str, dest: &Path) -> Result<PathBuf, String> {
    validate_udid(udid)?;
    if dest.extension().and_then(|ext| ext.to_str()) != Some("png") {
        return Err("Screenshots are written as PNG files.".into());
    }
    let dest_str = dest.to_string_lossy();
    let output = run(
        SimctlOp::IoScreenshot,
        &["io", udid, "screenshot", dest_str.as_ref()],
        Duration::from_secs(30),
    )?;
    require_success(SimctlOp::IoScreenshot, output)?;
    Ok(dest.to_path_buf())
}

pub fn spawn_launchctl(udid: &str, verb: &str, label: &str) -> Result<Output, String> {
    validate_udid(udid)?;
    validate_launchctl_label(label)?;
    match verb {
        "disable" | "enable" | "bootout" | "print" => {}
        _ => return Err("That launchctl verb is not allowed.".into()),
    }
    let domain_target = format!("system/{label}");
    let output = run(
        SimctlOp::SpawnLaunchctl,
        &["spawn", udid, "launchctl", verb, &domain_target],
        SPAWN_TIMEOUT,
    )?;
    Ok(output)
}

pub fn print_disabled(udid: &str) -> Result<BTreeSet<String>, String> {
    validate_udid(udid)?;
    let output = run(
        SimctlOp::SpawnLaunchctl,
        &["spawn", udid, "launchctl", "print-disabled", "system"],
        SPAWN_TIMEOUT,
    )?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() && stdout.trim().is_empty() {
        return Err(if stderr.trim().is_empty() {
            "Could not read the simulator's disabled-state database.".into()
        } else {
            stderr.trim().to_string()
        });
    }
    Ok(parse_disabled(&stdout))
}

pub fn parse_disabled(output: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for line in output.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('"') else {
            continue;
        };
        let Some(close) = rest.find('"') else {
            continue;
        };
        let label = &rest[..close];
        let after = rest[close + 1..].trim_start();
        let Some(value) = after.strip_prefix("=>") else {
            continue;
        };
        let value = value.trim();
        if value.starts_with("disabled") || value.starts_with("true") {
            set.insert(label.to_string());
        }
    }
    set
}

pub fn log_show(udid: &str) -> Result<String, String> {
    validate_udid(udid)?;
    let output = run(
        SimctlOp::SpawnLogShow,
        &[
            "spawn", udid, "log", "show", "--last", "2m", "--style", "compact",
        ],
        Duration::from_secs(20),
    )?;
    let text = require_success(SimctlOp::SpawnLogShow, output)?;
    const MAX: usize = 80_000;
    if text.len() <= MAX {
        Ok(text)
    } else {
        Ok(text[text.len() - MAX..].to_string())
    }
}

pub fn open_url(udid: &str, url: &str) -> Result<(), String> {
    validate_udid(udid)?;
    if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("myapp://"))
        && !url.contains("://")
    {
        return Err("Open a URL with a scheme.".into());
    }
    if url.chars().any(|ch| ch.is_control() || ch == ' ') || url.len() > 2048 {
        return Err("That URL is not valid.".into());
    }
    let output = run(
        SimctlOp::Openurl,
        &["openurl", udid, url],
        Duration::from_secs(15),
    )?;
    require_success(SimctlOp::Openurl, output)?;
    Ok(())
}

pub fn pbcopy(udid: &str, text: &str) -> Result<(), String> {
    validate_udid(udid)?;
    if text.len() > 16_384 {
        return Err("Clipboard text is too large.".into());
    }
    let mut command = Command::new(XCRUN);
    command
        .arg(SIMCTL)
        .args(["pbcopy", udid])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not write the simulator clipboard: {error}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(text.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("Could not write the simulator clipboard: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err("Could not write the simulator clipboard.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn udid_rejects_aliases_and_paths() {
        assert!(validate_udid("all").is_err());
        assert!(validate_udid("booted").is_err());
        assert!(validate_udid("../../etc/passwd").is_err());
        assert!(validate_udid("not-a-udid").is_err());
        assert!(validate_udid("AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE").is_ok());
        assert!(validate_udid("0123456789abcdef0123456789abcdef01234567").is_ok());
    }

    #[test]
    fn launchctl_rejects_host_and_unknown_labels() {
        assert!(validate_launchctl_label("com.apple.WindowServer").is_err());
        assert!(validate_launchctl_label("com.apple.apsd").is_ok());
        assert!(validate_launchctl_label("system").is_err());
    }

    #[test]
    fn malformed_simctl_json_is_rejected() {
        assert!(parse_device_list("not json").is_err());
        assert!(parse_device_list("{}").is_err());
        let ok = parse_device_list(
            r#"{"devices":{"com.apple.CoreSimulator.SimRuntime.iOS-18-5":[{"udid":"AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE","name":"iPhone","state":"Shutdown","isAvailable":true}]}}"#,
        )
        .unwrap();
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].os_version, "18.5");
        let noisy = parse_device_list(
            "xcodebuild warning\n{\"devices\":{\"iOS 26.5\":[{\"udid\":\"AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE\",\"name\":\"FlagForge AI iPhone 17 Pro\",\"state\":\"Booted\",\"isAvailable\":true}]}}",
        )
        .unwrap();
        assert_eq!(noisy[0].name, "FlagForge AI iPhone 17 Pro");
        assert_eq!(noisy[0].os_version, "26.5");
    }

    #[test]
    fn parse_disabled_reads_both_formats() {
        let text = r#"
            "com.apple.apsd" => disabled
            "com.apple.assistantd" => true
            "com.apple.searchd" => enabled
            "com.apple.storekitd" => false
        "#;
        let set = parse_disabled(text);
        assert!(set.contains("com.apple.apsd"));
        assert!(set.contains("com.apple.assistantd"));
        assert!(!set.contains("com.apple.searchd"));
        assert!(!set.contains("com.apple.storekitd"));
    }

    #[test]
    fn bundle_id_and_app_path_are_strict() {
        assert!(validate_bundle_id("com.example.App-1").is_ok());
        assert!(validate_bundle_id("../evil").is_err());
        assert!(validate_bundle_id("com.example.App; rm -rf /").is_err());
        assert!(validate_app_path("relative.app").is_err());
    }
}
