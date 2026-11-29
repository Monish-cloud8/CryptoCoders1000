//! Native iOS Simulator manager. macOS-only; uses Apple CoreSimulator via
//! allowlisted `xcrun simctl`. The renderer never runs shell commands.

pub mod allowlist;
mod config;
mod display;
mod input;
mod mcp;
mod measure;
mod permissions;
mod pool;
mod simctl;
mod slim;

use allowlist::{Category, Feature, SlimProfileKind, SlimSelection};
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Runtime};

pub use mcp::{apply_to_plan, execute_tool, host_tools, run_stdio, SERVER_ID};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulatorWorkspace {
    pub available: bool,
    pub reason: Option<String>,
    pub permissions: permissions::PermissionStatus,
    pub devices: Vec<simctl::SimulatorDevice>,
    pub runtimes: Vec<simctl::SimulatorRuntime>,
    pub device_types: Vec<simctl::SimulatorDeviceType>,
    pub categories: &'static [Category],
    pub features: &'static [Feature],
    pub pool: Vec<pool::PoolSlot>,
    pub display: display::DisplayStatus,
}

fn unavailable() -> String {
    "iOS Simulator management is only available on macOS with Xcode and an iOS runtime.".into()
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;

    pub fn list() -> Result<Vec<simctl::SimulatorDevice>, String> {
        simctl::list_devices()
    }
    pub fn runtimes() -> Result<Vec<simctl::SimulatorRuntime>, String> {
        simctl::list_runtimes()
    }
    pub fn boot(udid: String) -> Result<simctl::SimulatorDevice, String> {
        measure::mark_boot(&udid);
        let device = simctl::boot(&udid)?;
        display::open_simulator_app(&device.udid);
        Ok(device)
    }
    pub fn shutdown(udid: String) -> Result<simctl::SimulatorDevice, String> {
        display::stop();
        simctl::shutdown(&udid)
    }
    pub fn create(
        name: String,
        device_type: String,
        runtime: String,
    ) -> Result<simctl::SimulatorDevice, String> {
        let udid = simctl::create(&name, &device_type, &runtime)?;
        simctl::find_device(&udid)
    }
    pub fn clone_device(udid: String, name: String) -> Result<simctl::SimulatorDevice, String> {
        let cloned = simctl::clone(&udid, &name)?;
        simctl::find_device(&cloned)
    }
    pub fn delete(udid: String, confirm: bool) -> Result<(), String> {
        simctl::delete(&udid, confirm)
    }
    pub fn install_app(udid: String, app_path: String) -> Result<(), String> {
        simctl::install_app(&udid, &app_path)
    }
    pub fn launch_app(udid: String, bundle_id: String) -> Result<String, String> {
        simctl::launch_app(&udid, &bundle_id)
    }
    pub fn terminate_app(udid: String, bundle_id: String) -> Result<(), String> {
        simctl::terminate_app(&udid, &bundle_id)
    }
    pub fn take_screenshot(udid: String) -> Result<PathBuf, String> {
        let dir = mcp::screenshot_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|error| format!("Could not write a screenshot: {error}"))?;
        let dest = dir.join(format!("{udid}.png"));
        simctl::screenshot(&udid, &dest)
    }
    pub fn logs(udid: String) -> Result<String, String> {
        simctl::log_show(&udid)
    }
    pub fn resources(udid: String) -> Result<measure::ResourcesView, String> {
        measure::resources(&udid)
    }
    pub fn record_baseline(udid: String) -> Result<measure::Measurement, String> {
        let measurement = measure::measure(&udid)?;
        measure::record_baseline(&udid, measurement.clone());
        Ok(measurement)
    }
}

#[cfg(target_os = "macos")]
use native::*;

#[cfg(not(target_os = "macos"))]
fn macos_only<T>() -> Result<T, String> {
    Err(unavailable())
}

#[cfg(not(target_os = "macos"))]
pub fn list() -> Result<Vec<simctl::SimulatorDevice>, String> {
    macos_only()
}
#[cfg(not(target_os = "macos"))]
pub fn runtimes() -> Result<Vec<simctl::SimulatorRuntime>, String> {
    macos_only()
}
#[cfg(not(target_os = "macos"))]
pub fn boot(_: String) -> Result<simctl::SimulatorDevice, String> {
    macos_only()
}
#[cfg(not(target_os = "macos"))]
pub fn shutdown(_: String) -> Result<simctl::SimulatorDevice, String> {
    macos_only()
}
#[cfg(not(target_os = "macos"))]
pub fn install_app(_: String, _: String) -> Result<(), String> {
    macos_only()
}
#[cfg(not(target_os = "macos"))]
pub fn launch_app(_: String, _: String) -> Result<String, String> {
    macos_only()
}
#[cfg(not(target_os = "macos"))]
pub fn take_screenshot(_: String) -> Result<PathBuf, String> {
    macos_only()
}
#[cfg(not(target_os = "macos"))]
pub fn logs(_: String) -> Result<String, String> {
    macos_only()
}
#[cfg(not(target_os = "macos"))]
pub fn resources(_: String) -> Result<measure::ResourcesView, String> {
    macos_only()
}

