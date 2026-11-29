//! Live model names for Agent Mode pickers.
//!
//! Agent Mode offers the models a coding CLI actually accepts — Codex CLI's
//! own `debug models` list, Grok Build's `grok models` list, and the current
//! coding-agent subset of the public models.dev directory as a fallback.
//! Image, embedding, realtime, and retired API ids stay out of the picker.
//! The public request contains no prompt, account data, or credential.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const CATALOG_URL: &str = "https://models.dev/api.json";
const CATALOG_TTL: Duration = Duration::from_secs(60 * 60);
const MAX_CATALOG_BYTES: usize = 8 * 1024 * 1024;
const MAX_MODELS_PER_PROVIDER: usize = 64;
const MAX_CLI_CATALOG_BYTES: usize = 1024 * 1024;
const CLI_CATALOG_TIMEOUT: Duration = Duration::from_secs(6);
const GROK_CATALOG_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub effort_levels: Vec<String>,
}

#[derive(Clone)]
struct CachedCatalog {
    fetched_at: Instant,
    providers: HashMap<String, Vec<AgentModelOption>>,
}

fn catalog_cache() -> &'static Mutex<Option<CachedCatalog>> {
    static CACHE: OnceLock<Mutex<Option<CachedCatalog>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Lists models from the provider catalog, refreshing it at most hourly.
/// Supported runtimes are allowlisted here; the renderer cannot choose a URL.
#[tauri::command]
pub async fn list_agent_models(provider_id: String) -> Result<Vec<AgentModelOption>, String> {
    tauri::async_runtime::spawn_blocking(move || list_agent_models_blocking(&provider_id))
        .await
        .map_err(|_| "The model list could not be read.".to_string())?
}

pub(crate) fn list_agent_models_blocking(
    provider_id: &str,
) -> Result<Vec<AgentModelOption>, String> {
    catalog_provider_ids(provider_id).ok_or_else(|| {
        "This provider does not have a live model catalog in Agent Mode.".to_string()
    })?;
    if let Some(models) = cli_catalog(provider_id) {
        if !models.is_empty() {
            return Ok(models);
        }
    }
    public_catalog_models(provider_id)
}

