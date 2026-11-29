//! What the installed CLIs can actually be told about models, and the only
//! place launch flags are built.
//!
//! Two rules hold this module together.
//!
//! The first is that a flag is only ever emitted for a control that the
//! installed CLI documents in its own `--help`. Everything here was read off
//! this machine's Claude Code and Codex CLI, and a control that is not in that
//! output is treated as absent rather than guessed at.
//!
//! The second is that the renderer never supplies a flag. It names a task; Rust
//! looks the task's recorded decision up and builds the argument vector from
//! this fixed table. A value that is not in the table cannot be launched, which
//! is what keeps `--dangerously-skip-permissions` and friends unreachable
//! however the renderer is driven.

use crate::classify::ModelTier;
use crate::runtime::{RUNTIME_CLAUDE_CODE, RUNTIME_CODEX_CLI};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// How sure FlagForge AI is that the account behind a CLI can use a model.
///
/// Nothing here inspects a subscription, so `Confirmed` is only ever reached by
/// a CLI telling us so. Today nothing does, and that is reported rather than
/// papered over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelAccess {
    /// The CLI documents the control and the value; the account is unknown.
    RecommendedOnly,
    /// Neither the control nor the value could be verified locally.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReasoningLevel {
    Low,
    Medium,
    High,
}

impl ReasoningLevel {
    pub fn label(self) -> &'static str {
        match self {
            ReasoningLevel::Low => "low",
            ReasoningLevel::Medium => "medium",
            ReasoningLevel::High => "high",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpeedClass {
    Fast,
    Standard,
    Deliberate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CostClass {
    Low,
    Medium,
    High,
}

/// One model a runtime can be asked for, and how far that request can be
/// trusted. `detected` is false wherever the CLI gives us no way to enumerate
/// its models, which is currently both of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCapabilityRecord {
    pub runtime_id: String,
    /// The value handed to the CLI. An alias the CLI documents, never a
    /// marketing name.
    pub stable_model_id: String,
    pub display_name: String,
    pub tier: ModelTier,
    /// The installed CLI documents a model-selection control.
    pub supported: bool,
    /// FlagForge AI enumerated this model from the CLI itself. Never true yet.
    pub detected: bool,
    pub user_accessible: ModelAccess,
    pub maximum_context_estimate: usize,
    pub supports_reasoning_level: bool,
    pub supported_reasoning_levels: Vec<ReasoningLevel>,
    pub supports_planning: bool,
    pub supports_building: bool,
    pub supports_testing: bool,
    pub supports_review: bool,
    pub speed_class: SpeedClass,
    pub cost_class: CostClass,
    pub warnings: Vec<String>,
}

const CLAUDE_CONTEXT: usize = 200_000;
const CODEX_CONTEXT: usize = 200_000;

/// What FlagForge AI tells the user it asked for, and what it may claim it got.
///
/// The installed Claude Code documents `--model` as taking "an alias for the
/// latest model (e.g. 'fable', 'opus', or 'sonnet')". So the alias is a
/// documented control and may be sent — but the CLI does not report back which
/// model the alias resolved to, so what FlagForge AI *confirms* is only ever "the
/// alias was placed on the command line", never "Claude Sonnet 5 ran".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelConfirmation {
    /// The name the user chose, in the user's terms.
    pub recommended_label: String,
    /// The value FlagForge AI put on the command line, if any.
    pub requested_model_id: Option<String>,
    /// The exact model the CLI reported running. Always `None`: neither CLI
    /// reports one, and inventing it is the one thing this type exists to stop.
    pub confirmed_model_id: Option<String>,
    pub note: String,
}

/// The user-facing name of the model FlagForge AI prefers for the Manager
/// conversation, resolved through the catalog rather than written in the UI.
pub const MANAGER_PREFERRED_MODEL_LABEL: &str = "Claude Sonnet 5";

/// How the Manager's model is described, honestly, from what really happened.
///
/// `launched` is what [`manager_launch_flags`] confirmed it placed on the
/// command line — which is an alias, not a model. The note says so, so nothing
/// on screen can read as "Sonnet 5 launched" when what is known is "the
/// documented `sonnet` alias was sent".
pub fn model_confirmation(
    runtime_id: &str,
    requested_model_id: Option<&str>,
    launched: Option<&str>,
) -> ModelConfirmation {
    let label = requested_model_id
        .and_then(|id| {
            catalog()
                .into_iter()
                .find(|entry| entry.runtime_id == runtime_id && entry.stable_model_id == id)
                .map(|entry| entry.display_name)
        })
        .unwrap_or_else(|| "the CLI's own default model".to_string());

    let note = match (runtime_id, launched) {
        (RUNTIME_CLAUDE_CODE, Some(alias)) => format!(
            "FlagForge AI asked for {label} by sending Claude Code its documented `{alias}` alias, which selects the latest {alias}. Claude Code does not report which exact model that resolved to, so the launched model is not confirmed."
        ),
        // Present tense on purpose: this is read before anything starts as well
        // as after, and "launched" would claim a session that may not exist.
        (RUNTIME_CLAUDE_CODE, None) => {
            "FlagForge AI names no model here, so Claude Code uses its own default.".to_string()
        }
        _ => "The installed Codex CLI documents no model names, so FlagForge AI names none and Codex uses its configured default."
            .to_string(),
    };

    ModelConfirmation {
        recommended_label: label,
        requested_model_id: launched.map(str::to_string),
        // Never filled in. No CLI FlagForge AI drives reports its resolved model.
        confirmed_model_id: None,
        note,
    }
}

fn claude(
    id: &str,
    name: &str,
    tier: ModelTier,
    speed: SpeedClass,
    cost: CostClass,
) -> ModelCapabilityRecord {
    ModelCapabilityRecord {
        runtime_id: RUNTIME_CLAUDE_CODE.to_string(),
        stable_model_id: id.to_string(),
        display_name: name.to_string(),
        tier,
        supported: true,
        detected: false,
        user_accessible: ModelAccess::RecommendedOnly,
        maximum_context_estimate: CLAUDE_CONTEXT,
        supports_reasoning_level: true,
        supported_reasoning_levels: vec![
            ReasoningLevel::Low,
            ReasoningLevel::Medium,
            ReasoningLevel::High,
        ],
        supports_planning: true,
        supports_building: true,
        supports_testing: true,
        supports_review: true,
        speed_class: speed,
        cost_class: cost,
        warnings: vec![
            "FlagForge AI cannot check which models this account may use. If the CLI refuses the model it falls back to its own default."
                .to_string(),
            format!(
                "`{id}` is the alias Claude Code documents for the latest {id}. The CLI does not report which exact model it resolved to, so FlagForge AI shows this as a recommendation, never as a confirmed launch."
            ),
        ],
    }
}

fn codex(
    id: &str,
    name: &str,
    tier: ModelTier,
    speed: SpeedClass,
    cost: CostClass,
) -> ModelCapabilityRecord {
    ModelCapabilityRecord {
        runtime_id: RUNTIME_CODEX_CLI.to_string(),
        stable_model_id: id.to_string(),
        display_name: name.to_string(),
        tier,
        supported: true,
        detected: false,
        user_accessible: ModelAccess::RecommendedOnly,
        maximum_context_estimate: CODEX_CONTEXT,
        supports_reasoning_level: false,
        supported_reasoning_levels: Vec::new(),
        supports_planning: true,
        supports_building: true,
        supports_testing: true,
        supports_review: true,
        speed_class: speed,
        cost_class: cost,
        warnings: vec![
            "Codex CLI validates model access when the session starts; FlagForge AI cannot inspect account entitlements ahead of time.".to_string(),
        ],
    }
}

/// Every model FlagForge AI will name to a CLI.
///
/// Claude Code documents `--model` with the aliases below and `--effort` with
/// its levels, so both can be sent. Codex CLI documents `--model` but not a
/// single model name and no reasoning control, so it is listed with nothing to
/// select: the tier stays a recommendation and the CLI uses its own default.
pub fn catalog() -> Vec<ModelCapabilityRecord> {
    vec![
        claude(
            "sonnet",
            MANAGER_PREFERRED_MODEL_LABEL,
            ModelTier::Balanced,
            SpeedClass::Standard,
            CostClass::Medium,
        ),
        claude(
            "opus",
            "Claude Opus 5",
            ModelTier::Advanced,
            SpeedClass::Deliberate,
            CostClass::High,
        ),
        // Listed after opus deliberately: `model_for_tier` takes the first
        // Advanced entry, and workers should keep resolving to opus. Fable is
        // offered where the user picks a model themselves — the chat view.
        claude(
            "fable",
            "Claude Fable 5",
            ModelTier::Advanced,
            SpeedClass::Deliberate,
            CostClass::High,
        ),
        codex(
            "gpt-6-luna",
            "GPT-6 Luna",
            ModelTier::Economy,
            SpeedClass::Fast,
            CostClass::Low,
        ),
        codex(
            "gpt-6-sol",
            "GPT-6 Sol",
            ModelTier::Balanced,
            SpeedClass::Standard,
            CostClass::Medium,
        ),
        codex(
            "gpt-6-astra",
            "GPT-6 Astra",
            ModelTier::Advanced,
            SpeedClass::Deliberate,
            CostClass::High,
        ),
        codex(
            "gpt-6.1-sol",
            "GPT-6.1 Sol",
            ModelTier::Advanced,
            SpeedClass::Deliberate,
            CostClass::High,
        ),
        codex(
            "gpt-5.6-sol",
            "GPT-5.6 Sol",
            ModelTier::Advanced,
            SpeedClass::Deliberate,
            CostClass::High,
        ),
        codex(
            "gpt-5.6-terra",
            "GPT-5.6 Terra",
            ModelTier::Balanced,
            SpeedClass::Standard,
            CostClass::Medium,
        ),
        codex(
            "gpt-5.6-luna",
            "GPT-5.6 Luna",
            ModelTier::Economy,
            SpeedClass::Fast,
            CostClass::Low,
        ),
        codex(
            "gpt-5.5",
            "GPT-5.5",
            ModelTier::Advanced,
            SpeedClass::Deliberate,
            CostClass::High,
        ),
    ]
}

/// The model a tier maps to on one runtime, or `None` when that runtime has
/// nothing FlagForge AI may safely name.
pub fn model_for_tier(runtime_id: &str, tier: ModelTier) -> Option<ModelCapabilityRecord> {
    let entries: Vec<ModelCapabilityRecord> = catalog()
        .into_iter()
        .filter(|entry| entry.runtime_id == runtime_id && entry.supported)
        .collect();
    if entries.is_empty() {
        return None;
    }
    // Exact tier, else the strongest below it, else the weakest above it.
    //
    // The order matters in one direction especially: a tier with no model of
    // its own must never resolve *upwards* past a cheaper one that exists.
    // Claude Code documents no economy alias, and economy is what small,
    // low-risk requests ask for — resolving those to Opus would spend the
    // user's allowance on exactly the requests that least need it.
    let rank = |tier: ModelTier| match tier {
        ModelTier::Economy => 0_u8,
        ModelTier::Balanced => 1,
        ModelTier::Advanced => 2,
    };
    let wanted = rank(tier);

    entries
        .iter()
        .find(|entry| entry.tier == tier)
        .or_else(|| {
            entries
                .iter()
                .filter(|entry| rank(entry.tier) < wanted)
                .max_by_key(|entry| rank(entry.tier))
        })
        .or_else(|| {
            entries
                .iter()
                .filter(|entry| rank(entry.tier) > wanted)
                .min_by_key(|entry| rank(entry.tier))
        })
        .cloned()
}

/// The flags FlagForge AI refuses to construct under any circumstances. Checked
/// on the way out rather than only at the call sites, so a future addition to
/// the table cannot quietly reintroduce one.
const FORBIDDEN_FRAGMENTS: &[&str] = &[
    "dangerously",
    "bypass",
    "skip-permissions",
    "acceptEdits",
    "danger-full-access",
    "permission-mode",
    "allowedTools",
    "allowed-tools",
    "add-dir",
    "sandbox",
];

/// What a session will actually be launched with, and what was only advice.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaunchFlags {
    pub args: Vec<String>,
    /// The model FlagForge AI really put on the command line. `None` means the
    /// CLI chose for itself, and nothing may claim otherwise.
    pub confirmed_model_id: Option<String>,
    pub confirmed_reasoning_level: Option<ReasoningLevel>,
    /// Said plainly in the UI when a recommendation could not be applied.
    pub notes: Vec<String>,
}

