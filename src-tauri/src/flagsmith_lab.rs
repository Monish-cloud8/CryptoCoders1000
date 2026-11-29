use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

const LAB_PORT: &str = "18764";
static ROOT: OnceLock<PathBuf> = OnceLock::new();
static OPERATION: Mutex<()> = Mutex::new(());

macro_rules! assets {
    ($($path:literal),+ $(,)?) => {
        &[$(($path, include_bytes!(concat!("../../", $path)))),+]
    };
}

const ASSETS: &[(&str, &[u8])] = assets!(
    "skills/flagsmith-experiment/SKILL.md",
    "skills/flagsmith-experiment/references/sdk.md",
    "skills/flagsmith-experiment/scripts/_lib.sh",
    "skills/flagsmith-experiment/scripts/archive.sh",
    "skills/flagsmith-experiment/scripts/context.sh",
    "skills/flagsmith-experiment/scripts/create-experiment.sh",
    "skills/flagsmith-experiment/scripts/create-flag.sh",
    "skills/flagsmith-experiment/scripts/kill.sh",
    "skills/flagsmith-experiment/scripts/results.sh",
    "skills/flagsmith-experiment/scripts/rollback.sh",
    "skills/flagsmith-experiment/scripts/ship.sh",
    "skills/flagsmith-experiment/scripts/start.sh",
    "skills/flagsmith-release-guard/SKILL.md",
    "skills/flagsmith-release-guard/scripts/guard.mjs",
    "lab/lab",
    "lab/docker-compose.yml",
    "lab/package.json",
    "lab/preflight.mjs",
    "lab/dash.mjs",
);

pub fn initialize(app: &AppHandle) {
    if let Ok(path) = app.path().app_data_dir() {
        if let Ok(root) = install_assets(&path.join("flagsmith")) {
            let _ = ROOT.set(root);
        }
    }
}

fn install_assets(root: &Path) -> io::Result<PathBuf> {
    for (relative, bytes) in ASSETS {
        let path = root.join(relative);
        if fs::read(&path).is_ok_and(|existing| existing == *bytes) {
            continue;
        }
        let parent = path.parent().expect("Bundled asset has a parent");
        fs::create_dir_all(parent)?;
        let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&temporary, bytes)?;
        if let Err(error) = fs::rename(&temporary, &path) {
            let _ = fs::remove_file(temporary);
            return Err(error);
        }
    }
    root.canonicalize()
}

pub fn bundled_skills() -> Option<PathBuf> {
    ROOT.get().map(|root| root.join("skills"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabStatus {
    running: bool,
    missing: Vec<&'static str>,
    url: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LabOperation {
    Start,
    Stop,
    Preflight,
}

#[derive(Serialize)]
pub struct LabResult {
    success: bool,
    report: String,
}

fn lab_root() -> Result<&'static Path, String> {
    ROOT.get()
        .map(PathBuf::as_path)
        .ok_or_else(|| "The bundled Flagsmith Lab files could not be installed.".to_string())
}

fn lab_command(root: &Path, action: &str) -> Result<Command, String> {
    let bash = crate::agents::find_on_path("bash")
        .ok_or_else(|| "Flagsmith Lab requires Bash.".to_string())?;
    let mut command = crate::process::command(bash);
    command
        .current_dir(root)
        .arg(root.join("lab/lab"))
        .arg(action)
        .stdin(Stdio::null())
        .env_remove("BASH_ENV")
        .env_remove("ENV")
        .env_remove("DOCKER_HOST")
        .env_remove("DOCKER_CONTEXT")
        .env_remove("NODE_OPTIONS")
        .env_remove("FS_APPROVE")
        .env("COMPOSE_PROJECT_NAME", "proofstack-flagsmith")
        .env("LAB_PORT", LAB_PORT)
        .env("PROOFSTACK_LAB", "1");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("FLAGSMITH_") {
            command.env_remove(key);
        }
    }
    if let Some(path) = crate::agents::runtime_path() {
        command.env("PATH", path);
    }
    Ok(command)
}

#[tauri::command]
pub async fn flagsmith_lab_status() -> Result<LabStatus, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let root = lab_root()?;
        let mut missing: Vec<_> = ["bash", "docker", "curl", "jq", "node", "npm", "flagsmith"]
            .into_iter()
            .filter(|name| crate::agents::find_on_path(name).is_none())
            .collect();
        let check = |action| {
            lab_command(root, action)
                .and_then(|mut command| command.output().map_err(|err| err.to_string()))
                .is_ok_and(|result| result.status.success())
        };
        if !missing.contains(&"bash") && !missing.contains(&"docker") && !check("compose-version") {
            missing.push("Docker Compose");
        }
        let running = check("health");
        Ok(LabStatus {
            running,
            missing,
            url: format!("http://localhost:{LAB_PORT}"),
        })
    })
    .await
    .map_err(|_| "Could not check Flagsmith Lab.".to_string())?
}

fn project_config(app: &AppHandle, project_id: Option<&str>) -> Result<(PathBuf, PathBuf), String> {
    let project = crate::load_workspace(app)?
        .projects
        .into_iter()
        .find(|project| Some(project.id.as_str()) == project_id && project.folder_accessible)
        .ok_or("Select an accessible registered project.")?;
    let directory = PathBuf::from(project.canonical_path)
        .canonicalize()
        .map_err(|_| "The selected project folder is unavailable.")?;
    let config = directory
        .join("preflight.config.mjs")
        .canonicalize()
        .map_err(|_| "Add preflight.config.mjs to the selected project root.")?;
    if !config.starts_with(&directory) || !config.is_file() {
        return Err("The preflight config must be a file inside the selected project.".into());
    }
    Ok((directory, config))
}

fn redact_lab_output(root: &Path, output: &[u8]) -> String {
    let mut message = String::from_utf8_lossy(output).into_owned();
    for file in [".env", ".state", "flagsmith.env", ".bootstrap-admin"] {
        let Ok(contents) = fs::read_to_string(root.join("lab").join(file)) else {
            continue;
        };
        for (key, value) in contents.lines().filter_map(|line| line.split_once('=')) {
            if ["KEY", "PASSWORD", "SECRET"]
                .iter()
                .any(|part| key.contains(part))
                && !value.is_empty()
            {
                message = message.replace(value, "[redacted]");
            }
        }
    }
    crate::credentials::redact(message.trim())
        .chars()
        .take(32_000)
        .collect()
}

#[tauri::command]
pub async fn flagsmith_lab_run(
    app: AppHandle,
    operation: LabOperation,
    project_id: Option<String>,
) -> Result<LabResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = OPERATION
            .try_lock()
            .map_err(|_| "A Flagsmith Lab operation is already running.")?;
        let root = lab_root()?;
        let action = match operation {
            LabOperation::Start => "up",
            LabOperation::Stop => "down",
            LabOperation::Preflight => "preflight",
        };
        let mut command = lab_command(root, action)?;
        if matches!(operation, LabOperation::Preflight) {
            let (directory, config) = project_config(&app, project_id.as_deref())?;
            command.current_dir(directory).arg(config);
        }
        let output = command
            .output()
            .map_err(|err| format!("Could not run Flagsmith Lab: {err}"))?;
        let mut report = output.stdout;
        if !output.status.success() || report.is_empty() {
            report.push(b'\n');
            report.extend(output.stderr);
        }
        Ok(LabResult {
            success: output.status.success(),
            report: redact_lab_output(root, &report),
        })
    })
    .await
    .map_err(|_| "Flagsmith Lab did not finish.".to_string())?
}