fn public_catalog_models(provider_id: &str) -> Result<Vec<AgentModelOption>, String> {
    let provider_ids = catalog_provider_ids(provider_id).ok_or_else(|| {
        "This provider does not have a live model catalog in Agent Mode.".to_string()
    })?;
    let catalog = public_catalog()?;
    let mut models = provider_ids
        .iter()
        .filter_map(|id| catalog.providers.get(*id))
        .flatten()
        .cloned()
        .collect::<Vec<_>>();
    models.sort_by(|left, right| {
        left.label
            .to_ascii_lowercase()
            .cmp(&right.label.to_ascii_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
    models.dedup_by(|left, right| left.id == right.id);
    models.truncate(MAX_MODELS_PER_PROVIDER);
    if models.is_empty() {
        return Err("The public model catalog has no models for this provider.".to_string());
    }
    Ok(models)
}

fn catalog_provider_ids(runtime_id: &str) -> Option<&'static [&'static str]> {
    match runtime_id {
        crate::agents::AGENT_CLAUDE_CODE => Some(&["anthropic"]),
        crate::agents::AGENT_CODEX_CLI => Some(&["openai"]),
        crate::agents::AGENT_GROK_BUILD => Some(&["xai"]),
        crate::agents::AGENT_KIMI_CLI => Some(&["moonshotai", "moonshotai-cn"]),
        crate::agents::AGENT_GEMINI_CLI | crate::agents::AGENT_ANTIGRAVITY => Some(&["google"]),
        "deepseek" => Some(&["deepseek"]),
        crate::agents::AGENT_COPILOT_CLI => Some(&["github-copilot"]),
        "qwen-code" => Some(&["alibaba"]),
        "amazon-q" => Some(&["amazon-bedrock"]),
        _ => None,
    }
}

fn cli_catalog_cache() -> &'static Mutex<HashMap<String, CachedCatalog>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedCatalog>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cli_catalog(provider_id: &str) -> Option<Vec<AgentModelOption>> {
    if let Ok(cache) = cli_catalog_cache().lock() {
        if let Some(cached) = cache
            .get(provider_id)
            .filter(|entry| entry.fetched_at.elapsed() < CATALOG_TTL)
        {
            return cached.providers.get(provider_id).cloned();
        }
    }
    let models = match provider_id {
        crate::agents::AGENT_CODEX_CLI => read_codex_cli_models().ok()?,
        crate::agents::AGENT_GROK_BUILD => read_grok_build_models().ok()?,
        _ => return None,
    };
    if models.is_empty() {
        return None;
    }
    if let Ok(mut cache) = cli_catalog_cache().lock() {
        let mut providers = HashMap::new();
        providers.insert(provider_id.to_string(), models.clone());
        cache.insert(
            provider_id.to_string(),
            CachedCatalog {
                fetched_at: Instant::now(),
                providers,
            },
        );
    }
    Some(models)
}

fn read_codex_cli_models() -> Result<Vec<AgentModelOption>, String> {
    let stdout = run_cli_stdout(
        "codex",
        &["debug", "models"],
        CLI_CATALOG_TIMEOUT,
        MAX_CLI_CATALOG_BYTES,
        Some(crate::agents::AGENT_CODEX_CLI),
    )?;
    parse_codex_debug_models(&stdout)
}

fn read_grok_build_models() -> Result<Vec<AgentModelOption>, String> {
    let stdout = run_cli_stdout(
        "grok",
        &["models"],
        GROK_CATALOG_TIMEOUT,
        64 * 1024,
        Some(crate::agents::AGENT_GROK_BUILD),
    )?;
    parse_grok_models_text(&stdout)
}

fn run_cli_stdout(
    executable_name: &str,
    args: &[&str],
    timeout: Duration,
    max_bytes: usize,
    config_agent_id: Option<&str>,
) -> Result<String, String> {
    let path = crate::agents::find_on_path(executable_name)
        .ok_or_else(|| format!("The {executable_name} CLI is not on PATH."))?;
    let arguments: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    let invocation = crate::process::invocation(&path, &arguments);
    let mut command = crate::process::command(&invocation.program);
    command
        .args(&invocation.args)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in crate::session::sanitized_environment() {
        command.env(key, value);
    }
    if let Some(agent_id) = config_agent_id {
        if let Some((key, directory)) = crate::accounts::active_config_home(agent_id) {
            command.env(key, directory);
        }
    }
    let mut child = command
        .spawn()
        .map_err(|_| format!("The {executable_name} CLI could not be started."))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("The {executable_name} CLI produced no output."))?;
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut body = Vec::new();
        let mut limited = stdout.take(max_bytes as u64 + 1);
        let _ = limited.read_to_end(&mut body);
        body
    });
    if let Some(stderr) = stderr {
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = stderr.take(64 * 1024).read_to_end(&mut sink);
        });
    }
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(format!("The {executable_name} model list timed out."));
            }
        }
    };
    let stdout = reader
        .join()
        .map_err(|_| format!("The {executable_name} model list could not be read."))?;
    if !status.success() || stdout.len() > max_bytes {
        return Err(format!(
            "The {executable_name} CLI did not return a model list."
        ));
    }
    String::from_utf8(stdout)
        .map_err(|_| format!("The {executable_name} model list was not valid text."))
}

#[derive(Debug, Deserialize)]
struct CodexDebugCatalog {
    models: Vec<CodexDebugModel>,
}

#[derive(Debug, Deserialize)]
struct CodexDebugModel {
    slug: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    visibility: String,
}

fn parse_codex_debug_models(json: &str) -> Result<Vec<AgentModelOption>, String> {
    if json.len() > MAX_CLI_CATALOG_BYTES {
        return Err("The Codex model list was too large.".to_string());
    }
    let catalog: CodexDebugCatalog = serde_json::from_str(json)
        .map_err(|_| "The Codex CLI did not return a model list.".to_string())?;
    let mut models = Vec::new();
    for entry in catalog.models {
        if models.len() >= MAX_MODELS_PER_PROVIDER {
            break;
        }
        if entry.visibility != "list" || !is_model_id(&entry.slug) {
            continue;
        }
        let label = entry.display_name.trim();
        let label = if label.is_empty() {
            entry.slug.as_str()
        } else {
            label
        };
        let Some(label) = safe_label(label) else {
            continue;
        };
        models.push(AgentModelOption {
            id: entry.slug,
            label,
            effort_levels: Vec::new(),
        });
    }
    if models.is_empty() {
        Err("The Codex CLI listed no selectable models.".to_string())
    } else {
        Ok(models)
    }
}