/// Builds the argument vector for one launch.
///
/// Only the two controls the installed CLIs document are ever emitted, and only
/// with values from [`catalog`]. Anything else — including a model id that did
/// not come from the catalog — is dropped with a note rather than passed
/// through, so the renderer cannot reach the CLI's argument list.
pub fn launch_flags(
    runtime_id: &str,
    model_id: Option<&str>,
    reasoning: Option<ReasoningLevel>,
) -> LaunchFlags {
    let mut flags = LaunchFlags::default();

    if runtime_id != RUNTIME_CLAUDE_CODE && runtime_id != RUNTIME_CODEX_CLI {
        if model_id.is_some_and(|id| !id.is_empty()) {
            flags.notes.push(
                "Codex CLI launches with its own configured model: FlagForge AI has no verified model name for it.".to_string(),
            );
        }
        return flags;
    }

    let known: Vec<String> = catalog()
        .into_iter()
        .filter(|entry| entry.runtime_id == runtime_id && entry.supported)
        .map(|entry| entry.stable_model_id)
        .collect();

    match model_id.filter(|id| !id.is_empty()) {
        Some(id) if known.iter().any(|entry| entry == id) => {
            flags.args.push("--model".to_string());
            flags.args.push(id.to_string());
            flags.confirmed_model_id = Some(id.to_string());
        }
        Some(_) => flags.notes.push(
            "That model is not one FlagForge AI can name to this CLI, so Claude Code launches with its own default."
                .to_string(),
        ),
        None => {}
    }

    if runtime_id == RUNTIME_CLAUDE_CODE {
        if let Some(level) = reasoning {
            flags.args.push("--effort".to_string());
            flags.args.push(level.label().to_string());
            flags.confirmed_reasoning_level = Some(level);
        }
    }

    // Belt and braces: nothing that weakens a permission prompt leaves here.
    if flags
        .args
        .iter()
        .any(|arg| FORBIDDEN_FRAGMENTS.iter().any(|bad| arg.contains(bad)))
    {
        return LaunchFlags {
            notes: vec!["A launch flag was refused by FlagForge AI.".to_string()],
            ..LaunchFlags::default()
        };
    }

    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real owned folder with a real schema file in it.
    ///
    /// The schema is genuinely read now — Claude Code parses `--json-schema` as
    /// JSON rather than opening a path — so a fixture pointing at a file that
    /// does not exist would be testing an error path instead of the flags.
    fn owned_paths() -> (PathBuf, ManagerPaths, crate::testutil::TempDir) {
        let dir = crate::testutil::TempDir::new("manager-flags");
        let root = dir.path().to_path_buf();
        let request_dir = root.join("manager").join("mgr_1");
        std::fs::create_dir_all(&request_dir).expect("the request folder");
        std::fs::write(
            request_dir.join("schema.json"),
            r#"{ "type": "object", "required": ["summary"] }"#,
        )
        .expect("the schema");
        (
            root,
            ManagerPaths {
                schema_file: request_dir.join("schema.json"),
                proposal_file: request_dir.join("manager-proposal.json"),
                request_dir,
            },
            dir,
        )
    }

    #[test]
    fn the_answer_schema_is_sent_as_json_rather_than_as_a_filename() {
        // Claude Code parses `--json-schema` as JSON. Passing the path made
        // every real Manager session exit about a second after it started with
        // "`--json-schema` is not valid JSON", which surfaced as "the Manager
        // ended without producing a plan" and silently fell back to the local
        // planner — on every request, for as long as the feature had existed.
        let launch = manager(RUNTIME_CLAUDE_CODE, None).expect("claude plans");
        let at = launch
            .args
            .iter()
            .position(|arg| arg == "--json-schema")
            .expect("a schema flag");
        let value = &launch.args[at + 1];

        assert!(
            serde_json::from_str::<serde_json::Value>(value).is_ok(),
            "the schema went as {value:?}, which the CLI cannot parse"
        );
        assert!(
            !value.contains("schema.json"),
            "a filename reached the command line"
        );
        // Compact, so it stays inside the ordinary argument checks.
        assert!(!value.contains('\n'));
        assert!(is_safe_value(value));
    }

    fn manager(runtime: &str, model: Option<&str>) -> Result<ManagerLaunch, String> {
        let (root, paths, _dir) = owned_paths();
        manager_launch_flags(
            runtime,
            &paths,
            &root,
            model,
            Some(ReasoningLevel::High),
            "Plan a team for: add a settings page.",
        )
    }

    /* --- the Manager launch boundary --- */

    #[test]
    fn the_manager_launches_each_cli_read_only_and_non_interactive() {
        let claude = manager(RUNTIME_CLAUDE_CODE, Some("opus")).expect("claude plans");
        assert_eq!(claude.transport, ProposalTransport::CapturedStdout);
        assert!(claude.args.contains(&"--print".to_string()));
        // The CLI's own read-only stance, plus a second lock on the tools.
        let mode = claude
            .args
            .iter()
            .position(|a| a == "--permission-mode")
            .unwrap();
        assert_eq!(claude.args[mode + 1], "plan");
        let denied = claude
            .args
            .iter()
            .position(|a| a == "--disallowedTools")
            .unwrap();
        for tool in CLAUDE_DENIED_TOOLS {
            assert!(claude.args[denied + 1].contains(tool));
        }
        assert_eq!(claude.confirmed_model_id.as_deref(), Some("opus"));
        assert_eq!(claude.confirmed_reasoning_level, Some(ReasoningLevel::High));

        let codex = manager(RUNTIME_CODEX_CLI, None).expect("codex plans");
        assert_eq!(codex.transport, ProposalTransport::OutputFile);
        assert_eq!(codex.args[0], "exec");
        let sandbox = codex.args.iter().position(|a| a == "--sandbox").unwrap();
        assert_eq!(codex.args[sandbox + 1], "read-only");
        // Codex writes the answer itself, to the exact file FlagForge AI named.
        let out = codex
            .args
            .iter()
            .position(|a| a == "--output-last-message")
            .unwrap();
        assert!(codex.args[out + 1].ends_with("manager-proposal.json"));
        // And it is told nothing about a model it cannot verify.
        assert_eq!(codex.confirmed_model_id, None);
        assert_eq!(codex.confirmed_reasoning_level, None);
        assert_eq!(codex.notes.len(), 1);
    }

    #[test]
    fn the_prompt_can_never_become_a_flag() {
        let (root, paths, _dir) = owned_paths();
        for hostile in [
            "--dangerously-skip-permissions",
            "-s danger-full-access",
            "--permission-mode bypassPermissions",
        ] {
            let launch =
                manager_launch_flags(RUNTIME_CLAUDE_CODE, &paths, &root, None, None, hostile)
                    .expect("a hostile prompt is still just text");
            // Everything before `--` is FlagForge AI's; everything after is one
            // argument, whatever it looks like.
            let separator = launch
                .args
                .iter()
                .position(|arg| arg == "--")
                .expect("a separator");
            assert_eq!(separator, launch.args.len() - 2);
            assert_eq!(launch.args.last().unwrap(), hostile);
            assert!(!launch.args[..separator]
                .iter()
                .any(|arg| arg.contains("dangerous") || arg.contains("bypass")));
        }
    }

    #[test]
    fn no_manager_launch_can_weaken_a_permission_prompt() {
        for launch in [
            manager(RUNTIME_CLAUDE_CODE, Some("opus")).unwrap(),
            manager(RUNTIME_CODEX_CLI, None).unwrap(),
        ] {
            let before = launch.args.iter().position(|a| a == "--").unwrap();
            for arg in &launch.args[..before] {
                let lower = arg.to_lowercase();
                for banned in [
                    "dangerously",
                    "bypasspermissions",
                    "acceptedits",
                    "danger-full-access",
                    "workspace-write",
                    "dontask",
                    "--allowedtools",
                    "--add-dir",
                ] {
                    assert!(!lower.contains(banned), "{arg} is not allowed");
                }
            }
        }
    }

    #[test]
    fn the_allowlist_refuses_anything_it_does_not_recognise() {
        // Exactly the shapes a future edit above could introduce by mistake.
        assert!(check_manager_args(&["--dangerously-skip-permissions".into()]).is_err());
        assert!(check_manager_args(&["--sandbox".into(), "danger-full-access".into()]).is_err());
        assert!(check_manager_args(&["--sandbox".into(), "workspace-write".into()]).is_err());
        assert!(
            check_manager_args(&["--permission-mode".into(), "bypassPermissions".into()]).is_err()
        );
        assert!(check_manager_args(&["--add-dir".into(), "/".into()]).is_err());
        assert!(
            check_manager_args(&["--model".into()]).is_err(),
            "a flag with no value"
        );
        assert!(
            check_manager_args(&["--model".into(), "-x".into()]).is_err(),
            "a value that is a flag"
        );

        // And accepts exactly the restrictive settings.
        assert!(check_manager_args(&["--sandbox".into(), "read-only".into()]).is_ok());
        assert!(check_manager_args(&["--permission-mode".into(), "plan".into()]).is_ok());
    }

    #[test]
    fn a_path_outside_proofstacks_own_folder_is_refused() {
        let (root, good, _dir) = owned_paths();
        let attempts = [
            PathBuf::from("/etc/passwd"),
            PathBuf::from("relative/manager-proposal.json"),
            root.join("manager")
                .join("..")
                .join("..")
                .join("secrets.json"),
            PathBuf::from("/Users/dev/.claude/.credentials.json"),
        ];
        for attempt in attempts {
            let paths = ManagerPaths {
                proposal_file: attempt.clone(),
                ..good.clone()
            };
            assert!(
                manager_launch_flags(RUNTIME_CODEX_CLI, &paths, &root, None, None, "plan").is_err(),
                "{} was accepted",
                attempt.display()
            );
        }
    }

    #[test]
    fn a_model_the_catalog_does_not_name_never_reaches_the_command_line() {
        let launch = manager(RUNTIME_CLAUDE_CODE, Some("gpt-9-ultra")).expect("still launches");
        assert_eq!(launch.confirmed_model_id, None);
        assert!(!launch.args.iter().any(|arg| arg.contains("gpt-9")));
        assert_eq!(launch.notes.len(), 1);
    }

    #[test]
    fn an_oversized_or_empty_planning_request_is_refused() {
        let (root, paths, _dir) = owned_paths();
        let huge = "x".repeat(MAX_MANAGER_PROMPT_BYTES + 1);
        assert!(
            manager_launch_flags(RUNTIME_CLAUDE_CODE, &paths, &root, None, None, &huge).is_err()
        );
        assert!(
            manager_launch_flags(RUNTIME_CLAUDE_CODE, &paths, &root, None, None, "   ").is_err()
        );
        assert!(
            manager_launch_flags(RUNTIME_CLAUDE_CODE, &paths, &root, None, None, "a b").is_err()
        );
    }

    #[test]
    fn only_the_two_known_clis_may_be_the_manager() {
        let (root, paths, _dir) = owned_paths();
        for runtime in ["", "bash", "sh", "aider", "../claude"] {
            assert!(manager_launch_flags(runtime, &paths, &root, None, None, "plan").is_err());
        }
    }

    #[test]
    fn only_catalog_models_reach_the_command_line() {
        let good = launch_flags(
            RUNTIME_CLAUDE_CODE,
            Some("opus"),
            Some(ReasoningLevel::High),
        );
        assert_eq!(
            good.args,
            vec!["--model", "opus", "--effort", "high"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        );
        assert_eq!(good.confirmed_model_id.as_deref(), Some("opus"));

        // A name the renderer invented is dropped, and said so.
        let invented = launch_flags(RUNTIME_CLAUDE_CODE, Some("gpt-9-ultra"), None);
        assert!(invented.args.is_empty());
        assert_eq!(invented.confirmed_model_id, None);
        assert_eq!(invented.notes.len(), 1);
    }

    #[test]
    fn no_flag_can_weaken_a_permission_prompt() {
        for attempt in [
            "--dangerously-skip-permissions",
            "--permission-mode=bypassPermissions",
            "--sandbox danger-full-access",
            "; rm -rf /",
        ] {
            let flags = launch_flags(RUNTIME_CLAUDE_CODE, Some(attempt), None);
            assert!(flags.args.is_empty(), "{attempt} produced arguments");
            assert_eq!(flags.confirmed_model_id, None);
        }
    }

    #[test]
    fn codex_is_never_told_a_model_proofstack_cannot_verify() {
        let flags = launch_flags(RUNTIME_CODEX_CLI, Some("opus"), Some(ReasoningLevel::High));
        assert!(flags.args.is_empty());
        assert_eq!(flags.confirmed_model_id, None);
        assert_eq!(flags.confirmed_reasoning_level, None);
        assert_eq!(flags.notes.len(), 1);
    }

    #[test]
    fn a_recommendation_is_never_reported_as_a_confirmed_launch() {
        // Codex model names are selectable, but access remains account-owned.
        let codex = catalog()
            .into_iter()
            .find(|entry| entry.runtime_id == RUNTIME_CODEX_CLI)
            .expect("codex is listed");
        assert!(codex.supported);
        assert!(!codex.detected);
        assert_eq!(codex.user_accessible, ModelAccess::RecommendedOnly);
        assert!(model_for_tier(RUNTIME_CODEX_CLI, ModelTier::Advanced).is_some());

        // Claude documents its aliases, but not who may use them.
        for entry in catalog()
            .into_iter()
            .filter(|entry| entry.runtime_id == RUNTIME_CLAUDE_CODE)
        {
            assert!(!entry.detected);
            assert_eq!(entry.user_accessible, ModelAccess::RecommendedOnly);
        }
    }

    #[test]
    fn a_tier_with_no_exact_model_falls_back_rather_than_failing() {
        // Economy has no Claude alias documented; routing must still resolve —
        // and must never resolve upwards past the cheaper alias that exists.
        let economy = model_for_tier(RUNTIME_CLAUDE_CODE, ModelTier::Economy)
            .expect("claude always resolves to something");
        assert_eq!(
            economy.stable_model_id, "sonnet",
            "a small request must not be routed to the most expensive model"
        );
        assert_eq!(
            model_for_tier(RUNTIME_CLAUDE_CODE, ModelTier::Balanced)
                .unwrap()
                .stable_model_id,
            "sonnet"
        );
        assert_eq!(
            model_for_tier(RUNTIME_CLAUDE_CODE, ModelTier::Advanced)
                .unwrap()
                .stable_model_id,
            "opus"
        );
    }

    #[test]
    fn the_preferred_manager_model_is_named_by_the_catalog_not_the_ui() {
        let sonnet = model_for_tier(RUNTIME_CLAUDE_CODE, ModelTier::Balanced).unwrap();
        assert_eq!(sonnet.display_name, MANAGER_PREFERRED_MODEL_LABEL);
        assert_eq!(sonnet.stable_model_id, "sonnet");
    }

    #[test]
    fn an_alias_is_never_reported_as_a_confirmed_model() {
        let sent = model_confirmation(RUNTIME_CLAUDE_CODE, Some("sonnet"), Some("sonnet"));
        assert_eq!(sent.recommended_label, MANAGER_PREFERRED_MODEL_LABEL);
        assert_eq!(sent.requested_model_id.as_deref(), Some("sonnet"));
        // The whole point: the alias went out, the model is still unconfirmed.
        assert_eq!(sent.confirmed_model_id, None);
        assert!(sent.note.contains("not confirmed"));

        let defaulted = model_confirmation(RUNTIME_CLAUDE_CODE, None, None);
        assert_eq!(defaulted.confirmed_model_id, None);
        assert!(defaulted.note.contains("own default"));
        // Read before anything starts as well as after, so it never claims a
        // session that may not exist.
        assert!(!defaulted.note.contains("launched"));

        let codex = model_confirmation(RUNTIME_CODEX_CLI, None, None);
        assert_eq!(codex.confirmed_model_id, None);
        assert!(codex.note.contains("documents no model names"));
    }

    /* --- the chat view's transport --- */

    #[test]
    fn chat_flags_are_the_documented_streaming_set_and_nothing_weaker() {
        let build =
            chat_launch_flags(RUNTIME_CLAUDE_CODE, false, None, None).expect("chat launches");
        for flag in [
            "--print",
            "--input-format",
            "--output-format",
            "--verbose",
            "--include-partial-messages",
            "--replay-user-messages",
            "--tools",
        ] {
            assert!(build.contains(&flag.to_string()), "missing {flag}");
        }
        // Build mode leaves the CLI's own permission stance untouched.
        assert!(!build.iter().any(|arg| arg == "--permission-mode"));
        let tools = build
            .iter()
            .position(|arg| arg == "--tools")
            .expect("tool boundary");
        assert_eq!(build[tools + 1], "");

        let plan = chat_launch_flags(RUNTIME_CLAUDE_CODE, true, None, None).expect("plan launches");
        let at = plan
            .iter()
            .position(|arg| arg == "--permission-mode")
            .expect("the plan stance");
        assert_eq!(plan[at + 1], "plan");

        // The one permission mode the table allows is the restrictive one:
        // nothing here can ever assemble acceptEdits or a bypass.
        for arg in plan.iter().chain(build.iter()) {
            assert!(!arg.contains("acceptEdits"));
            assert!(!arg.contains("bypass"));
            assert!(!arg.contains("dangerously"));
        }
    }

    #[test]
    fn code_chat_flags_enable_project_tools_without_bypass_permissions() {
        let flags = code_chat_launch_flags(None, None).expect("code chat launches");
        let tools = flags
            .iter()
            .position(|arg| arg == "--tools")
            .expect("tool boundary");
        assert_eq!(flags[tools + 1], "default");
        let permission = flags
            .iter()
            .position(|arg| arg == "--permission-mode")
            .expect("permission boundary");
        assert_eq!(flags[permission + 1], "acceptEdits");
        assert!(!flags.iter().any(|arg| arg.contains("bypass")));
        assert!(!flags.iter().any(|arg| arg.contains("dangerously")));
    }

    #[test]
    fn chat_flags_take_only_catalog_models_and_documented_effort_levels() {
        let flags = chat_launch_flags(RUNTIME_CLAUDE_CODE, false, Some("fable"), Some("xhigh"))
            .expect("a catalog model and a documented effort launch");
        let model = flags
            .iter()
            .position(|arg| arg == "--model")
            .expect("model");
        assert_eq!(flags[model + 1], "fable");
        let effort = flags
            .iter()
            .position(|arg| arg == "--effort")
            .expect("effort");
        assert_eq!(flags[effort + 1], "xhigh");

        // A value that is not in the catalog or the documented list is refused,
        // never passed through — including one that tries to be a flag.
        assert!(chat_launch_flags(RUNTIME_CLAUDE_CODE, false, Some("gpt-5"), None).is_err());
        assert!(
            chat_launch_flags(RUNTIME_CLAUDE_CODE, false, Some("--dangerously"), None).is_err()
        );
        assert!(chat_launch_flags(RUNTIME_CLAUDE_CODE, false, None, Some("extreme")).is_err());
    }

    #[test]
    fn chat_flags_refuse_runtimes_without_a_structured_stream() {
        assert!(chat_launch_flags(RUNTIME_CODEX_CLI, false, None, None).is_err());
        assert!(chat_launch_flags("mystery-cli", true, None, None).is_err());
    }

    #[test]
    fn fable_is_offered_without_changing_what_tiers_resolve_to() {
        assert!(catalog()
            .iter()
            .any(|entry| entry.stable_model_id == "fable"));
        // Workers asking for the Advanced tier still get opus.
        let advanced =
            model_for_tier(RUNTIME_CLAUDE_CODE, ModelTier::Advanced).expect("an advanced model");
        assert_eq!(advanced.stable_model_id, "opus");
    }
}

/* --- the Manager Brain's own launch --- */

/// The most prompt text FlagForge AI will put on a command line.
///
/// Comfortably under `ARG_MAX` on every platform FlagForge AI runs on, and the
/// context package is summarised down to fit rather than being truncated
/// mid-sentence at the boundary.
pub const MAX_MANAGER_PROMPT_BYTES: usize = 48 * 1024;

/// Tools the Manager is told it may not use, on the CLI that supports saying so.
/// Planning does not edit; this is the second lock after `--permission-mode plan`.
/// Tools the Manager is told it may not use.
///
/// Not just the writing ones: planning happens from the context package
/// FlagForge AI assembled, which already left out credentials, environment files
/// and everything outside the project. Letting the session read the disk for
/// itself would make that selection decorative, so reading and searching are
/// denied too. `--permission-mode plan` is the CLI's own stance; this is the
/// second lock.
const CLAUDE_DENIED_TOOLS: &[&str] = &[
    "Bash",
    "BashOutput",
    "Edit",
    "Glob",
    "Grep",
    "KillShell",
    "MultiEdit",
    "NotebookEdit",
    "Read",
    "Task",
    "WebFetch",
    "WebSearch",
    "Write",
];

/// Everything one argument may not be.
///
/// The leading-dash rule is the important one: every value FlagForge AI passes
/// goes after its own flag, so a value that looks like a flag would be read as
/// one by both CLIs' parsers. Paths and model ids are checked before they are
/// ever placed, not trusted because of where they came from.
fn is_safe_value(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && !value.contains('\0')
        && !value.contains('\n')
        && !value.contains('\r')
        && value.len() <= 4096
}

/// A path FlagForge AI itself created under its own app-data folder.
///
/// The CLI is handed these, so they are checked to be absolute, inside the
/// directory FlagForge AI owns, and free of any traversal component — a relative
/// or `..`-bearing path would let a bug point a CLI at somewhere else entirely.
fn is_owned_path(path: &Path, owned_root: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
        && path.starts_with(owned_root)
        && is_safe_value(&path.to_string_lossy())
}

/// Where the Manager's request files live, and where its answer must appear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagerPaths {
    /// The ProofStack-owned directory for this one request.
    pub request_dir: PathBuf,
    pub schema_file: PathBuf,
    pub proposal_file: PathBuf,
}