#[tauri::command]
pub fn simulator_workspace() -> SimulatorWorkspace {
    let permissions = permissions::snapshot();
    let mut reason = None;
    let (devices, runtimes, device_types) = if cfg!(target_os = "macos") {
        let devices = match simctl::list_devices() {
            Ok(devices) => devices,
            Err(error) => {
                reason = Some(error);
                Vec::new()
            }
        };
        let runtimes = simctl::list_runtimes().unwrap_or_default();
        let device_types = simctl::list_device_types().unwrap_or_default();
        (devices, runtimes, device_types)
    } else {
        reason = Some(unavailable());
        (Vec::new(), Vec::new(), Vec::new())
    };
    let available = cfg!(target_os = "macos")
        && permissions.xcode
        && (permissions.ios_runtime || !runtimes.is_empty() || !devices.is_empty());
    if reason.is_none() && devices.is_empty() {
        reason = Some(if !permissions.xcode {
            "Xcode is not selected. Install Xcode from the App Store, then open it once.".into()
        } else if runtimes.is_empty() {
            "No iOS Simulator runtime is installed. In Xcode: Settings → Components → iOS.".into()
        } else {
            "No iOS simulator devices were found. FlagForge AI can create one from a runtime.".into()
        });
    }
    SimulatorWorkspace {
        available,
        reason,
        permissions,
        devices,
        runtimes,
        device_types,
        categories: allowlist::CATEGORIES,
        features: allowlist::FEATURES,
        pool: pool::list(),
        display: display::status(),
    }
}

#[tauri::command]
pub fn simulator_list() -> Result<Vec<simctl::SimulatorDevice>, String> {
    list()
}

#[tauri::command]
pub fn simulator_ensure_device() -> Result<simctl::SimulatorDevice, String> {
    #[cfg(target_os = "macos")]
    {
        simctl::ensure_iphone()
    }
    #[cfg(not(target_os = "macos"))]
    {
        macos_only()
    }
}

#[tauri::command]
pub fn simulator_runtimes() -> Result<Vec<simctl::SimulatorRuntime>, String> {
    runtimes()
}

#[tauri::command]
pub async fn simulator_boot(udid: String) -> Result<simctl::SimulatorDevice, String> {
    tauri::async_runtime::spawn_blocking(move || boot(udid))
        .await
        .map_err(|error| format!("Could not boot the simulator: {error}"))?
}

#[tauri::command]
pub fn simulator_shutdown(udid: String) -> Result<simctl::SimulatorDevice, String> {
    shutdown(udid)
}

#[tauri::command]
pub fn simulator_create(
    name: String,
    device_type: String,
    runtime: String,
) -> Result<simctl::SimulatorDevice, String> {
    #[cfg(target_os = "macos")]
    {
        native::create(name, device_type, runtime)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (name, device_type, runtime);
        macos_only()
    }
}

#[tauri::command]
pub fn simulator_clone(udid: String, name: String) -> Result<simctl::SimulatorDevice, String> {
    #[cfg(target_os = "macos")]
    {
        native::clone_device(udid, name)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (udid, name);
        macos_only()
    }
}

#[tauri::command]
pub fn simulator_delete(udid: String, confirm: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::delete(udid, confirm)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (udid, confirm);
        macos_only()
    }
}

#[tauri::command]
pub fn simulator_install_app(udid: String, app_path: String) -> Result<(), String> {
    install_app(udid, app_path)
}

#[tauri::command]
pub fn simulator_launch_app(udid: String, bundle_id: String) -> Result<String, String> {
    launch_app(udid, bundle_id)
}

#[tauri::command]
pub fn simulator_terminate_app(udid: String, bundle_id: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::terminate_app(udid, bundle_id)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (udid, bundle_id);
        macos_only()
    }
}

#[tauri::command]
pub fn simulator_slim_status(
    udid: String,
    profile: Option<String>,
) -> Result<slim::SlimStatus, String> {
    #[cfg(target_os = "macos")]
    {
        let profile = profile.unwrap_or_else(|| SlimProfileKind::Balanced.as_str().to_string());
        let kind = SlimProfileKind::parse(&profile)?;
        let selection = SlimSelection::from_kind(kind, &[], &[], &[])?;
        slim::status(&udid, kind.as_str(), &selection)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (udid, profile);
        macos_only()
    }
}