fn parse_grok_models_text(text: &str) -> Result<Vec<AgentModelOption>, String> {
    let mut models = Vec::new();
    for line in text.lines() {
        if models.len() >= MAX_MODELS_PER_PROVIDER {
            break;
        }
        let trimmed = line.trim();
        let rest = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .unwrap_or("");
        if rest.is_empty() {
            continue;
        }
        let id = rest
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches(|ch: char| ch == ')' || ch == ',');
        if !is_model_id(id) || !is_grok_build_model(id) {
            continue;
        }
        if models.iter().any(|model: &AgentModelOption| model.id == id) {
            continue;
        }
        let label = grok_label(id);
        models.push(AgentModelOption {
            id: id.to_string(),
            label,
            effort_levels: Vec::new(),
        });
    }
    if models.is_empty() {
        Err("Grok Build listed no selectable models.".to_string())
    } else {
        Ok(models)
    }
}

fn grok_label(id: &str) -> String {
    let pretty = id
        .split('-')
        .map(|part| {
            if part.chars().all(|ch| ch.is_ascii_digit() || ch == '.') {
                part.to_string()
            } else {
                let mut chars = part.chars();
                match chars.next() {
                    Some(first) => {
                        format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
                    }
                    None => String::new(),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    safe_label(&pretty).unwrap_or_else(|| id.to_string())
}

fn public_catalog() -> Result<CachedCatalog, String> {
    let cached = catalog_cache()
        .lock()
        .map_err(|_| "The model catalog is unavailable.".to_string())?
        .clone();
    if let Some(cached) = cached
        .as_ref()
        .filter(|entry| entry.fetched_at.elapsed() < CATALOG_TTL)
    {
        return Ok(cached.clone());
    }

    match fetch_public_catalog() {
        Ok(catalog) => {
            if let Ok(mut cache) = catalog_cache().lock() {
                *cache = Some(catalog.clone());
            }
            Ok(catalog)
        }
        Err(_) if cached.is_some() => Ok(cached.expect("checked above")),
        Err(error) => Err(error),
    }
}

fn fetch_public_catalog() -> Result<CachedCatalog, String> {
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("ProofStack/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "The public model catalog could not be reached.".to_string())?;
    let response = client
        .get(CATALOG_URL)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .map_err(|_| "The public model catalog could not be reached.".to_string())?;
    if !response.status().is_success() {
        return Err("The public model catalog did not return a model list.".to_string());
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_CATALOG_BYTES as u64)
    {
        return Err("The public model catalog response was too large.".to_string());
    }

    let mut body = Vec::new();
    response
        .take(MAX_CATALOG_BYTES as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|_| "The public model catalog could not be read.".to_string())?;
    if body.len() > MAX_CATALOG_BYTES {
        return Err("The public model catalog response was too large.".to_string());
    }
    let value: Value = serde_json::from_slice(&body)
        .map_err(|_| "The public model catalog returned invalid data.".to_string())?;
    let providers = parse_catalog(&value)?;

    Ok(CachedCatalog {
        fetched_at: Instant::now(),
        providers,
    })
}

fn parse_catalog(value: &Value) -> Result<HashMap<String, Vec<AgentModelOption>>, String> {
    let Some(providers) = value.as_object() else {
        return Err("The public model catalog returned invalid data.".to_string());
    };

    let mut selected = HashMap::new();
    for provider_id in [
        "anthropic",
        "openai",
        "xai",
        "moonshotai",
        "moonshotai-cn",
        "google",
        "deepseek",
        "github-copilot",
        "alibaba",
        "amazon-bedrock",
    ] {
        let Some(models) = providers
            .get(provider_id)
            .and_then(|provider| provider.get("models"))
            .and_then(Value::as_object)
        else {
            continue;
        };
        let mut entries = models
            .iter()
            .filter_map(|(model_id, model)| {
                if !is_selectable_public_model(provider_id, model_id, model) {
                    return None;
                }
                let label = model
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty() && name.len() <= 200)
                    .unwrap_or(model_id);
                let label = safe_label(label)?;
                Some(AgentModelOption {
                    id: model_id.clone(),
                    label,
                    effort_levels: Vec::new(),
                })
            })
            .collect::<Vec<_>>();
        entries.sort_by(|left, right| left.id.cmp(&right.id));
        entries.truncate(MAX_MODELS_PER_PROVIDER);
        selected.insert(provider_id.to_string(), entries);
    }

    Ok(selected)
}

fn is_selectable_public_model(provider_id: &str, model_id: &str, model: &Value) -> bool {
    if !is_model_id(model_id) {
        return false;
    }
    let status = model
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(status.as_str(), "deprecated" | "retired") {
        return false;
    }
    match provider_id {
        "openai" => is_codex_release_model(model_id),
        "anthropic" => is_claude_code_model(model_id),
        "xai" => is_grok_build_model(model_id),
        "moonshotai" | "moonshotai-cn" => is_kimi_code_model(model_id),
        "google" => is_gemini_cli_model(model_id) && is_text_tool_model(model),
        "deepseek" => is_deepseek_cli_model(model_id) && is_text_tool_model(model),
        "github-copilot" => is_text_tool_model(model) && !is_non_agent_model_id(model_id),
        "alibaba" | "amazon-bedrock" => {
            is_text_tool_model(model) && !is_non_agent_model_id(model_id)
        }
        _ => false,
    }
}

fn is_text_tool_model(model: &Value) -> bool {
    if model.get("tool_call").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    let Some(outputs) = model
        .get("modalities")
        .and_then(|modalities| modalities.get("output"))
        .and_then(Value::as_array)
    else {
        return true;
    };
    let kinds: Vec<&str> = outputs.iter().filter_map(Value::as_str).collect();
    kinds.iter().any(|kind| *kind == "text") && kinds.iter().all(|kind| *kind == "text")
}

fn is_non_agent_model_id(model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    [
        "image",
        "imagine",
        "realtime",
        "audio",
        "tts",
        "whisper",
        "transcribe",
        "embed",
        "veo",
        "lyria",
        "daybreak",
        "chatgpt-image",
        "video",
        "omni",
        "computer-use",
        "deep-research",
    ]
    .iter()
    .any(|needle| id.contains(needle))
}

fn is_codex_release_model(model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    if is_non_agent_model_id(&id)
        || id.contains("pro")
        || id.contains("mini")
        || id.contains("nano")
        || id.contains("chat")
        || id.contains("spark")
        || id.starts_with("gpt-4")
        || id.starts_with("chatgpt")
        || id.starts_with("o1")
        || id.starts_with("o3")
        || id.starts_with("o4")
    {
        return false;
    }
    id == "gpt-5.5"
        || id.starts_with("gpt-6-")
        || id.starts_with("gpt-6.")
        || id.starts_with("gpt-5.6-")
}

fn is_claude_code_model(model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    if matches!(id.as_str(), "fable" | "opus" | "sonnet") {
        return true;
    }
    if id.contains("haiku") || has_dated_snapshot_suffix(&id) {
        return false;
    }
    if id.contains("sonnet-4") || id.contains("opus-4") {
        return false;
    }
    id.contains("sonnet") || id.contains("opus") || id.contains("fable")
}

fn is_grok_build_model(model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    if is_non_agent_model_id(&id) || id.contains("multi-agent") || id.starts_with("grok-build-") {
        return false;
    }
    let Some(rest) = id.strip_prefix("grok-4.") else {
        return false;
    };
    let version = rest
        .split(|ch: char| !ch.is_ascii_digit())
        .next()
        .and_then(|digits| digits.parse::<u32>().ok())
        .unwrap_or(0);
    version >= 5
}

fn is_kimi_code_model(model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    id.starts_with("kimi-k2.7") || id.starts_with("kimi-k3")
}

fn is_gemini_cli_model(model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    id.starts_with("gemini-") && !is_non_agent_model_id(&id) && !id.contains("preview-tts")
}

fn is_deepseek_cli_model(model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    !id.contains("vision")
        && (id.contains("flash") || id.contains("pro") || id.contains("deepseek"))
}

fn has_dated_snapshot_suffix(model_id: &str) -> bool {
    let Some((prefix, suffix)) = model_id.rsplit_once('-') else {
        return false;
    };
    suffix.len() == 8 && suffix.bytes().all(|byte| byte.is_ascii_digit()) && !prefix.is_empty()
}

fn is_model_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '/' | '@' | ':'))
}

fn safe_label(value: &str) -> Option<String> {
    if value.is_empty() || value.len() > 200 || value.chars().any(char::is_control) {
        return None;
    }
    Some(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        catalog_provider_ids, parse_catalog, parse_codex_debug_models, parse_grok_models_text,
    };
    use serde_json::json;

    #[test]
    fn named_agent_providers_share_the_current_public_catalog() {
        assert_eq!(
            catalog_provider_ids(crate::agents::AGENT_CLAUDE_CODE),
            Some(["anthropic"].as_slice())
        );
        assert_eq!(
            catalog_provider_ids(crate::agents::AGENT_CODEX_CLI),
            Some(["openai"].as_slice())
        );
        assert_eq!(
            catalog_provider_ids(crate::agents::AGENT_GROK_BUILD),
            Some(["xai"].as_slice())
        );
        assert_eq!(
            catalog_provider_ids(crate::agents::AGENT_KIMI_CLI),
            Some(["moonshotai", "moonshotai-cn"].as_slice())
        );
    }

    #[test]
    fn public_catalog_keeps_current_coding_models_and_drops_retired_api_ids() {
        let catalog = json!({
            "openai": { "models": {
                "gpt-6-sol": { "name": "GPT-6 Sol", "tool_call": true, "modalities": { "output": ["text"] } },
                "gpt-6.1-sol": { "name": "GPT-6.1 Sol", "tool_call": true, "modalities": { "output": ["text"] } },
                "gpt-5.6-luna": { "name": "GPT-5.6 Luna", "tool_call": true, "modalities": { "output": ["text"] } },
                "gpt-5.5": { "name": "GPT-5.5", "tool_call": true, "modalities": { "output": ["text"] } },
                "chatgpt-image-latest": { "name": "chatgpt-image-latest", "tool_call": false, "modalities": { "output": ["text", "image"] } },
                "gpt-daybreak-blue-latest": { "name": "Daybreak Blue", "tool_call": true, "modalities": { "output": ["text"] } },
                "gpt-4.1": { "name": "GPT-4.1", "tool_call": true, "modalities": { "output": ["text"] } },
                "gpt-4.1-mini": { "name": "GPT-4.1 mini", "tool_call": true, "modalities": { "output": ["text"] } },
                "gpt-4o": { "name": "GPT-4o", "tool_call": true, "modalities": { "output": ["text"] } },
                "gpt-5.4": { "name": "GPT-5.4", "tool_call": true, "modalities": { "output": ["text"] } },
                "gpt-5.3-codex-spark": { "name": "GPT-5.3 Codex Spark", "tool_call": true, "modalities": { "output": ["text"] } },
                "gpt-5.2-chat-latest": { "name": "Old GPT", "status": "deprecated", "tool_call": true }
            }},
            "anthropic": { "models": {
                "claude-opus-5-5": { "name": "Claude Opus 5.5", "tool_call": true, "modalities": { "output": ["text"] } },
                "claude-sonnet-5": { "name": "Claude Sonnet 5", "tool_call": true, "modalities": { "output": ["text"] } },
                "claude-fable-5": { "name": "Claude Fable 5", "tool_call": true, "modalities": { "output": ["text"] } },
                "claude-opus-4-8": { "name": "Claude Opus 4.8", "tool_call": true, "modalities": { "output": ["text"] } },
                "claude-haiku-4-5": { "name": "Claude Haiku 4.5", "tool_call": true, "modalities": { "output": ["text"] } },
                "claude-sonnet-4-5-20250929": { "name": "Claude Sonnet 4.5", "tool_call": true, "modalities": { "output": ["text"] } }
            }},
            "xai": { "models": {
                "grok-4.7": { "name": "Grok 4.7", "tool_call": true, "modalities": { "output": ["text"] } },
                "grok-4.6": { "name": "Grok 4.6", "tool_call": true, "modalities": { "output": ["text"] } },
                "grok-4.3": { "name": "Grok 4.3", "tool_call": true, "modalities": { "output": ["text"] } },
                "grok-imagine-image": { "name": "Grok Imagine Image", "tool_call": false, "modalities": { "output": ["image"] } }
            }},
            "moonshotai": { "models": {
                "kimi-k3": { "name": "Kimi K3", "tool_call": true, "modalities": { "output": ["text"] } },
                "kimi-k2.6": { "name": "Kimi K2.6", "tool_call": true, "modalities": { "output": ["text"] } }
            }}
        });

        let parsed = parse_catalog(&catalog).unwrap();
        for (provider, model_id) in [
            ("openai", "gpt-6-sol"),
            ("openai", "gpt-6.1-sol"),
            ("openai", "gpt-5.6-luna"),
            ("openai", "gpt-5.5"),
            ("anthropic", "claude-opus-5-5"),
            ("anthropic", "claude-sonnet-5"),
            ("anthropic", "claude-fable-5"),
            ("xai", "grok-4.7"),
            ("xai", "grok-4.6"),
            ("moonshotai", "kimi-k3"),
        ] {
            assert!(
                parsed[provider].iter().any(|model| model.id == model_id),
                "{provider} should keep {model_id}"
            );
        }
        for (provider, model_id) in [
            ("openai", "chatgpt-image-latest"),
            ("openai", "gpt-daybreak-blue-latest"),
            ("openai", "gpt-4.1"),
            ("openai", "gpt-4.1-mini"),
            ("openai", "gpt-4o"),
            ("openai", "gpt-5.4"),
            ("openai", "gpt-5.3-codex-spark"),
            ("openai", "gpt-5.2-chat-latest"),
            ("anthropic", "claude-opus-4-8"),
            ("anthropic", "claude-haiku-4-5"),
            ("anthropic", "claude-sonnet-4-5-20250929"),
            ("xai", "grok-4.3"),
            ("xai", "grok-imagine-image"),
            ("moonshotai", "kimi-k2.6"),
        ] {
            assert!(
                parsed
                    .get(provider)
                    .into_iter()
                    .flatten()
                    .all(|model| model.id != model_id),
                "{provider} should drop {model_id}"
            );
        }
    }

    #[test]
    fn codex_debug_models_keep_only_visible_cli_entries() {
        let catalog = r#"{
            "models": [
                {"slug":"gpt-6.1-sol","display_name":"GPT-6.1-Sol","visibility":"list"},
                {"slug":"gpt-6-astra","display_name":"GPT-6-Astra","visibility":"list"},
                {"slug":"gpt-reserve","display_name":"GPT-Reserve","visibility":"hide"},
                {"slug":"codex-auto-review","display_name":"Codex Auto Review","visibility":"hide"}
            ]
        }"#;
        let models = parse_codex_debug_models(catalog).unwrap();
        assert_eq!(
            models
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>(),
            vec!["gpt-6.1-sol", "gpt-6-astra"]
        );
    }

    #[test]
    fn grok_models_text_keeps_build_cli_ids() {
        let text = "\
You are logged in with grok.com.\n\
Default model: grok-4.6\n\
Available models:\n\
  - grok-4.7\n\
  - grok-4.7-build-fast\n\
  * grok-4.6 (default)\n\
  - grok-4.5\n\
  - grok-imagine-image\n";
        let models = parse_grok_models_text(text).unwrap();
        assert_eq!(
            models
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>(),
            vec!["grok-4.7", "grok-4.7-build-fast", "grok-4.6", "grok-4.5"]
        );
    }
}
