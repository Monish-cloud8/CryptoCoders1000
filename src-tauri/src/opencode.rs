//! OpenCode model discovery. Native turns are provider-neutral and live in
//! `agent_chat.rs`; this module only asks OpenCode for its configured models.

use serde::Serialize;
use std::path::PathBuf;
use std::process::Stdio;

const MAX_MODELS: usize = 500;

pub(crate) fn is_model_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value.contains('/')
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '/' | '@'))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpencodeModel {
    pub id: String,
    pub provider: String,
    pub name: String,
}

fn resolve_executable() -> Result<PathBuf, String> {
    let detection = crate::runtime::detect_one(crate::agents::AGENT_OPENCODE)
        .ok_or_else(|| "OpenCode is not a supported runtime.".to_string())?;
    let executable = detection
        .executable_path
        .as_deref()
        .map(PathBuf::from)
        .ok_or_else(|| "OpenCode has no detected executable. Check it in Settings.".to_string())?;
    if !crate::runtime::verify_executable(&executable) {
        return Err(
            "OpenCode is no longer an executable file at its detected location.".to_string(),
        );
    }
    Ok(executable)
}

/// Lists the models OpenCode itself reports — the user's configured providers,
/// never a catalog FlagForge AI maintains.
#[tauri::command]
pub async fn list_opencode_models() -> Result<Vec<OpencodeModel>, String> {
    tauri::async_runtime::spawn_blocking(list_opencode_models_blocking)
        .await
        .map_err(|_| "The model list could not be read.".to_string())?
}

pub(crate) fn list_opencode_models_blocking() -> Result<Vec<OpencodeModel>, String> {
    // OpenCode can be upgraded while FlagForge AI remains open. Refresh the
    // runtime path before reading the model list so a cached Homebrew Cellar
    // path cannot keep pointing at an older OpenCode process.
    crate::runtime::invalidate_cache();
    let executable = resolve_executable()?;
    let invocation = crate::process::invocation(&executable, &["models".to_string()]);
    let output = crate::process::command(&invocation.program)
        .args(&invocation.args)
        .env_clear()
        .envs(crate::session::sanitized_environment())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "OpenCode could not be started to list its models.".to_string())?;
    if !output.status.success() {
        return Err("OpenCode did not return its model list.".to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut models = Vec::new();
    for line in stdout.lines() {
        let id = line.trim();
        if id.is_empty() || id.contains(' ') || !is_model_id(id) {
            continue;
        }
        let (provider, name) = id.split_once('/').unwrap_or(("", id));
        models.push(OpencodeModel {
            id: id.to_string(),
            provider: provider.to_string(),
            name: name.to_string(),
        });
        if models.len() >= MAX_MODELS {
            break;
        }
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_ids_keep_the_shape_opencode_documents() {
        assert!(is_model_id("opencode/big-pickle"));
        assert!(is_model_id("google-vertex/claude-opus-4-8@default"));
        assert!(is_model_id("anthropic/claude-sonnet-4-5@20250929"));
    }

    #[test]
    fn a_model_id_is_never_an_injection() {
        let oversized = format!("a/{}", "b".repeat(300));
        for candidate in [
            "",
            "no-provider",
            "provider/model; rm -rf /",
            "provider/$(reboot)",
            "provider/model`id`",
            "provider/model\n--evil",
            oversized.as_str(),
        ] {
            assert!(!is_model_id(candidate), "`{candidate}` slipped through");
        }
    }
}