#[tauri::command]
pub async fn simulator_slim_enable(request: slim::SlimRequest) -> Result<slim::SlimStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "macos")]
        {
            slim::enable(request)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = request;
            macos_only()
        }
    })
    .await
    .map_err(|error| format!("Could not slim the simulator: {error}"))?
}

#[tauri::command]
pub fn simulator_slim_disable(udid: String) -> Result<slim::SlimStatus, String> {
    #[cfg(target_os = "macos")]
    {
        slim::disable(&udid)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = udid;
        macos_only()
    }
}

#[tauri::command]
pub fn simulator_slim_verify(request: slim::SlimRequest) -> Result<slim::SlimVerify, String> {
    #[cfg(target_os = "macos")]
    {
        slim::verify(request)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = request;
        macos_only()
    }
}

#[tauri::command]
pub fn simulator_slim_doctor(
    udid: String,
    requires: Vec<String>,
    profile: Option<String>,
) -> Result<slim::DoctorReport, String> {
    #[cfg(target_os = "macos")]
    {
        slim::doctor(&udid, &requires, profile.as_deref().unwrap_or("balanced"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (udid, requires, profile);
        macos_only()
    }
}

#[tauri::command]
pub fn simulator_resources(udid: String) -> Result<measure::ResourcesView, String> {
    resources(udid)
}

#[tauri::command]
pub fn simulator_record_baseline(udid: String) -> Result<measure::Measurement, String> {
    #[cfg(target_os = "macos")]
    {
        native::record_baseline(udid)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = udid;
        macos_only()
    }
}

#[tauri::command]
pub fn simulator_logs(udid: String) -> Result<String, String> {
    logs(udid)
}

#[tauri::command]
pub fn simulator_take_screenshot(udid: String) -> Result<String, String> {
    take_screenshot(udid).map(|path| path.display().to_string())
}

#[tauri::command]
pub fn simulator_snapshot(
    udid: String,
    max_edge: Option<u32>,
) -> Result<display::DisplayFrame, String> {
    display::snapshot(&udid, max_edge.unwrap_or(720))
}

#[tauri::command]
pub async fn simulator_display_start<R: Runtime>(
    app: AppHandle<R>,
    udid: String,
    max_edge: Option<u32>,
) -> Result<display::DisplayStatus, String> {
    tauri::async_runtime::spawn_blocking(move || display::start(app, udid, max_edge))
        .await
        .map_err(|error| format!("Could not start simulator display: {error}"))?
}

#[tauri::command]
pub fn simulator_display_stop() -> display::DisplayStatus {
    display::stop()
}

#[tauri::command]
pub fn simulator_display_set_policy(policy: String) -> Result<display::DisplayStatus, String> {
    display::set_policy(display::CapturePolicy::parse(&policy)?);
    Ok(display::status())
}

#[tauri::command]
pub fn simulator_input(request: input::InputRequest) -> Result<input::InputResult, String> {
    input::send(request)
}

#[tauri::command]
pub fn simulator_permissions() -> permissions::PermissionStatus {
    permissions::snapshot()
}

#[tauri::command]
pub fn simulator_request_permissions() -> permissions::PermissionStatus {
    permissions::request()
}

#[tauri::command]
pub fn simulator_open_privacy_settings(kind: String) -> Result<(), String> {
    permissions::open_settings(&kind)
}

#[tauri::command]
pub fn simulator_pool_acquire(
    agent_id: String,
    device: Option<String>,
    runtime: Option<String>,
    profile: Option<String>,
) -> Result<simctl::SimulatorDevice, String> {
    pool::acquire(
        &agent_id,
        device.as_deref(),
        runtime.as_deref(),
        profile.as_deref().unwrap_or("balanced"),
    )
}

#[tauri::command]
pub fn simulator_pool_release(agent_id: String) -> Result<(), String> {
    pool::release(&agent_id)
}

#[tauri::command]
pub fn simulator_load_config(
    project_path: String,
) -> Result<config::ProjectSimulatorConfig, String> {
    config::load(std::path::Path::new(&project_path))
}

#[tauri::command]
pub fn simulator_save_config(
    project_path: String,
    config: config::ProjectSimulatorConfig,
) -> Result<(), String> {
    config::save(std::path::Path::new(&project_path), &config)
}

#[tauri::command]
pub fn simulator_clipboard(udid: String, text: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        simctl::pbcopy(&udid, &text)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (udid, text);
        macos_only()
    }
}

pub fn injected_provider_ids(runtime_id: &str) -> Vec<String> {
    let mut ids = crate::plugins::launch_injection(runtime_id).provider_ids;
    if cfg!(target_os = "macos") && !ids.iter().any(|id| id == SERVER_ID) {
        ids.push(SERVER_ID.to_string());
    }
    ids
}