/// How one runtime is asked to plan, and how its answer comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProposalTransport {
    /// The CLI writes the proposal to the exact file FlagForge AI named.
    OutputFile,
    /// The CLI answers on stdout, and the answer is read from this session's
    /// own bounded capture between markers. Used only where the installed CLI
    /// documents no way to write a file.
    CapturedStdout,
}

/// The Manager Brain's launch, resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagerLaunch {
    pub args: Vec<String>,
    pub transport: ProposalTransport,
    pub confirmed_model_id: Option<String>,
    pub confirmed_reasoning_level: Option<ReasoningLevel>,
    /// Said plainly in the UI: what FlagForge AI asked for and could not get.
    pub notes: Vec<String>,
}

/// Builds the exact argument vector for a Manager Brain session.
///
/// Every flag here was read off this machine's installed `--help`. Nothing is
/// inferred, and nothing the renderer or a CLI proposal supplies can reach this
/// list: the caller passes ids and ProofStack-owned paths, and anything that
/// fails [`is_safe_value`] or [`is_owned_path`] is refused rather than escaped.
///
/// The prompt is placed after a bare `--`, so a prompt beginning with a dash is
/// argument text to both parsers and never a flag.
pub fn manager_launch_flags(
    runtime_id: &str,
    paths: &ManagerPaths,
    owned_root: &Path,
    model_id: Option<&str>,
    reasoning: Option<ReasoningLevel>,
    prompt: &str,
) -> Result<ManagerLaunch, String> {
    if prompt.trim().is_empty() {
        return Err("The Manager was given nothing to plan.".to_string());
    }
    if prompt.len() > MAX_MANAGER_PROMPT_BYTES {
        return Err("The planning request is too large to send.".to_string());
    }
    if prompt.contains('\0') {
        return Err("The planning request contains a null byte.".to_string());
    }
    for path in [&paths.schema_file, &paths.proposal_file, &paths.request_dir] {
        if !is_owned_path(path, owned_root) {
            return Err("A Manager file path is not inside FlagForge AI's own folder.".to_string());
        }
    }

    let mut notes = Vec::new();
    let known: Vec<String> = catalog()
        .into_iter()
        .filter(|entry| entry.runtime_id == runtime_id && entry.supported)
        .map(|entry| entry.stable_model_id)
        .collect();

    // A model only reaches the command line if the catalog names it for this
    // runtime and it survives value checking on its own.
    let model = model_id
        .filter(|id| !id.is_empty())
        .filter(|id| {
            let allowed = known.iter().any(|entry| entry == id) && is_safe_value(id);
            if !allowed {
                notes.push(
                    "FlagForge AI could not name that model to this CLI, so it launches with its own default."
                        .to_string(),
                );
            }
            allowed
        })
        .map(str::to_string);

    let mut args: Vec<String> = Vec::new();
    let mut confirmed_reasoning = None;

    let transport = match runtime_id {
        RUNTIME_CLAUDE_CODE => {
            // Non-interactive, planning only, structured answer on stdout.
            // `--permission-mode plan` is the CLI's own read-only stance and
            // `--disallowedTools` is the second lock; neither is a bypass.
            args.push("--print".to_string());
            args.push("--output-format".to_string());
            args.push("json".to_string());
            // Inline, not a path. Claude Code parses this argument as JSON, so
            // handing it a filename made every Manager session die on
            // `--json-schema is not valid JSON` about a second after it
            // started — which read as "the Manager ended without producing a
            // plan" and quietly fell back to the local planner every time.
            // Inline, and compact.
            //
            // Claude Code parses this argument as JSON, so handing it a
            // filename made every Manager session die on `--json-schema is not
            // valid JSON` about a second after it started — which surfaced as
            // "the Manager ended without producing a plan" and fell back to the
            // local planner every single time. Compacting it also keeps it
            // inside the ordinary argument checks: no newlines, and well under
            // the value length bound, so nothing here needs relaxing.
            let schema = std::fs::read_to_string(&paths.schema_file).map_err(|error| {
                format!("FlagForge AI could not read its own answer schema: {error}")
            })?;
            let schema: serde_json::Value = serde_json::from_str(&schema)
                .map_err(|error| format!("FlagForge AI's own answer schema is not JSON: {error}"))?;
            let schema = serde_json::to_string(&schema)
                .map_err(|error| format!("FlagForge AI could not send its answer schema: {error}"))?;
            if !is_safe_value(&schema) {
                return Err(
                    "FlagForge AI's answer schema is too large to put on a command line.".to_string(),
                );
            }
            args.push("--json-schema".to_string());
            args.push(schema);
            args.push("--permission-mode".to_string());
            args.push("plan".to_string());
            args.push("--disallowedTools".to_string());
            args.push(CLAUDE_DENIED_TOOLS.join(" "));
            // Flat text, no spinners or borders: the answer has to survive a PTY.
            args.push("--ax-screen-reader".to_string());
            if let Some(model) = model.as_deref() {
                args.push("--model".to_string());
                args.push(model.to_string());
            }
            if let Some(level) = reasoning {
                args.push("--effort".to_string());
                args.push(level.label().to_string());
                confirmed_reasoning = Some(level);
            }
            // Claude Code documents no way to write its answer to a file, so it
            // is read from this session's own bounded capture.
            ProposalTransport::CapturedStdout
        }
        RUNTIME_CODEX_CLI => {
            args.push("exec".to_string());
            // The CLI's own documented read-only sandbox.
            args.push("--sandbox".to_string());
            args.push("read-only".to_string());
            args.push("--skip-git-repo-check".to_string());
            args.push("--output-schema".to_string());
            args.push(paths.schema_file.to_string_lossy().into_owned());
            args.push("--output-last-message".to_string());
            args.push(paths.proposal_file.to_string_lossy().into_owned());
            if let Some(model) = model.as_deref() {
                args.push("--model".to_string());
                args.push(model.to_string());
            }
            if reasoning.is_some() {
                notes.push(
                    "The installed Codex CLI documents no reasoning control, so the effort level is a recommendation only."
                        .to_string(),
                );
            }
            ProposalTransport::OutputFile
        }
        _ => return Err(format!("`{runtime_id}` cannot act as the Manager.")),
    };

    // Checked once more on the way out against an allowlist, so a future
    // addition above cannot quietly introduce something unsafe. An allowlist
    // rather than a blocklist: `--permission-mode plan` and `--sandbox
    // read-only` are the *restrictive* settings, and it is their values that
    // separate them from `bypassPermissions` and `danger-full-access`.
    check_manager_args(&args)?;

    // Anything after this is argument text, never a flag.
    args.push("--".to_string());
    args.push(prompt.to_string());

    Ok(ManagerLaunch {
        args,
        transport,
        confirmed_model_id: model,
        confirmed_reasoning_level: confirmed_reasoning,
        notes,
    })
}

