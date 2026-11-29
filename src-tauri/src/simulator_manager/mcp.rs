//! Stdio MCP server for coding agents. Slim profile changes are not exposed.

use crate::session::LaunchPlan;
use crate::tools::AgentTool;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

pub const SERVER_ID: &str = "simulator";

const TOOLS: &[(&str, &str, &str)] = &[
    (
        "simulator_list",
        "List installed iOS simulators.",
        r#"{"type":"object","properties":{}}"#,
    ),
    (
        "simulator_boot",
        "Boot a simulator by UDID. Uses the project's committed slim profile; does not change slimming.",
        r#"{"type":"object","properties":{"udid":{"type":"string"}},"required":["udid"]}"#,
    ),
    (
        "simulator_install_app",
        "Install a .app bundle on a booted simulator.",
        r#"{"type":"object","properties":{"udid":{"type":"string"},"appPath":{"type":"string"}},"required":["udid","appPath"]}"#,
    ),
    (
        "simulator_launch_app",
        "Launch an installed app by bundle id.",
        r#"{"type":"object","properties":{"udid":{"type":"string"},"bundleId":{"type":"string"}},"required":["udid","bundleId"]}"#,
    ),
    (
        "simulator_take_screenshot",
        "Capture one PNG screenshot of the simulator.",
        r#"{"type":"object","properties":{"udid":{"type":"string"}},"required":["udid"]}"#,
    ),
    (
        "simulator_tap",
        "Tap the simulator at view coordinates.",
        r#"{"type":"object","properties":{"udid":{"type":"string"},"x":{"type":"number"},"y":{"type":"number"},"viewWidth":{"type":"number"},"viewHeight":{"type":"number"}},"required":["udid","x","y"]}"#,
    ),
    (
        "simulator_swipe",
        "Drag/swipe on the simulator.",
        r#"{"type":"object","properties":{"udid":{"type":"string"},"fromX":{"type":"number"},"fromY":{"type":"number"},"toX":{"type":"number"},"toY":{"type":"number"},"durationMs":{"type":"integer"}},"required":["udid","fromX","fromY","toX","toY"]}"#,
    ),
    (
        "simulator_type",
        "Type text into the simulator.",
        r#"{"type":"object","properties":{"udid":{"type":"string"},"value":{"type":"string"}},"required":["udid","value"]}"#,
    ),
    (
        "simulator_logs",
        "Read recent simulator logs.",
        r#"{"type":"object","properties":{"udid":{"type":"string"}},"required":["udid"]}"#,
    ),
    (
        "simulator_measure",
        "Measure the simulator process-tree footprint (phys_footprint, not RSS).",
        r#"{"type":"object","properties":{"udid":{"type":"string"}},"required":["udid"]}"#,
    ),
    (
        "simulator_shutdown",
        "Shut down a simulator.",
        r#"{"type":"object","properties":{"udid":{"type":"string"}},"required":["udid"]}"#,
    ),
];

pub fn host_tools() -> Vec<AgentTool> {
    TOOLS
        .iter()
        .map(|(name, description, schema)| AgentTool {
            provider_id: SERVER_ID.to_string(),
            server_name: SERVER_ID.to_string(),
            tool_name: (*name).to_string(),
            description: (*description).to_string(),
            input_schema: serde_json::from_str(schema).unwrap_or(json!({"type":"object"})),
        })
        .collect()
}

