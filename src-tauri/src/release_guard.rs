//! Approval-bound Flagsmith CLI bridge. No shell strings, no model-controlled execution,
//! no credentials returned to the renderer. Cloud only, explicit project/environment.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::Read,
    process::Stdio,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::AppHandle;

fn null_vec<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Value>, D::Error> {
    Ok(Option::<Vec<Value>>::deserialize(d)?.unwrap_or_default())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Flag {
    #[serde(alias = "feature")]
    name: String,
    enabled: bool,
    #[serde(default)]
    value: Value,
    #[serde(default, deserialize_with = "null_vec")]
    variants: Vec<Value>,
    #[serde(default, alias = "segment_overrides")]
    segment_overrides: u64,
    #[serde(default, alias = "identity_overrides")]
    identity_overrides: u64,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    id: String,
    project: String,
    environment: String,
    name: String,
    action: String,
    percentage: Option<u8>,
    reason: String,
    before: Option<bool>,
    before_percentage: Option<f64>,
    created_at: u64,
    #[serde(skip)]
    snapshot: Option<Flag>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    id: String,
    proposal: Proposal,
    status: String,
    message: String,
    resolved_at: u64,
}
#[derive(Default)]
struct Guard {
    pending: Vec<Proposal>,
    history: Vec<Outcome>,
}
static STATE: OnceLock<Mutex<Guard>> = OnceLock::new();
static WRITES: Mutex<()> = Mutex::new(());
fn state() -> &'static Mutex<Guard> {
    STATE.get_or_init(Default::default)
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
fn validate_target(project: &str, environment: &str) -> Result<(), String> {
    if project.parse::<u64>().ok().filter(|x| *x > 0).is_none()
        || project.len() > 18
        || environment.len() < 8
        || environment.len() > 100
        || !environment
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        || environment.starts_with('-')
    {
        return Err("Use the numeric Flagsmith project ID and client-side environment key.".into());
    }
    Ok(())
}
fn validate_action(
    name: &str,
    action: &str,
    percentage: Option<u8>,
    reason: &str,
) -> Result<(), String> {
    if !valid_name(name) || reason.trim().is_empty() || reason.len() > 2000 {
        return Err("Use a valid flag name and a nonempty reason under 2 KB.".into());
    }
    match (action, percentage) {
        ("create" | "enable" | "disable", None) => Ok(()),
        ("rollout", Some(p)) if p <= 100 => Ok(()),
        _ => Err("Unsupported action or percentage (0–100).".into()),
    }
}
pub(crate) fn planner_tools() -> Value {
    json!([{"name":"propose_flag","description":"Recommend one flag change for human review; does not execute anything. Create is disabled project-wide; rollout requires a control default and exactly one treatment variant.","inputSchema":{"type":"object","required":["name","action","reason"],"additionalProperties":false,"properties":{"name":{"type":"string"},"action":{"enum":["create","enable","disable","rollout"]},"percentage":{"type":"integer","minimum":0,"maximum":100},"reason":{"type":"string"}}}}])
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanArgs {
    name: String,
    action: String,
    percentage: Option<u8>,
    reason: String,
}
pub(crate) fn validate_planner_call(name: &str, args: &Value) -> Result<(), String> {
    if name != "propose_flag" {
        return Err("Unsupported planner call.".into());
    }
    let a: PlanArgs =
        serde_json::from_value(args.clone()).map_err(|_| "Invalid release proposal.")?;
    validate_action(&a.name, &a.action, a.percentage, &a.reason)
}
fn capture(mut stream: impl Read) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0; 8192];
    while let Ok(n) = stream.read(&mut buf) {
        if n == 0 {
            break;
        }
        let keep = n.min((2 * 1024 * 1024usize).saturating_sub(out.len()));
        out.extend_from_slice(&buf[..keep]);
    }
    out
}
fn cli(project: &str, environment: &str, args: &[&str]) -> Result<Value, String> {
    validate_target(project, environment)?;
    let mut full = vec!["--project", project, "--environment", environment];
    full.extend_from_slice(args);
    cli_scoped(&full)
}
// Only internal call sites construct argv. Discovery is read-only and explicitly cloud-scoped.
fn cli_scoped(args: &[&str]) -> Result<Value, String> {
    let exe = crate::agents::find_on_path("flagsmith")
        .ok_or("Install the official Flagsmith CLI v2 and sign in with flagsmith login.")?;
    let mut full = vec![
        "--api-url",
        "https://api.flagsmith.com",
        "--json",
        "--no-input",
    ];
    full.extend_from_slice(args);
    let full: Vec<String> = full.into_iter().map(str::to_string).collect();
    let invocation = crate::process::invocation(&exe, &full);
    let mut command = crate::process::command(&invocation.program);
    command
        .args(&invocation.args)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in [
        "HOME",
        "USERPROFILE",
        "PATH",
        "TMPDIR",
        "TEMP",
        "SYSTEMROOT",
        "LANG",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "FLAGSMITH_API_KEY",
    ] {
        if let Some(v) = std::env::var_os(key) {
            command.env(key, v);
        }
    }
    if let Some(path) = crate::agents::runtime_path() {
        command.env("PATH", path);
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        command.current_dir(home);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|_| "Unable to start Flagsmith CLI.")?;
    let out = child.stdout.take().ok_or("Missing CLI output.")?;
    let err = child.stderr.take().ok_or("Missing CLI error output.")?;
    let out = std::thread::spawn(move || capture(out));
    let err = std::thread::spawn(move || capture(err));
    let deadline = Instant::now() + Duration::from_secs(45);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                #[cfg(unix)]
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err("Flagsmith CLI timed out. A write may have been applied; refresh before retrying.".into());
            }
        }
    };
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();
    if !status.success() {
        let detail = String::from_utf8_lossy(&err);
        if detail.contains("not logged in") {
            return Err("Flagsmith is not signed in. Run flagsmith login in your terminal.".into());
        }
        return Err(format!("Flagsmith CLI failed (exit {}). Verify sign-in, project/environment, permissions and server version. Refresh before retrying a write.", status.code().unwrap_or(-1)));
    }
    serde_json::from_slice(&out).map_err(|_| {
        "Flagsmith CLI returned unexpected JSON. Refresh before retrying a write.".into()
    })
}
fn list(project: &str, env: &str) -> Result<Vec<Flag>, String> {
    let value = cli(project, env, &["flag", "list"])?;
    serde_json::from_value(value)
        .map_err(|_| "Unrecognized Flagsmith flag list; no changes made.".into())
}
#[tauri::command]
pub async fn release_guard_discover() -> Result<Value, String> {
    blocking(move || {
        let orgs = cli_scoped(&["organisation", "list", "--jq", "[.[]|{id,name}]"])?;
        let mut projects = Vec::new();
        let orgs = orgs.as_array().ok_or("Invalid organisation list.")?;
        // Bound discovery fanout. Manual entry remains available for large accounts.
        for org in orgs.iter().take(5) {
            let id = org.get("id").and_then(Value::as_u64).ok_or("Invalid organisation ID.")?.to_string();
            let list = cli_scoped(&["--organisation", &id, "project", "list", "--jq", "[.[]|{id,name}]"])?;
            for project in list.as_array().ok_or("Invalid project list.")?.iter().take(15) {
                let pid = project.get("id").and_then(Value::as_u64).ok_or("Invalid project ID.")?.to_string();
                projects.push(json!({"id":pid,"name":project.get("name").and_then(Value::as_str).unwrap_or("Project"),"organisation":org.get("name").and_then(Value::as_str).unwrap_or("Organisation")}));
            }
        }
        Ok(json!(projects))
    }).await
}
#[tauri::command]
pub async fn release_guard_environments(project: String) -> Result<Value, String> {
    if project.parse::<u64>().ok().filter(|v| *v > 0).is_none()
        || project.len() > 18
        || !project.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("Enter a numeric project ID.".into());
    }
    blocking(move || {
        let rows = cli_scoped(&[
            "--project",
            &project,
            "environment",
            "list",
            "--jq",
            "[.[]|{id,name,api_key}]",
        ])?;
        let mut envs = Vec::new();
        for row in rows.as_array().ok_or("Invalid environment list.")? {
            let Some(key) = row.get("api_key").and_then(Value::as_str) else {
                continue;
            };
            if validate_target(&project, key).is_err() {
                continue;
            }
            envs.push(json!({"id":row.get("id"),"name":row.get("name"),"key":key}));
        }
        Ok(json!(envs))
    })
    .await
}
fn detail(project: &str, env: &str, name: &str) -> Result<Flag, String> {
    serde_json::from_value(cli(project, env, &["flag", "get", name])?)
        .map_err(|_| "Unrecognized Flagsmith flag detail; no changes made.".into())
}
fn snapshot(project: &str, env: &str, name: &str) -> Result<Option<Flag>, String> {
    if list(project, env)?.iter().any(|f| f.name == name) {
        detail(project, env, name).map(Some)
    } else {
        Ok(None)
    }
}
fn treatment(f: &Flag) -> Result<&Value, String> {
    if f.value != json!("control")
        || f.variants.len() != 1
        || f.variants[0].get("value") != Some(&json!("treatment"))
        || f.variants[0].get("id").and_then(Value::as_u64).is_none()
    {
        return Err("Rollout requires default value control and exactly one treatment variant (created by Release Guard).".into());
    }
    Ok(&f.variants[0])
}
fn validate_snapshot(action: &str, current: Option<&Flag>) -> Result<(), String> {
    if action == "create" {
        if current.is_some() {
            return Err("Flag already exists; choose another name.".into());
        }
        return Ok(());
    }
    let current = current.ok_or("Flag not found in this environment.")?;
    if current.segment_overrides > 0 || current.identity_overrides > 0 {
        return Err("This flag has segment/identity overrides. Release Guard refuses environment-wide changes to avoid misleading rollback; manage overrides in Flagsmith first.".into());
    }
    if action == "rollout" {
        treatment(current)?;
    }
    Ok(())
}
fn record(g: &mut Guard, p: Proposal, status: &str, message: String) {
    g.history.insert(
        0,
        Outcome {
            id: p.id.clone(),
            proposal: p,
            status: status.into(),
            message,
            resolved_at: now(),
        },
    );
    g.history.truncate(200);
}
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|_| "Release Guard operation interrupted.".to_string())?
}
#[tauri::command]
pub fn release_guard_status() -> Value {
    json!({"available":crate::agents::find_on_path("flagsmith").is_some()})
}
#[tauri::command]
pub async fn release_guard_list(project: String, environment: String) -> Result<Value, String> {
    blocking(move || {
        let mut flags = list(&project, &environment)?;
        // list omits variant allocations. Fetch detail only for rollout-shaped flags,
        // with a small cap so large environments remain responsive.
        for flag in flags
            .iter_mut()
            .filter(|f| f.value == json!("control"))
            .take(8)
        {
            if let Ok(observed) = detail(&project, &environment, &flag.name) {
                *flag = observed;
            }
        }
        Ok(json!({"flags":flags,"project":project,"environment":environment}))
    })
    .await
}
/// Inspect only an explicitly selected registered FlagForge AI project. No file contents
/// or secret configuration are collected; the planner receives file metadata only.
fn repo_context(app: &AppHandle, id: &str) -> Result<Value, String> {
    let project = crate::load_workspace(app)?
        .projects
        .into_iter()
        .find(|p| p.id == id)
        .ok_or("Select a registered FlagForge AI project.")?;
    let repo = git2::Repository::open(&project.canonical_path)
        .map_err(|_| "The selected project is not an accessible Git repository.")?;
    let mut options = git2::StatusOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .exclude_submodules(true);
    let statuses = repo
        .statuses(Some(&mut options))
        .map_err(|_| "Could not read repository status.")?;
    let files: Vec<Value> = statuses.iter().take(80).map(|e| json!({"path":crate::credentials::redact(e.path().unwrap_or("(non-UTF8 path)")),"status":format!("{:?}",e.status())})).collect();
    let head = repo
        .head()
        .ok()
        .and_then(|h| h.target())
        .map(|oid| oid.to_string());
    Ok(
        json!({"project":project.name,"head":head,"changedCount":statuses.len(),"changedFiles":files,"testEvidence":"not run by Release Guard"}),
    )
}
#[tauri::command]
pub async fn release_guard_repo(app: AppHandle, project_id: String) -> Result<Value, String> {
    blocking(move || repo_context(&app, &project_id)).await
}
#[tauri::command]
pub async fn release_guard_plan(
    app: AppHandle,
    project: String,
    environment: String,
    request: String,
    project_id: Option<String>,
) -> Result<crate::proofstack_mcp_planner::Plan, String> {
    validate_target(&project, &environment)?;
    if request.trim().is_empty() || request.len() > 4000 {
        return Err("Use a short request and refresh flags.".into());
    }
    // Only names/states and optional repository metadata, never flag values or SDK keys, are sent to Codex.
    let context_app = app.clone();
    let (observed, context) = blocking(move || {
        let context = match project_id {
            Some(id) if !id.is_empty() => repo_context(&context_app, &id)?,
            _ => Value::Null,
        };
        Ok((list(&project, &environment)?, context))
    })
    .await?;
    let names: Vec<Value> = observed.into_iter().take(100).map(|f| json!({"name":f.name,"enabled":f.enabled,"hasOverrides":f.segment_overrides>0||f.identity_overrides>0,"controlDefault":f.value==json!("control")})).collect();
    crate::proofstack_mcp_planner::plan_release(app, json!({"request":crate::credentials::redact(&request),"observedFlags":names,"repository":context}).to_string()).await
}
// Actual SDK evaluation of a synthetic identity. No admin credentials or writes.
#[tauri::command]
pub async fn release_guard_evaluate(
    project: String,
    environment: String,
    name: String,
    identity: String,
) -> Result<Value, String> {
    validate_target(&project, &environment)?;
    if !valid_name(&name)
        || !identity.starts_with("release-guard-demo-")
        || identity.len() > 80
        || !identity
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("Use a flag name and a synthetic release-guard-demo-* identity.".into());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "SDK connection failed.")?;
    let response = client
        .get("https://edge.api.flagsmith.com/api/v1/identities/")
        .header("X-Environment-Key", &environment)
        .query(&[("identifier", &identity)])
        .send()
        .await
        .map_err(|_| "SDK evaluation failed; default to control.")?;
    if !response.status().is_success() {
        return Err(format!(
            "Flagsmith SDK returned HTTP {}; default to control.",
            response.status().as_u16()
        ));
    }
    let value: Value = response
        .json()
        .await
        .map_err(|_| "Invalid SDK response; default to control.")?;
    let rows = value
        .get("flags")
        .and_then(Value::as_array)
        .ok_or("SDK response has no flags.")?;
    let flag = rows.iter().find(|f| {
        f.get("feature")
            .and_then(|v| v.get("name"))
            .and_then(Value::as_str)
            == Some(name.as_str())
    });
    let enabled = flag
        .and_then(|f| f.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let treatment = enabled
        && flag
            .and_then(|f| f.get("feature_state_value"))
            .and_then(Value::as_str)
            == Some("treatment");
    Ok(
        json!({"name":name,"identity":identity,"enabled":enabled,"treatment":treatment,"found":flag.is_some()}),
    )
}
#[tauri::command]
pub async fn release_guard_propose(
    project: String,
    environment: String,
    name: String,
    action: String,
    percentage: Option<u8>,
    reason: String,
) -> Result<Proposal, String> {
    validate_target(&project, &environment)?;
    validate_action(&name, &action, percentage, &reason)?;
    blocking(move || {
        let current = snapshot(&project, &environment, &name)?;
        validate_snapshot(&action, current.as_ref())?;
        let p = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            project,
            environment,
            name,
            action,
            percentage,
            reason: crate::credentials::redact(&reason),
            before: current.as_ref().map(|f| f.enabled),
            before_percentage: current
                .as_ref()
                .and_then(|f| treatment(f).ok())
                .and_then(|v| v.get("weight"))
                .and_then(Value::as_f64),
            created_at: now(),
            snapshot: current,
        };
        let mut g = state()
            .lock()
            .map_err(|_| "Release Guard state unavailable.")?;
        if g.pending.iter().any(|existing| {
            existing.project == p.project
                && existing.environment == p.environment
                && existing.name == p.name
        }) {
            return Err("Resolve the pending change to this flag first.".into());
        }
        if g.pending.len() >= 50 {
            return Err("Resolve existing proposals first.".into());
        }
        g.pending.push(p.clone());
        Ok(p)
    })
    .await
}
#[tauri::command]
pub fn release_guard_pending() -> Result<Vec<Proposal>, String> {
    Ok(state()
        .lock()
        .map_err(|_| "Release Guard state unavailable.")?
        .pending
        .clone())
}
#[tauri::command]
pub fn release_guard_history() -> Result<Vec<Outcome>, String> {
    Ok(state()
        .lock()
        .map_err(|_| "Release Guard state unavailable.")?
        .history
        .clone())
}
#[tauri::command]
pub fn release_guard_reject(id: String) -> Result<(), String> {
    let mut g = state()
        .lock()
        .map_err(|_| "Release Guard state unavailable.")?;
    let i = g
        .pending
        .iter()
        .position(|p| p.id == id)
        .ok_or("Proposal not found or already resolved.")?;
    let p = g.pending.remove(i);
    record(
        &mut g,
        p,
        "rejected",
        "Rejected by operator. No changes made.".into(),
    );
    Ok(())
}
fn execute(p: &Proposal) -> Result<String, String> {
    let fresh = snapshot(&p.project, &p.environment, &p.name)?;
    if fresh != p.snapshot {
        return Err(
            "Flag changed after proposal. Nothing was written. Refresh and request a new approval."
                .into(),
        );
    }
    validate_snapshot(&p.action, fresh.as_ref())?;
    let name = p.name.as_str();
    match p.action.as_str() {
        "create" => {
            cli(
                &p.project,
                &p.environment,
                &[
                    "feature",
                    "create",
                    name,
                    "--enabled=false",
                    "--value",
                    "control",
                    "--variants",
                    r#"[{"value":"treatment","weight":0}]"#,
                    "--description",
                    "Release Guard: disabled until approved; control/treatment rollout.",
                ],
            )?;
        }
        "enable" | "disable" => {
            let option = if p.action == "enable" {
                "--enable"
            } else {
                "--disable"
            };
            cli(
                &p.project,
                &p.environment,
                &["flag", "update", name, option, "--yes"],
            )?;
        }
        "rollout" => {
            let v = treatment(fresh.as_ref().ok_or("Flag missing.")?)?;
            let weight = format!(
                "{}={}",
                v["id"].as_u64().ok_or("Variant ID missing.")?,
                p.percentage.ok_or("Percentage missing.")?
            );
            cli(
                &p.project,
                &p.environment,
                &[
                    "flag", "update", name, "--enable", "--weight", &weight, "--yes",
                ],
            )?;
        }
        _ => return Err("Unknown action.".into()),
    }
    let after = detail(&p.project, &p.environment, name).map_err(|_| {
        "Write returned success, but verification failed. Refresh Flagsmith before retrying."
    })?;
    let verified = match p.action.as_str() {
        "create" => !after.enabled && treatment(&after).is_ok(),
        "enable" => after.enabled,
        "disable" => !after.enabled,
        "rollout" => {
            after.enabled
                && treatment(&after)
                    .ok()
                    .and_then(|v| v.get("weight"))
                    .and_then(Value::as_f64)
                    == p.percentage.map(f64::from)
        }
        _ => false,
    };
    if !verified {
        return Err("Write returned success but observed state differs. Refresh Flagsmith and investigate before retrying.".into());
    }
    Ok(format!(
        "Verified Flagsmith state for {}: {}.",
        p.name,
        if p.action == "rollout" {
            format!("{}% treatment", p.percentage.unwrap_or(0))
        } else if after.enabled {
            "enabled".into()
        } else {
            "disabled".into()
        }
    ))
}
#[tauri::command]
pub async fn release_guard_approve(id: String) -> Result<Value, String> {
    blocking(move || {
        // Serialize mutation and consume the proposal exactly once; no state mutex across network I/O.
        let _write = WRITES
            .lock()
            .map_err(|_| "Release Guard write lock unavailable.")?;
        let p = {
            let mut g = state()
                .lock()
                .map_err(|_| "Release Guard state unavailable.")?;
            let i = g
                .pending
                .iter()
                .position(|p| p.id == id)
                .ok_or("Proposal not found or already resolved.")?;
            g.pending.remove(i)
        };
        let result = execute(&p);
        let mut g = state()
            .lock()
            .map_err(|_| "Release Guard state unavailable.")?;
        match result {
            Ok(msg) => {
                record(&mut g, p, "approved", msg.clone());
                Ok(json!({"message":msg}))
            }
            Err(e) => {
                record(&mut g, p, "failed", e.clone());
                Err(e)
            }
        }
    })
    .await
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_null_variants_from_live_cli() {
        let flag: Flag = serde_json::from_value(
            json!({"feature":"show_demo_button","enabled":false,"value":"control","variants":null}),
        )
        .unwrap();
        assert!(flag.variants.is_empty());
        assert!(validate_snapshot("rollout", Some(&flag)).is_err());
        assert!(validate_snapshot("enable", Some(&flag)).is_ok());
    }
    #[test]
    fn strict_args() {
        assert!(validate_action("--yes", "enable", None, "reason").is_err());
        assert!(validate_action("new_checkout", "rollout", Some(101), "reason").is_err());
        assert!(validate_action("new_checkout", "rollout", Some(10), "reason").is_ok());
        assert!(validate_target("1", "abcdEFGH1234").is_ok());
        assert!(validate_target("--yes", "abcdefgh").is_err());
    }
    #[test]
    fn cli_json_and_rollout() {
        let f:Flag=serde_json::from_value(json!({"feature":"checkout","enabled":true,"value":"control","variants":[{"id":1,"value":"treatment","weight":10}],"segment_overrides":0})).unwrap();
        assert!(validate_snapshot("rollout", Some(&f)).is_ok());
        assert!(validate_snapshot("create", Some(&f)).is_err());
        let mut overridden = f;
        overridden.segment_overrides = 1;
        assert!(validate_snapshot("disable", Some(&overridden)).is_err());
    }
    #[test]
    fn model_output_not_arbitrary_command() {
        assert!(validate_planner_call("shell", &json!({})).is_err());
        assert!(validate_planner_call(
            "propose_flag",
            &json!({"name":"checkout","action":"enable","reason":"review","extra":1})
        )
        .is_err());
    }
}