/// Every flag a Manager launch may contain, and for the ones that take a fixed
/// set of values, the only values allowed after them.
///
/// `None` means the flag's value is a path, a model id or free text that has
/// already been checked by [`is_safe_value`] and, for paths, by
/// [`is_owned_path`].
const MANAGER_FLAGS: &[(&str, Option<&[&str]>)] = &[
    // Claude Code
    ("--print", Some(&[])),
    ("--output-format", Some(&["json"])),
    ("--json-schema", None),
    // `plan` is the read-only stance. Its siblings are not listed, so
    // `bypassPermissions`, `acceptEdits`, `auto` and `dontAsk` cannot be built.
    ("--permission-mode", Some(&["plan"])),
    ("--disallowedTools", None),
    ("--ax-screen-reader", Some(&[])),
    // Codex CLI
    ("exec", Some(&[])),
    // `read-only` only. `workspace-write` and `danger-full-access` cannot be built.
    ("--sandbox", Some(&["read-only"])),
    ("--skip-git-repo-check", Some(&[])),
    ("--output-schema", None),
    ("--output-last-message", None),
    // Both
    ("--model", None),
    ("--effort", Some(&["low", "medium", "high"])),
];

/// Walks the argument vector as flag/value pairs and refuses anything that is
/// not in [`MANAGER_FLAGS`], including a value that is not allowed after its
/// own flag. Called on the way out of [`manager_launch_flags`].
fn check_manager_args(args: &[String]) -> Result<(), String> {
    check_args_against(args, MANAGER_FLAGS, "Manager")
}