pub fn execute_tool(name: &str, arguments: Value) -> Result<String, String> {
    match name {
        "simulator_list" => Ok(serde_json::to_string_pretty(&super::list()?).unwrap_or_default()),
        "simulator_boot" => {
            let udid = string_arg(&arguments, "udid")?;
            Ok(serde_json::to_string_pretty(&super::boot(udid)?).unwrap_or_default())
        }
        "simulator_install_app" => {
            super::install_app(string_arg(&arguments, "udid")?, string_arg(&arguments, "appPath")?)?;
            Ok("installed".into())
        }
        "simulator_launch_app" => {
            super::launch_app(string_arg(&arguments, "udid")?, string_arg(&arguments, "bundleId")?)
        }
        "simulator_take_screenshot" => {
            let path = super::take_screenshot(string_arg(&arguments, "udid")?)?;
            Ok(path.display().to_string())
        }
        "simulator_tap" => {
            let request = super::input::InputRequest {
                udid: string_arg(&arguments, "udid")?,
                input: super::input::SimulatorInput::Tap {
                    x: number_arg(&arguments, "x")?,
                    y: number_arg(&arguments, "y")?,
                },
                view_width: arguments
                    .get("viewWidth")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                view_height: arguments
                    .get("viewHeight")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                capture_width: 0.0,
                capture_height: 0.0,
            };
            super::input::send(request)?;
            Ok("ok".into())
        }
        "simulator_swipe" => {
            let request = super::input::InputRequest {
                udid: string_arg(&arguments, "udid")?,
                input: super::input::SimulatorInput::Drag {
                    from_x: number_arg(&arguments, "fromX")?,
                    from_y: number_arg(&arguments, "fromY")?,
                    to_x: number_arg(&arguments, "toX")?,
                    to_y: number_arg(&arguments, "toY")?,
                    duration_ms: arguments
                        .get("durationMs")
                        .and_then(Value::as_u64)
                        .unwrap_or(300) as u32,
                },
                view_width: arguments
                    .get("viewWidth")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                view_height: arguments
                    .get("viewHeight")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                capture_width: 0.0,
                capture_height: 0.0,
            };
            super::input::send(request)?;
            Ok("ok".into())
        }
        "simulator_type" => {
            let request = super::input::InputRequest {
                udid: string_arg(&arguments, "udid")?,
                input: super::input::SimulatorInput::Text {
                    value: string_arg(&arguments, "value")?,
                },
                view_width: 0.0,
                view_height: 0.0,
                capture_width: 0.0,
                capture_height: 0.0,
            };
            super::input::send(request)?;
            Ok("ok".into())
        }
        "simulator_logs" => super::logs(string_arg(&arguments, "udid")?),
        "simulator_measure" => {
            Ok(serde_json::to_string_pretty(&super::resources(string_arg(&arguments, "udid")?)?)
                .unwrap_or_default())
        }
        "simulator_shutdown" => {
            super::shutdown(string_arg(&arguments, "udid")?)?;
            Ok("shutdown".into())
        }
        "simulator_slim_enable" | "simulator_slim_disable" | "simulator_delete" => {
            Err("Agents cannot change slimming or delete simulators. Use the project's committed .proofstack/simulator.json or the Simulator workspace.".into())
        }
        other => Err(format!("Unknown simulator tool `{other}`.")),
    }
}

fn string_arg(value: &Value, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("Missing `{key}`."))
}

fn number_arg(value: &Value, key: &str) -> Result<f64, String> {
    value
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("Missing `{key}`."))
}

pub fn apply_to_plan(plan: &mut LaunchPlan) {
    if !crate::agents::manifest(&plan.runtime_id).is_some_and(|manifest| manifest.capabilities.mcp)
    {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let command = vec![exe.display().to_string(), "simulator-mcp".to_string()];
    let existing = crate::plugins::PluginLaunch {
        provider_ids: crate::plugins::launch_injection(&plan.runtime_id).provider_ids,
        environment: plan.plugin_environment.clone(),
        arguments: Vec::new(),
        mcp_config_path: plan.plugin_mcp_config.clone(),
    };
    let merged = crate::plugins::merge_stdio_server(
        existing,
        &plan.runtime_id,
        SERVER_ID,
        command,
        Vec::new(),
    );
    for (key, value) in merged.environment {
        plan.plugin_environment
            .retain(|(existing, _)| existing != &key);
        plan.plugin_environment.push((key, value));
    }
    if !merged.arguments.is_empty() {
        plan.args.extend(merged.arguments);
    }
    if let Some(path) = merged.mcp_config_path {
        plan.plugin_mcp_config = Some(path);
    }
}

pub fn run_stdio() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let reader = BufReader::new(stdin.lock());
    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request.get("method").and_then(Value::as_str).unwrap_or("");
        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "proofstack-simulator", "version": "1" }
                }
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": TOOLS.iter().map(|(name, description, schema)| {
                        json!({
                            "name": name,
                            "description": description,
                            "inputSchema": serde_json::from_str::<Value>(schema).unwrap_or(json!({"type":"object"}))
                        })
                    }).collect::<Vec<_>>()
                }
            }),
            "tools/call" => {
                let params = request.get("params").cloned().unwrap_or(json!({}));
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
                match execute_tool(name, arguments) {
                    Ok(text) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "content": [{ "type": "text", "text": text }] }
                    }),
                    Err(error) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "isError": true,
                            "content": [{ "type": "text", "text": error }]
                        }
                    }),
                }
            }
            "notifications/initialized" | "notifications/cancelled" => continue,
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": "Method not found" }
            }),
        };
        if writeln!(stdout, "{response}").is_err() {
            break;
        }
        let _ = stdout.flush();
    }
}

pub fn screenshot_dir() -> PathBuf {
    std::env::temp_dir().join("proofstack-simulator")
}