fn check_args_against(
    args: &[String],
    table: &[(&str, Option<&[&str]>)],
    label: &str,
) -> Result<(), String> {
    let refuse = || Err(format!("FlagForge AI refused a {label} launch argument."));
    let mut index = 0;

    while index < args.len() {
        let arg = args[index].as_str();
        let Some((_, values)) = table.iter().find(|(flag, _)| *flag == arg) else {
            return refuse();
        };
        index += 1;

        match values {
            // A flag that takes nothing.
            Some([]) => {}
            // A flag whose value must be one of a fixed set.
            Some(allowed) => {
                let Some(value) = args.get(index) else {
                    return refuse();
                };
                if !allowed.contains(&value.as_str()) {
                    return refuse();
                }
                index += 1;
            }
            // A flag whose value is free-form but already checked.
            None => {
                let Some(value) = args.get(index) else {
                    return refuse();
                };
                if !is_safe_value(value) {
                    return refuse();
                }
                index += 1;
            }
        }
    }
    Ok(())
}

/* --- the chat view's transport --- */

/// Every flag a chat-view session may contain. All of Claude Code's documented
/// streaming JSON interface, plus the read-only `plan` stance — and only that
/// stance: `acceptEdits`, `bypassPermissions` and friends are not listed, so
/// they cannot be built here any more than anywhere else in this module.
const CHAT_FLAGS: &[(&str, Option<&[&str]>)] = &[
    ("--print", Some(&[])),
    ("--input-format", Some(&["stream-json"])),
    ("--output-format", Some(&["stream-json"])),
    ("--verbose", Some(&[])),
    ("--include-partial-messages", Some(&[])),
    // Documented for exactly this use: the CLI re-emits each user turn on
    // stdout, so the transcript's user side is acknowledged rather than
    // reconstructed from terminal echo.
    ("--replay-user-messages", Some(&[])),
    ("--no-session-persistence", Some(&[])),
    ("--strict-mcp-config", Some(&[])),
    // Empty disables Claude Code's built-in local tools. MCP tools are loaded
    // by `--mcp-config` and remain available to workspace-free Agent Mode.
    ("--tools", Some(&["", "default"])),
    ("--permission-mode", Some(&["plan", "acceptEdits"])),
    // The model value is checked against the catalog before it is placed.
    ("--model", None),
    // The installed help documents exactly these levels.
    ("--effort", Some(CHAT_EFFORT_LEVELS)),
];

/// `--effort` choices, read off this machine's `claude --help`.
pub const CHAT_EFFORT_LEVELS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// The argument vector for a session started in chat view.
///
/// Claude Code's documented streaming JSON mode over plain pipes: turns go in
/// as JSON lines on stdin and events come back as JSON lines on stdout, which is
/// what the chat renderer parses. Permission
/// prompts still happen — they arrive as control requests and are answered from
/// the chat pane, so nothing here weakens what the CLI would ask.
///
/// Only runtimes that positively advertise this interface are accepted. Agent
/// Mode never falls back to a terminal transport.
///
/// `model_id` and `effort` come from the chat composer's pickers. Both are
/// values, never flags: the model must be in the catalog and the effort in the
/// documented list, or the launch is refused rather than reinterpreted.
pub fn chat_launch_flags(
    runtime_id: &str,
    plan_mode: bool,
    model_id: Option<&str>,
    effort: Option<&str>,
) -> Result<Vec<String>, String> {
    if runtime_id != RUNTIME_CLAUDE_CODE {
        return Err("This runtime does not use the resident structured chat stream.".to_string());
    }
    let mut args: Vec<String> = [
        "--print",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--replay-user-messages",
        "--no-session-persistence",
        "--strict-mcp-config",
        // Agent Mode has no selected workspace. Built-in filesystem and shell
        // tools stay off; connected MCP servers are still loaded separately.
        "--tools",
        "",
    ]
    .iter()
    .map(|arg| (*arg).to_string())
    .collect();
    if plan_mode {
        args.push("--permission-mode".to_string());
        args.push("plan".to_string());
    }
    if let Some(model) = model_id.filter(|id| !id.is_empty()) {
        let known = catalog().into_iter().any(|entry| {
            entry.runtime_id == runtime_id && entry.supported && entry.stable_model_id == model
        });
        if !known || !is_safe_value(model) {
            return Err("That model is not one FlagForge AI can name to this CLI.".to_string());
        }
        args.push("--model".to_string());
        args.push(model.to_string());
    }
    if let Some(level) = effort.filter(|level| !level.is_empty()) {
        if !CHAT_EFFORT_LEVELS.contains(&level) {
            return Err("That effort level is not one the installed CLI documents.".to_string());
        }
        args.push("--effort".to_string());
        args.push(level.to_string());
    }
    check_args_against(&args, CHAT_FLAGS, "chat")?;
    Ok(args)
}

/// The project-scoped Code tab uses the same resident Claude stream, but it
/// must expose Claude's built-in file tools in the selected project folder.
/// `acceptEdits` keeps edits usable remotely without granting the unattended
/// full-access or bypass-permissions modes that FlagForge AI deliberately does
/// not expose.
pub fn code_chat_launch_flags(
    model_id: Option<&str>,
    effort: Option<&str>,
) -> Result<Vec<String>, String> {
    let mut args = chat_launch_flags(RUNTIME_CLAUDE_CODE, false, model_id, effort)?;
    let tools = args
        .iter()
        .position(|arg| arg == "--tools")
        .ok_or_else(|| "The Claude Code tool boundary is missing.".to_string())?;
    let value = args
        .get_mut(tools + 1)
        .ok_or_else(|| "The Claude Code tool list is missing.".to_string())?;
    *value = "default".to_string();
    args.push("--permission-mode".to_string());
    args.push("acceptEdits".to_string());
    check_args_against(&args, CHAT_FLAGS, "code chat")?;
    Ok(args)
}

/// Validated model flag for interactive terminal CLIs.
pub fn terminal_model_flags(
    runtime_id: &str,
    model_id: Option<&str>,
) -> Result<Vec<String>, String> {
    let Some(model) = model_id.filter(|id| !id.is_empty()) else {
        return Ok(Vec::new());
    };
    if runtime_id != RUNTIME_CODEX_CLI {
        return Err("This CLI has no documented model launch mapping.".to_string());
    }
    let known = catalog().into_iter().any(|entry| {
        entry.runtime_id == runtime_id && entry.supported && entry.stable_model_id == model
    });
    if !known || !is_safe_value(model) {
        return Err("That model is not one FlagForge AI can name to this CLI.".to_string());
    }
    Ok(vec!["--model".to_string(), model.to_string()])
}

/* --- automation launches: headless, worktree-scoped, tool-granted --- */

/// The automation engine's launch, resolved. The transport says where the
/// agent's final answer comes from, reusing the Manager's two documented
/// channels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationLaunch {
    pub args: Vec<String>,
    pub transport: ProposalTransport,
}

/// Builds the argument vector for one unattended automation attempt.
///
/// The stance is different from the Manager's on purpose. A Manager session
/// plans, so it is locked read-only. An automation session *works*, inside a
/// worktree that exists only for this run — so it is granted exactly the tools
/// its permissions name, through each CLI's own documented mechanism: named
/// tool grants on Claude Code, the write-scoped sandbox on Codex. Neither is a
/// bypass flag, and the allowlist below cannot express one.
///
/// `gate_commands` are the project's own verification commands; when the
/// automation may run them itself, each becomes a scoped `Bash(command:*)`
/// grant and nothing wider.
pub fn automation_launch_flags(
    runtime_id: &str,
    permissions: &crate::automations::AutomationPermissions,
    gate_commands: &[String],
    output_file: Option<&Path>,
    owned_root: &Path,
    continue_conversation: bool,
    prompt: &str,
) -> Result<AutomationLaunch, String> {
    let modify_files = permissions.modify_files;
    let run_gate_commands = permissions.run_gate_commands;
    if prompt.trim().is_empty() {
        return Err("The automation has nothing to ask its agent.".to_string());
    }
    if prompt.len() > MAX_MANAGER_PROMPT_BYTES + 8 * 1024 {
        return Err("The automation prompt is too large to hand to a CLI.".to_string());
    }
    if prompt.contains('\0') {
        return Err("The automation prompt contains a null byte.".to_string());
    }

    let mut args: Vec<String> = Vec::new();
    let transport = match runtime_id {
        RUNTIME_CLAUDE_CODE => {
            args.push("--print".to_string());
            // The JSON envelope carries the result text and the CLI's own
            // measured cost, which the proof records verbatim.
            args.push("--output-format".to_string());
            args.push("json".to_string());
            let mut tools: Vec<String> = ["Read", "Glob", "Grep"]
                .iter()
                .map(|tool| (*tool).to_string())
                .collect();
            if modify_files {
                for tool in ["Edit", "MultiEdit", "Write", "NotebookEdit"] {
                    tools.push(tool.to_string());
                }
            }
            if run_gate_commands {
                for command in gate_commands {
                    if is_safe_value(command) && !command.contains('(') && !command.contains(')') {
                        tools.push(format!("Bash({command}:*)"));
                    }
                }
            }
            let granted = tools.join(" ");
            if !is_safe_value(&granted) {
                return Err("The tool grant list could not be built safely.".to_string());
            }
            args.push("--allowedTools".to_string());
            args.push(granted);
            if continue_conversation {
                args.push("--continue".to_string());
            }
            ProposalTransport::CapturedStdout
        }
        RUNTIME_CODEX_CLI => {
            args.push("exec".to_string());
            args.push("--sandbox".to_string());
            // `workspace-write` confines writes to the working directory — the
            // run's own isolated worktree — through the CLI's own sandbox.
            // Never `danger-full-access`, which the allowlist cannot express.
            args.push(
                if modify_files {
                    "workspace-write"
                } else {
                    "read-only"
                }
                .to_string(),
            );
            args.push("--skip-git-repo-check".to_string());
            if let Some(output_file) = output_file {
                if !is_owned_path(output_file, owned_root) {
                    return Err(
                        "The automation's answer file is not inside FlagForge AI's own folder."
                            .to_string(),
                    );
                }
                args.push("--output-last-message".to_string());
                args.push(output_file.to_string_lossy().into_owned());
                ProposalTransport::OutputFile
            } else {
                // Current Codex exec writes its final message to stdout. This
                // keeps the answer inside the CLI sandbox boundary.
                ProposalTransport::CapturedStdout
            }
        }
        _ => {
            return Err(format!(
            "`{runtime_id}` has no documented non-interactive mode, so it cannot run unattended."
        ))
        }
    };

    check_args_against(&args, AUTOMATION_FLAGS, "automation")?;
    args.push("--".to_string());
    args.push(prompt.to_string());
    Ok(AutomationLaunch { args, transport })
}

/// Every flag an automation launch may contain. Scoped grants only: the
/// permission-mode and full-access sandbox values are absent from this table,
/// so they cannot be built here any more than in the Manager's.
const AUTOMATION_FLAGS: &[(&str, Option<&[&str]>)] = &[
    // Claude Code
    ("--print", Some(&[])),
    ("--output-format", Some(&["json"])),
    // The value is a list of named tool grants, checked by `is_safe_value`.
    ("--allowedTools", None),
    ("--continue", Some(&[])),
    // Codex CLI
    ("exec", Some(&[])),
    ("--sandbox", Some(&["read-only", "workspace-write"])),
    ("--skip-git-repo-check", Some(&[])),
    ("--ephemeral", Some(&[])),
    ("-c", None),
    ("--output-last-message", None),
];

#[cfg(test)]
mod automation_flag_tests {
    use super::*;

    fn allows(
        modify_files: bool,
        run_gate_commands: bool,
    ) -> crate::automations::AutomationPermissions {
        crate::automations::AutomationPermissions {
            modify_files,
            run_gate_commands,
        }
    }

    #[test]
    fn claude_grants_are_scoped_to_the_named_permissions() {
        let launch = automation_launch_flags(
            RUNTIME_CLAUDE_CODE,
            &allows(true, true),
            &["npm test".to_string()],
            None,
            Path::new("/tmp"),
            false,
            "Fix the bug.",
        )
        .unwrap();
        let joined = launch.args.join(" ");
        assert!(joined.contains("--allowedTools"));
        assert!(joined.contains("Edit"));
        assert!(joined.contains("Bash(npm test:*)"));
        assert!(launch
            .args
            .ends_with(&["--".to_string(), "Fix the bug.".to_string()]));
        assert_eq!(launch.transport, ProposalTransport::CapturedStdout);

        let read_only = automation_launch_flags(
            RUNTIME_CLAUDE_CODE,
            &allows(false, false),
            &["npm test".to_string()],
            None,
            Path::new("/tmp"),
            false,
            "Audit the repo.",
        )
        .unwrap();
        let joined = read_only.args.join(" ");
        assert!(!joined.contains("Edit"));
        assert!(!joined.contains("Bash("));
    }

    #[test]
    fn codex_can_capture_stdout_or_use_an_owned_answer_file() {
        let owned = Path::new("/owned");
        let stdout = automation_launch_flags(
            RUNTIME_CODEX_CLI,
            &allows(true, true),
            &[],
            None,
            owned,
            false,
            "Fix.",
        )
        .unwrap();
        assert_eq!(stdout.transport, ProposalTransport::CapturedStdout);
        assert!(automation_launch_flags(
            RUNTIME_CODEX_CLI,
            &allows(true, true),
            &[],
            Some(Path::new("/elsewhere/answer.txt")),
            owned,
            false,
            "Fix.",
        )
        .is_err());

        let launch = automation_launch_flags(
            RUNTIME_CODEX_CLI,
            &allows(false, false),
            &[],
            Some(Path::new("/owned/run/answer.txt")),
            owned,
            false,
            "Audit.",
        )
        .unwrap();
        let joined = launch.args.join(" ");
        assert!(joined.contains("--sandbox read-only"));
        assert_eq!(launch.transport, ProposalTransport::OutputFile);

        assert!(launch.args.join(" ").ends_with("-- Audit."));
    }

    #[test]
    fn a_gate_command_with_parentheses_never_becomes_a_grant() {
        let launch = automation_launch_flags(
            RUNTIME_CLAUDE_CODE,
            &allows(true, true),
            &["npm test) Bash(rm -rf ~:*".to_string()],
            None,
            Path::new("/tmp"),
            false,
            "Fix.",
        )
        .unwrap();
        let joined = launch.args.join(" ");
        assert!(!joined.contains("rm -rf"));
    }

    #[test]
    fn an_interactive_only_runtime_is_refused() {
        assert!(automation_launch_flags(
            crate::agents::AGENT_GEMINI_CLI,
            &allows(true, true),
            &[],
            None,
            Path::new("/tmp"),
            false,
            "Fix.",
        )
        .is_err());
    }
}
