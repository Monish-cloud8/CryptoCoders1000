//! Agent manifests and the one adapter system every runtime goes through.
//!
//! This module is the single place that knows *what an agent is*. Detection
//! (`runtime.rs`) and process management (`session.rs`) read from here; neither
//! carries a per-agent branch any more, and adding another agent means
//! adding one [`AgentManifest`] and — only if the CLI genuinely differs — one
//! adapter.
//!
//! The honesty rules that shape it:
//!
//! * A manifest states only what was **documented by the vendor** or verified
//!   against a real install. An agent whose executable name could not be
//!   confirmed carries [`InvocationConfidence::Unverified`] and, where the name
//!   is unknown entirely, no candidate at all. FlagForge AI then reports it as
//!   unverified and offers to be told the executable rather than guessing one.
//! * A capability flag describes what **FlagForge AI actually does** with that
//!   agent, not what the vendor advertises. `structured_output` is true only
//!   when the Agent surface parses the CLI's documented JSON stream.
//! * No install command, API endpoint or model name is invented here. An agent
//!   with no documented sign-in probe is never asked one: guessing a subcommand
//!   on somebody's binary is exactly the pretending this module exists to avoid.
//! * Nothing in this module executes anything. It resolves paths and builds
//!   argument vectors; `runtime.rs` and `session.rs` are still the only two
//!   modules that start a process.

use crate::runtime::{CommandOutput, DENIED_LAUNCH_FLAGS};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

/// How an agent's process is obtained.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AgentKind {
    /// A vendored coding-agent CLI, resolved by name.
    Cli,
    /// Entirely user-configured: the executable, the arguments and the
    /// environment variable *names* all come from the user.
    Custom,
    /// The user's own login shell, run as a plain terminal.
    Shell,
}

/// What FlagForge AI will actually do with an agent.
///
/// Every flag is a promise this app can keep, not a feature list copied from a
/// vendor page. A flag is false when FlagForge AI does not exercise it, even if
/// the CLI supports it — an unfulfilled promise on this screen is worse than a
/// missing badge.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentCapabilities {
    /// Runs in FlagForge AI's interactive PTY panes.
    pub interactive_pty: bool,
    /// Has a documented non-interactive mode FlagForge AI drives.
    pub headless: bool,
    /// Emits a stream FlagForge AI parses into structured chat events.
    pub structured_output: bool,
    /// FlagForge AI can resume one of its earlier sessions.
    pub session_resume: bool,
    /// FlagForge AI can name a model from its catalog on the command line.
    pub model_selection: bool,
    /// FlagForge AI configures MCP servers for it.
    pub mcp: bool,
    /// FlagForge AI renders and answers its approval prompts.
    pub approval_handling: bool,
    /// FlagForge AI reads token or cost usage back out of it.
    pub usage_reporting: bool,
}

impl AgentCapabilities {
    /// The floor: it runs in a terminal pane and nothing more is claimed.
    pub const fn terminal_only() -> Self {
        Self {
            interactive_pty: true,
            headless: false,
            structured_output: false,
            session_resume: false,
            model_selection: false,
            mcp: false,
            approval_handling: false,
            usage_reporting: false,
        }
    }

    /// Nothing is claimed at all. Used where even the executable is unknown.
    const fn none() -> Self {
        Self {
            interactive_pty: false,
            headless: false,
            structured_output: false,
            session_resume: false,
            model_selection: false,
            mcp: false,
            approval_handling: false,
            usage_reporting: false,
        }
    }
}

/// How an agent proves who it is. FlagForge AI never performs any of these — it
/// reports which one applies so the user knows where their credentials live.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AuthenticationMethod {
    /// The CLI holds its own subscription or OAuth login under `HOME`.
    /// FlagForge AI never reads, copies or forwards it.
    CliManaged,
    /// Whatever the user's own shell already provides, by variable *name*.
    /// Only a custom agent may use this, and only names are ever stored.
    Environment,
    /// A plain shell authenticates nothing.
    NotApplicable,
    /// Could not be confirmed for this agent.
    Unknown,
}

/// What FlagForge AI can read back out of an agent.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum OutputFormat {
    /// Raw terminal bytes, rendered by the pane's emulator.
    Terminal,
    /// Newline-delimited JSON that `chatEvents` parses into chat events.
    StreamJson,
}

/// How sure FlagForge AI is that it is invoking the right thing.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InvocationConfidence {
    /// The executable name is documented by its vendor, and for Claude Code and
    /// Codex it is additionally exercised against real installs by this crate's
    /// own tests.
    Documented,
    /// FlagForge AI could not confirm the executable name or how it is invoked.
    /// Nothing is claimed about it and the user is asked to supply the command.
    Unverified,
}

/// How a provider exposes Agent Skills to a process FlagForge AI controls.
///
/// This is deliberately narrower than a provider's marketing feature list:
/// the directory must be documented before it can be used as a native target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillAdapterKind {
    NativeDirectory,
    #[allow(dead_code)]
    NativeCommandFile,
    ProofStackPrompt,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillPathScope {
    Project,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillReloadBehavior {
    Automatic,
    ExplicitCommand,
    SessionRestart,
    Unsupported,
}

/// The syntax FlagForge AI may use when a provider documents a direct skill
/// invocation. A tool-only provider is never sent a guessed slash command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillInvocationSyntax {
    Slash,
    Dollar,
    SkillColon,
    Tool,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillPath {
    pub scope: SkillPathScope,
    pub relative: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillEvidence {
    pub documentation_url: &'static str,
    pub checked_at: &'static str,
    pub format: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentSkillAdapter {
    pub kind: SkillAdapterKind,
    pub verified_paths: &'static [SkillPath],
    pub supports_arguments: bool,
    pub reload: SkillReloadBehavior,
    pub invocation: SkillInvocationSyntax,
    pub evidence: SkillEvidence,
}

/// A documented, side-effect-free command that reports sign-in state.
///
/// Only the arguments live here. How the answer is read is the adapter's job —
/// putting a format tag beside them would mean two places to keep in step, and
/// the adapter is already the thing that knows.
#[derive(Debug, Clone, Copy)]
pub struct AuthProbe {
    pub args: &'static [&'static str],
}

/// What a sign-in probe concluded. Never carries text a CLI printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthReading {
    pub signed_in: Option<bool>,
    /// One of a fixed set of labels, never passed through from the CLI.
    pub method_summary: Option<String>,
    pub warnings: Vec<String>,
    /// True when the probe ran but its answer could not be read.
    pub check_failed: bool,
}

impl AuthReading {
    fn signed_in(method: Option<String>) -> Self {
        Self {
            signed_in: Some(true),
            method_summary: method,
            warnings: Vec::new(),
            check_failed: false,
        }
    }

    fn signed_out() -> Self {
        Self {
            signed_in: Some(false),
            method_summary: None,
            warnings: Vec::new(),
            check_failed: false,
        }
    }

    fn unreadable(warning: &str) -> Self {
        Self {
            signed_in: None,
            method_summary: None,
            warnings: vec![warning.to_string()],
            check_failed: true,
        }
    }

    fn unknown(warning: &str) -> Self {
        Self {
            signed_in: None,
            method_summary: None,
            warnings: vec![warning.to_string()],
            check_failed: false,
        }
    }

    /// No probe exists, so nothing is claimed either way.
    pub fn not_probed() -> Self {
        Self {
            signed_in: None,
            method_summary: None,
            warnings: Vec::new(),
            check_failed: false,
        }
    }
}

/// The documented environment variables that point one CLI at a third-party
/// Anthropic-compatible gateway instead of its vendor's own API and login.
/// Names only, and only names the vendor documents — FlagForge AI invents none.
#[derive(Debug, Clone, Copy)]
pub struct GatewayEnv {
    pub base_url_var: &'static str,
    pub auth_token_var: &'static str,
    pub model_var: &'static str,
}

/// Everything FlagForge AI knows about one agent, fixed at compile time.
///
/// The renderer never supplies any of this. A user override may replace the
/// executable and add arguments, and that override is validated in Rust before
/// it is stored — see [`validate_override`].
pub struct AgentManifest {
    pub id: &'static str,
    pub display_name: &'static str,
    /// A key the renderer maps to a glyph. Never a URL, never a file path.
    pub icon_key: &'static str,
    pub kind: AgentKind,
    /// Executable names to look for, most specific first. Empty when the name
    /// could not be confirmed at all — the user supplies it instead.
    pub executables: &'static [&'static str],
    /// The arguments an interactive launch uses. Empty means "the bare
    /// executable is the official interface", which is true of every CLI here.
    pub launch_args: &'static [&'static str],
    /// The vendor's own flag for starting without permission prompts. This is
    /// the CLI's fully autonomous mode, and it is passed unless the user chooses Ask — see
    /// [`set_auto_permissions`].
    ///
    /// Empty only when no launch-time equivalent exists.
    pub auto_args: &'static [&'static str],
    /// The documented environment variables by which this CLI is pointed at a
    /// third-party Anthropic-compatible gateway. `None` for every agent whose
    /// vendor documents no such variables — the gateway opt-in stays off for
    /// it, and FlagForge AI invents no variable names.
    pub gateway_env: Option<GatewayEnv>,
    pub version_args: &'static [&'static str],
    /// Only ever a command the vendor documents for reporting sign-in state.
    pub auth_probe: Option<AuthProbe>,
    pub authentication_method: AuthenticationMethod,
    pub output_formats: &'static [OutputFormat],
    pub capabilities: AgentCapabilities,
    pub confidence: InvocationConfidence,
    /// The official command the user runs themselves. FlagForge AI shows it and
    /// never runs it. `None` when no sign-in command is documented.
    pub login_command: Option<&'static str>,
    pub documentation_url: &'static str,
    /// Why this agent is unverified, in the user's words. Shown verbatim.
    pub note: Option<&'static str>,
    /// The documented skill contract used by the read-only registry and the
    /// explicit reconciliation action. It never causes discovery to write.
    pub skill_adapter: AgentSkillAdapter,
}

pub const AGENT_CLAUDE_CODE: &str = "claude-code";
pub const AGENT_CODEX_CLI: &str = "codex-cli";
pub const AGENT_GEMINI_CLI: &str = "gemini-cli";
pub const AGENT_OPENCODE: &str = "opencode";
pub const AGENT_CURSOR_CLI: &str = "cursor-cli";
pub const AGENT_KIMI_CLI: &str = "kimi-cli";
pub const AGENT_GROK_BUILD: &str = "grok-build";
pub const AGENT_ANTIGRAVITY: &str = "antigravity";
pub const AGENT_FACTORY_DROID: &str = "factory-droid";
pub const AGENT_COPILOT_CLI: &str = "copilot-cli";
pub const AGENT_QWEN_CODE: &str = "qwen-code";
pub const AGENT_WINDSURF: &str = "windsurf";
pub const AGENT_AMAZON_Q: &str = "amazon-q";
pub const AGENT_AIDER: &str = "aider";
pub const AGENT_CRUSH: &str = "crush";
pub const AGENT_AMP: &str = "amp";
pub const AGENT_GOOSE: &str = "goose";
pub const AGENT_CUSTOM: &str = "custom-cli";
pub const AGENT_TERMINAL: &str = "terminal";

const SKILLS_CHECKED_AT: &str = "2026-09-04";

const CLAUDE_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".claude/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".claude/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agents/skills",
    },
];
const CODEX_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agents/skills",
    },
];
const GEMINI_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".gemini/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".gemini/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agents/skills",
    },
];
const OPENCODE_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".opencode/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".claude/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".config/opencode/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".claude/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agents/skills",
    },
];
const CURSOR_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".cursor/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".cursor/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agents/skills",
    },
];
const KIMI_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".kimi/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".claude/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".codex/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".kimi/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".claude/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".codex/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".config/agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agents/skills",
    },
];
const GROK_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".grok/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".grok/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agents/skills",
    },
];
const FACTORY_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".factory/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agent/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".factory/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agent/skills",
    },
];
const COPILOT_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".github/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".claude/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".copilot/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agents/skills",
    },
];
const QWEN_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".qwen/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".qwen/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agents/skills",
    },
];
const CRUSH_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".crush/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".claude/skills",
    },
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".cursor/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".config/agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".config/crush/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".claude/skills",
    },
];
const AMP_SKILL_PATHS: &[SkillPath] = &[
    SkillPath {
        scope: SkillPathScope::Project,
        relative: ".agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".config/agents/skills",
    },
    SkillPath {
        scope: SkillPathScope::User,
        relative: ".claude/skills",
    },
];

const CLAUDE_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: CLAUDE_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::Automatic,
    invocation: SkillInvocationSyntax::Slash,
    evidence: SkillEvidence {
        documentation_url: "https://code.claude.com/docs/en/slash-commands",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const CODEX_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: CODEX_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::SessionRestart,
    invocation: SkillInvocationSyntax::Dollar,
    evidence: SkillEvidence {
        documentation_url: "https://developers.openai.com/codex/skills",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const GEMINI_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: GEMINI_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::ExplicitCommand,
    invocation: SkillInvocationSyntax::Tool,
    evidence: SkillEvidence {
        documentation_url:
            "https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/using-agent-skills.md",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const OPENCODE_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: OPENCODE_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::ExplicitCommand,
    invocation: SkillInvocationSyntax::Tool,
    evidence: SkillEvidence {
        documentation_url: "https://opencode.ai/docs/skills",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const CURSOR_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: CURSOR_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::Automatic,
    invocation: SkillInvocationSyntax::Slash,
    evidence: SkillEvidence {
        documentation_url: "https://www.cursor.com/docs/context/skills",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const KIMI_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: KIMI_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::Automatic,
    invocation: SkillInvocationSyntax::SkillColon,
    evidence: SkillEvidence {
        documentation_url:
            "https://github.com/MoonshotAI/kimi-cli/blob/main/docs/en/customization/skills.md",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const GROK_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: GROK_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::Automatic,
    invocation: SkillInvocationSyntax::Slash,
    evidence: SkillEvidence {
        documentation_url: "https://docs.x.ai/build/features/skills-plugins-marketplaces",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const FACTORY_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: FACTORY_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::ExplicitCommand,
    invocation: SkillInvocationSyntax::Slash,
    evidence: SkillEvidence {
        documentation_url: "https://docs.factory.ai/harness/skills",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const COPILOT_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: COPILOT_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::ExplicitCommand,
    invocation: SkillInvocationSyntax::Slash,
    evidence: SkillEvidence {
        documentation_url: "https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const QWEN_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: QWEN_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::ExplicitCommand,
    invocation: SkillInvocationSyntax::Tool,
    evidence: SkillEvidence {
        documentation_url:
            "https://github.com/QwenLM/qwen-code/blob/main/docs/users/features/skills.md",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const CRUSH_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: CRUSH_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::Automatic,
    invocation: SkillInvocationSyntax::Tool,
    evidence: SkillEvidence {
        documentation_url: "https://github.com/charmbracelet/crush/blob/main/README.md",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const AMP_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::NativeDirectory,
    verified_paths: AMP_SKILL_PATHS,
    supports_arguments: true,
    reload: SkillReloadBehavior::ExplicitCommand,
    invocation: SkillInvocationSyntax::Tool,
    evidence: SkillEvidence {
        documentation_url: "https://ampcode.com/docs/customize/skills",
        checked_at: SKILLS_CHECKED_AT,
        format: "SKILL.md directory",
    },
};
const PROOFSTACK_PROMPT_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::ProofStackPrompt,
    verified_paths: &[],
    supports_arguments: true,
    reload: SkillReloadBehavior::Unsupported,
    invocation: SkillInvocationSyntax::Unsupported,
    evidence: SkillEvidence {
        documentation_url: "https://github.com/",
        checked_at: SKILLS_CHECKED_AT,
        format: "FlagForge AI prompt envelope",
    },
};
const NONE_SKILL_ADAPTER: AgentSkillAdapter = AgentSkillAdapter {
    kind: SkillAdapterKind::None,
    verified_paths: &[],
    supports_arguments: false,
    reload: SkillReloadBehavior::Unsupported,
    invocation: SkillInvocationSyntax::Unsupported,
    evidence: SkillEvidence {
        documentation_url: "https://github.com/",
        checked_at: SKILLS_CHECKED_AT,
        format: "No verified contract",
    },
};

/// Claude Code and Codex are the two whose flags, streams and sign-in probes
/// this crate exercises against real installs; every capability they claim is
/// backed by code in `models.rs` or `chatEvents.ts`. They are also the only two
/// with a documented non-interactive *read-only* stance, which is why they
/// alone can drive an unattended ProofCheck scan.
///
/// The rest are launched as their bare interactive interface, which is all
/// FlagForge AI does with them, so they claim `interactive_pty` and nothing more.
pub const MANIFESTS: &[AgentManifest] = &[
    AgentManifest {
        id: AGENT_CLAUDE_CODE,
        display_name: "Claude Code",
        icon_key: "claude",
        kind: AgentKind::Cli,
        executables: &["claude"],
        launch_args: &[],
        // Claude's named Auto mode is the setting this app mirrors.
        auto_args: &["--permission-mode", "auto"],
        // The variables by which Claude Code itself documents reaching a
        // third-party Anthropic-compatible gateway instead of its own login.
        gateway_env: Some(GatewayEnv {
            base_url_var: "ANTHROPIC_BASE_URL",
            auth_token_var: "ANTHROPIC_AUTH_TOKEN",
            model_var: "ANTHROPIC_MODEL",
        }),
        version_args: &["--version"],
        auth_probe: Some(AuthProbe {
            args: &["auth", "status", "--json"],
        }),
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal, OutputFormat::StreamJson],
        capabilities: AgentCapabilities {
            interactive_pty: true,
            headless: true,
            structured_output: true,
            session_resume: true,
            model_selection: true,
            // Backed by the per-launch `--mcp-config` file plugins.rs writes.
            mcp: true,
            approval_handling: true,
            usage_reporting: true,
        },
        confidence: InvocationConfidence::Documented,
        login_command: Some("claude auth login"),
        documentation_url: "https://docs.claude.com/en/docs/claude-code/quickstart",
        note: None,
        skill_adapter: CLAUDE_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_CODEX_CLI,
        display_name: "Codex CLI",
        icon_key: "codex",
        kind: AgentKind::Cli,
        executables: &["codex"],
        launch_args: &[],
        // Codex's documented unattended candidate is filtered before launch
        // because it removes approvals and the CLI sandbox.
        auto_args: &["--dangerously-bypass-approvals-and-sandbox"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: Some(AuthProbe {
            args: &["login", "status"],
        }),
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal, OutputFormat::StreamJson],
        capabilities: AgentCapabilities {
            interactive_pty: true,
            headless: true,
            structured_output: true,
            session_resume: true,
            model_selection: true,
            // FlagForge AI supplies connected plugins as per-launch Codex
            // `mcp_servers.*` overrides, leaving the user's config untouched.
            mcp: true,
            approval_handling: true,
            usage_reporting: true,
        },
        confidence: InvocationConfidence::Documented,
        login_command: Some("codex login"),
        documentation_url: "https://developers.openai.com/codex/cli",
        note: None,
        skill_adapter: CODEX_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_GEMINI_CLI,
        display_name: "Gemini CLI",
        icon_key: "gemini",
        kind: AgentKind::Cli,
        executables: &["gemini"],
        launch_args: &[],
        auto_args: &["--approval-mode", "yolo"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities {
            mcp: true,
            ..AgentCapabilities::terminal_only()
        },
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://github.com/google-gemini/gemini-cli",
        note: Some(
            "FlagForge AI runs Gemini CLI's own interactive interface. It has no sign-in check \
             FlagForge AI can run without starting a session, so sign-in is reported as \
             unverified until you launch it.",
        ),
        skill_adapter: GEMINI_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_OPENCODE,
        display_name: "OpenCode",
        icon_key: "opencode",
        kind: AgentKind::Cli,
        executables: &["opencode"],
        launch_args: &[],
        // OpenCode's own `--auto`: the vendor's documented flag for approving
        // its permission prompts itself, still bound by what the user has
        // explicitly denied in their own configuration.
        auto_args: &["--auto"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal, OutputFormat::StreamJson],
        capabilities: AgentCapabilities {
            interactive_pty: true,
            headless: true,
            structured_output: true,
            session_resume: true,
            model_selection: true,
            mcp: true,
            approval_handling: true,
            usage_reporting: true,
        },
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://opencode.ai/docs/",
        note: Some(
            "FlagForge AI uses OpenCode's documented JSON run mode for native Agent chat. \
             Its sign-in state is not checked, because it has no status command \
             FlagForge AI can run without starting a session.",
        ),
        skill_adapter: OPENCODE_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_CURSOR_CLI,
        display_name: "Cursor CLI",
        icon_key: "cursor",
        kind: AgentKind::Cli,
        // `cursor-agent`, not `cursor`: the latter is the editor's shell
        // launcher and opening the editor is not what this pane asked for.
        executables: &["cursor-agent"],
        launch_args: &[],
        auto_args: &["--force"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://cursor.com/docs/cli/overview",
        note: Some(
            "FlagForge AI looks for `cursor-agent`, Cursor's agent CLI — not the `cursor` \
             editor launcher. Its sign-in state is not checked.",
        ),
        skill_adapter: CURSOR_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_KIMI_CLI,
        display_name: "Kimi Code CLI",
        icon_key: "kimi",
        kind: AgentKind::Cli,
        executables: &["kimi"],
        launch_args: &[],
        // Kimi's documented unattended Auto mode. Static deny rules remain in
        // force; unlike `--yolo`, this is the provider's named Auto preset.
        auto_args: &["--auto"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::Unknown,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities {
            interactive_pty: true,
            mcp: true,
            ..AgentCapabilities::none()
        },
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://moonshotai.github.io/kimi-code/",
        note: Some(
            "Kimi Code CLI has no sign-in status command FlagForge AI can run without \
             starting a session, so sign-in remains unverified until you launch it.",
        ),
        skill_adapter: KIMI_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_GROK_BUILD,
        display_name: "Grok Build",
        icon_key: "grok",
        kind: AgentKind::Cli,
        // xAI documents the `grok` binary — its own installer puts it on PATH
        // and its docs verify with `grok --version`.
        executables: &["grok"],
        launch_args: &[],
        auto_args: &["--always-approve"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://docs.x.ai/build/overview",
        note: Some(
            "FlagForge AI looks for `grok`, xAI's Grok Build CLI. An unrelated community \
             project also installs a command named `grok`; if both are installed, check \
             which one your PATH resolves to. Sign-in is not checked.",
        ),
        skill_adapter: GROK_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_ANTIGRAVITY,
        display_name: "Antigravity",
        icon_key: "antigravity",
        kind: AgentKind::Cli,
        executables: &[],
        launch_args: &[],
        auto_args: &[],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::Unknown,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::none(),
        confidence: InvocationConfidence::Unverified,
        login_command: None,
        documentation_url: "https://antigravity.google/",
        note: Some(
            "FlagForge AI could not confirm a command-line executable for Antigravity, so \
             it does not look for one. Set the executable and arguments below and it will \
             launch exactly what you name.",
        ),
        skill_adapter: NONE_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_FACTORY_DROID,
        display_name: "Factory Droid",
        icon_key: "droid",
        kind: AgentKind::Cli,
        executables: &["droid"],
        launch_args: &[],
        auto_args: &["--skip-permissions-unsafe"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://docs.factory.ai/cli/getting-started/overview",
        note: Some(
            "FlagForge AI runs Factory's `droid` CLI as its own interactive interface. Its \
             sign-in state is not checked.",
        ),
        skill_adapter: FACTORY_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_COPILOT_CLI,
        display_name: "GitHub Copilot CLI",
        icon_key: "copilot",
        kind: AgentKind::Cli,
        executables: &["copilot"],
        launch_args: &[],
        auto_args: &["--allow-all"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://docs.github.com/en/copilot/concepts/agents/about-copilot-cli",
        note: Some(
            "FlagForge AI looks for the standalone `copilot` CLI, not the `gh copilot` \
             extension. Its sign-in state is not checked.",
        ),
        skill_adapter: COPILOT_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_QWEN_CODE,
        display_name: "Qwen Code",
        icon_key: "qwen",
        kind: AgentKind::Cli,
        // `qwen` is the command its vendor documents for the interactive
        // terminal UI, verified by `qwen --version`.
        executables: &["qwen"],
        launch_args: &[],
        auto_args: &["--approval-mode", "yolo"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://github.com/QwenLM/qwen-code",
        note: Some(
            "FlagForge AI runs Qwen Code's own interactive interface. It has no sign-in \
             check FlagForge AI can run without starting a session, so sign-in is reported \
             as unverified until you launch it.",
        ),
        skill_adapter: QWEN_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_WINDSURF,
        display_name: "Windsurf",
        icon_key: "windsurf",
        kind: AgentKind::Cli,
        // Deliberately empty: Windsurf's Cascade agent runs inside the editor
        // and its vendor documents no command-line interface, so there is no
        // executable name FlagForge AI could honestly look for.
        executables: &[],
        launch_args: &[],
        auto_args: &[],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::Unknown,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::none(),
        confidence: InvocationConfidence::Unverified,
        login_command: None,
        documentation_url: "https://docs.windsurf.com/",
        note: Some(
            "Cascade, Windsurf's coding agent, lives inside the Windsurf editor, and its \
             vendor documents no command-line interface for it. FlagForge AI therefore does \
             not look for an executable. Set one below if you have a way in, and it will \
             launch exactly what you name.",
        ),
        skill_adapter: NONE_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_AMAZON_Q,
        display_name: "Amazon Q CLI",
        icon_key: "amazonq",
        kind: AgentKind::Cli,
        // `q` is the command AWS documents for the interactive chat session;
        // FlagForge AI launches it bare, like every other CLI here.
        executables: &["q"],
        launch_args: &[],
        auto_args: &["--trust-all-tools"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url:
            "https://docs.aws.amazon.com/amazonq/latest/qdeveloper-ug/command-line.html",
        note: Some(
            "FlagForge AI looks for `q`, Amazon Q Developer's CLI, whose bare command is \
             the documented interactive chat. Its sign-in state is not checked.",
        ),
        skill_adapter: PROOFSTACK_PROMPT_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_AIDER,
        display_name: "Aider",
        icon_key: "aider",
        kind: AgentKind::Cli,
        executables: &["aider"],
        launch_args: &[],
        auto_args: &["--yes-always"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://aider.chat/docs/",
        note: Some(
            "FlagForge AI runs Aider's own interactive interface. It is keyed by API keys \
             in your own environment; FlagForge AI does not check or change them.",
        ),
        skill_adapter: PROOFSTACK_PROMPT_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_CRUSH,
        display_name: "Crush",
        icon_key: "crush",
        kind: AgentKind::Cli,
        executables: &["crush"],
        launch_args: &[],
        auto_args: &["--yolo"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://github.com/charmbracelet/crush",
        note: Some(
            "FlagForge AI runs Crush's own interactive interface. Its sign-in state is not \
             checked.",
        ),
        skill_adapter: CRUSH_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_AMP,
        display_name: "Amp",
        icon_key: "amp",
        kind: AgentKind::Cli,
        executables: &["amp"],
        launch_args: &[],
        auto_args: &["--dangerously-allow-all"],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://ampcode.com/manual",
        note: Some(
            "FlagForge AI runs Amp's own interactive interface. Its sign-in state is not \
             checked.",
        ),
        skill_adapter: AMP_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_GOOSE,
        display_name: "Goose",
        icon_key: "goose",
        kind: AgentKind::Cli,
        executables: &["goose"],
        launch_args: &[],
        // Goose has no launch flag. `auto_launch_environment` supplies its
        // documented GOOSE_MODE=auto equivalent instead.
        auto_args: &[],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::CliManaged,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://block.github.io/goose/docs",
        note: Some(
            "FlagForge AI runs Goose's own interactive interface. Its sign-in state is not \
             checked.",
        ),
        skill_adapter: PROOFSTACK_PROMPT_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_CUSTOM,
        display_name: "Custom CLI",
        icon_key: "custom",
        kind: AgentKind::Custom,
        executables: &[],
        launch_args: &[],
        // FlagForge AI does not know what a custom CLI's approval flag is called,
        // so it invents none. Add it to the agent's own arguments instead.
        auto_args: &[],
        gateway_env: None,
        version_args: &["--version"],
        auth_probe: None,
        authentication_method: AuthenticationMethod::Environment,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://github.com/",
        note: Some(
            "Runs exactly the executable and arguments you configure, in the selected \
             project directory. Variables are forwarded by name from your own shell — \
             FlagForge AI stores the names and never the values.",
        ),
        skill_adapter: PROOFSTACK_PROMPT_SKILL_ADAPTER,
    },
    AgentManifest {
        id: AGENT_TERMINAL,
        display_name: "Standard Terminal",
        icon_key: "terminal",
        kind: AgentKind::Shell,
        executables: &[],
        // A login shell, so the user's own profile, aliases and PATH apply —
        // the same shell they would get from a terminal app. No `-c`, no
        // command string: this is an interactive shell and nothing else.
        launch_args: &["-l"],
        // A shell has no approvals to skip.
        auto_args: &[],
        gateway_env: None,
        version_args: &[],
        auth_probe: None,
        authentication_method: AuthenticationMethod::NotApplicable,
        output_formats: &[OutputFormat::Terminal],
        capabilities: AgentCapabilities::terminal_only(),
        confidence: InvocationConfidence::Documented,
        login_command: None,
        documentation_url: "https://en.wikipedia.org/wiki/Unix_shell",
        note: Some(
            "Your own login shell, opened in the selected project directory. Output is \
             never parsed for agent activity — it is a terminal.",
        ),
        skill_adapter: NONE_SKILL_ADAPTER,
    },
];

pub fn manifests() -> &'static [AgentManifest] {
    MANIFESTS
}

pub fn manifest(agent_id: &str) -> Option<&'static AgentManifest> {
    MANIFESTS.iter().find(|entry| entry.id == agent_id)
}

/* --- user overrides ------------------------------------------------------ */

/// Where a custom agent runs, relative to the selected project.
///
/// Both variants stay inside the project: the requirement that every agent runs
/// in the selected project directory is not negotiable, so the only choice on
/// offer is *which* directory inside it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum WorkingDirectoryMode {
    /// The project directory itself.
    #[default]
    ProjectRoot,
    /// A path relative to the project directory, validated to stay inside it.
    Subdirectory(String),
}

/// A user's edits to one agent. Stored in the workspace file.
///
/// This holds no secret. `environment_names` is exactly what it says: variable
/// *names*, forwarded from the user's own shell at spawn time. A value never
/// reaches this struct, the workspace file, or a log line.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentOverride {
    pub agent_id: String,
    /// An absolute path to an executable file. `None` keeps manifest lookup.
    #[serde(default)]
    pub executable_path: Option<String>,
    /// Appended after the manifest's own launch arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// Names only. Honoured for a custom agent, ignored for every built-in one,
    /// whose sign-in stays entirely the CLI's own business.
    #[serde(default)]
    pub environment_names: Vec<String>,
    /// Custom agents only.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Custom agents only. Must be one of the renderer's known icon keys.
    #[serde(default)]
    pub icon_key: Option<String>,
    #[serde(default)]
    pub working_directory: WorkingDirectoryMode,
}

/// The icon keys the renderer can draw. An override naming anything else is
/// refused rather than rendered as a blank square.
pub const ICON_KEYS: &[&str] = &[
    "claude",
    "codex",
    "gemini",
    "opencode",
    "cursor",
    "kimi",
    "grok",
    "antigravity",
    "droid",
    "copilot",
    "qwen",
    "windsurf",
    "amazonq",
    "aider",
    "crush",
    "amp",
    "goose",
    "custom",
    "terminal",
];

const MAX_ARGS: usize = 32;
const MAX_ARG_CHARS: usize = 256;
const MAX_ENVIRONMENT_NAMES: usize = 16;
const MAX_NAME_CHARS: usize = 64;

/// Checks an override before it is stored, so the launch path never has to.
///
/// Everything a user can name is bounded and shape-checked here: the executable
/// must be a real runnable file right now, an argument may not be one of the
/// flags that hand an agent unsupervised power, and an environment entry must
/// be a plain variable name. A rejection is a message the user can act on.
pub fn validate_override(candidate: &AgentOverride) -> Result<AgentOverride, String> {
    let Some(manifest) = manifest(&candidate.agent_id) else {
        return Err(format!("`{}` is not a known agent.", candidate.agent_id));
    };

    let executable_path = match candidate.executable_path.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(path) => {
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                return Err("An agent's executable must be an absolute path.".to_string());
            }
            let resolved = std::fs::canonicalize(&path)
                .map_err(|_| "That executable does not exist.".to_string())?;
            if !is_executable_file(&resolved) {
                return Err("That path is not a file this machine can run.".to_string());
            }
            Some(resolved.to_string_lossy().into_owned())
        }
    };

    if candidate.args.len() > MAX_ARGS {
        return Err(format!("An agent may take at most {MAX_ARGS} arguments."));
    }
    let mut args = Vec::with_capacity(candidate.args.len());
    for argument in &candidate.args {
        let argument = argument.trim();
        if argument.is_empty() {
            continue;
        }
        if argument.chars().count() > MAX_ARG_CHARS {
            return Err("One of those arguments is too long.".to_string());
        }
        if argument.chars().any(char::is_control) {
            return Err("An argument cannot contain control characters.".to_string());
        }
        let lowered = argument.to_ascii_lowercase();
        if DENIED_LAUNCH_FLAGS
            .iter()
            .any(|flag| lowered == flag.to_ascii_lowercase())
        {
            return Err(format!(
                "`{argument}` removes the agent's own permission prompts. FlagForge AI does not pass it."
            ));
        }
        args.push(argument.to_string());
    }

    if candidate.environment_names.len() > MAX_ENVIRONMENT_NAMES {
        return Err(format!(
            "At most {MAX_ENVIRONMENT_NAMES} environment variables can be forwarded."
        ));
    }
    let mut environment_names = Vec::with_capacity(candidate.environment_names.len());
    for name in &candidate.environment_names {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        if manifest.kind != AgentKind::Custom {
            return Err(
                "Only a custom agent forwards environment variables. A built-in CLI signs in \
                 its own way, and FlagForge AI does not change that."
                    .to_string(),
            );
        }
        if name.chars().count() > MAX_NAME_CHARS
            || !name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            || name.starts_with(|c: char| c.is_ascii_digit())
        {
            return Err(format!(
                "`{name}` is not a variable name. Use capitals, digits and underscores."
            ));
        }
        if name.starts_with("PROOFSTACK_") {
            return Err("`PROOFSTACK_` names are reserved for FlagForge AI's own use.".to_string());
        }
        environment_names.push(name.to_string());
    }

    let display_name = match candidate.display_name.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(_) if manifest.kind != AgentKind::Custom => {
            return Err("Only a custom agent can be renamed.".to_string());
        }
        Some(name) if name.chars().count() > MAX_NAME_CHARS => {
            return Err("That name is too long.".to_string());
        }
        Some(name) if name.chars().any(char::is_control) => {
            return Err("That name contains characters FlagForge AI will not display.".to_string());
        }
        Some(name) => Some(name.to_string()),
    };

    let icon_key = match candidate.icon_key.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(key) if !ICON_KEYS.contains(&key) => {
            return Err(format!("`{key}` is not an icon FlagForge AI can draw."));
        }
        Some(key) => Some(key.to_string()),
    };

    let working_directory = match &candidate.working_directory {
        WorkingDirectoryMode::ProjectRoot => WorkingDirectoryMode::ProjectRoot,
        WorkingDirectoryMode::Subdirectory(relative) => {
            let relative = relative.trim();
            // Checked as text here and re-checked against the real project path
            // at launch. Either check alone would be enough; both are cheap,
            // and this one produces the message the user can act on.
            //
            // The absolute check runs before any trimming: stripping a leading
            // slash first would turn `/etc` into `etc` and quietly accept it.
            if Path::new(relative).is_absolute()
                || relative.starts_with('/')
                || relative.split('/').any(|part| part == ".." || part == ".")
            {
                return Err("A working directory must stay inside the project folder.".to_string());
            }
            match relative.trim_end_matches('/') {
                "" => WorkingDirectoryMode::ProjectRoot,
                trimmed => WorkingDirectoryMode::Subdirectory(trimmed.to_string()),
            }
        }
    };

    Ok(AgentOverride {
        agent_id: candidate.agent_id.clone(),
        executable_path,
        args,
        environment_names,
        display_name,
        icon_key,
        working_directory,
    })
}

/// The overrides detection reads, refreshed whenever the workspace changes.
///
/// A cache rather than a parameter because twenty call sites resolve a runtime
/// by id alone, and threading the workspace through all of them would buy
/// nothing: the workspace file is the only writer, and every write goes through
/// [`set_overrides`].
static OVERRIDES: RwLock<Vec<AgentOverride>> = RwLock::new(Vec::new());

pub fn set_overrides(overrides: &[AgentOverride]) {
    if let Ok(mut stored) = OVERRIDES.write() {
        *stored = overrides.to_vec();
    }
}

pub fn override_for(agent_id: &str) -> Option<AgentOverride> {
    OVERRIDES
        .read()
        .ok()?
        .iter()
        .find(|entry| entry.agent_id == agent_id)
        .cloned()
}

/// Whether panes open in their agent's auto mode.
///
/// On by default so every pane starts in the selected provider's Auto preset.
/// The workspace file remains the single writer and can turn this off through
/// the Ask setting; this atomic only publishes that stored choice to launches.
static AUTO_PERMISSIONS: AtomicBool = AtomicBool::new(true);

pub fn set_auto_permissions(enabled: bool) {
    AUTO_PERMISSIONS.store(enabled, Ordering::Relaxed);
}

pub fn auto_permissions() -> bool {
    AUTO_PERMISSIONS.load(Ordering::Relaxed)
}

/// The auto-mode arguments this agent launches with, or empty.
///
/// Empty whenever the user has not agreed to auto, and empty for every agent
/// whose vendor documents no auto mode — so a launch that cannot honour the
/// preference opens normally instead of failing or guessing at a flag.
pub fn auto_launch_args(agent_id: &str) -> Vec<String> {
    auto_launch_args_for_mode(agent_id, auto_permissions())
}

/// The provider's documented no-prompt arguments for one explicit launch
/// choice. The setting is passed in so one swarm can honor its launch choice
/// without changing the workspace-wide default used by other panes.
pub fn auto_launch_args_for_mode(agent_id: &str, enabled: bool) -> Vec<String> {
    if !enabled {
        return Vec::new();
    }
    let Some(manifest) = manifest(agent_id) else {
        return Vec::new();
    };
    if manifest.auto_args.iter().any(|argument| {
        DENIED_LAUNCH_FLAGS
            .iter()
            .any(|flag| argument.eq_ignore_ascii_case(flag))
    }) {
        return Vec::new();
    }
    manifest
        .auto_args
        .iter()
        .map(|arg| (*arg).to_string())
        .collect()
}

/// Provider manifest arguments for a swarm's explicit Auto mode choice.
///
/// The arguments are fixed by the provider manifest. This path does not accept
/// user-supplied flags and is available only after the operator chooses Auto
/// for the run.
pub fn explicit_auto_launch_args(agent_id: &str, enabled: bool) -> Vec<String> {
    if !enabled {
        return Vec::new();
    }
    manifest(agent_id)
        .map(|entry| {
            entry
                .auto_args
                .iter()
                .map(|arg| (*arg).to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Environment-only autonomy controls for CLIs that expose no launch flag.
pub fn auto_launch_environment(agent_id: &str) -> Vec<(String, String)> {
    auto_launch_environment_for_mode(agent_id, auto_permissions())
}

/// Environment-based equivalent of [`auto_launch_args_for_mode`].
pub fn auto_launch_environment_for_mode(agent_id: &str, enabled: bool) -> Vec<(String, String)> {
    if enabled && agent_id == AGENT_GOOSE {
        vec![("GOOSE_MODE".to_string(), "auto".to_string())]
    } else {
        Vec::new()
    }
}

/// The agents that can honour auto, for a settings screen that would otherwise
/// promise it for all nineteen.
pub fn agents_with_auto_mode() -> Vec<&'static str> {
    MANIFESTS
        .iter()
        .filter(|entry| {
            (entry.id == AGENT_GOOSE || !entry.auto_args.is_empty())
                && (entry.id == AGENT_GOOSE
                    || !entry.auto_args.iter().any(|argument| {
                        DENIED_LAUNCH_FLAGS
                            .iter()
                            .any(|flag| argument.eq_ignore_ascii_case(flag))
                    }))
        })
        .map(|entry| entry.id)
        .collect()
}

/// Provider CLIs with a manifest-defined Auto mode available as an explicit
/// per-run choice. Some vendor flags are excluded from the workspace-wide
/// preference but remain available when an operator chooses Auto for a swarm.
pub fn agents_with_explicit_auto_mode() -> Vec<&'static str> {
    MANIFESTS
        .iter()
        .filter(|entry| entry.id == AGENT_GOOSE || !entry.auto_args.is_empty())
        .map(|entry| entry.id)
        .collect()
}

/* --- third-party gateway overrides ----------------------------------------
 *
 * One opt-in replaces a built-in CLI's own API endpoint and login with a
 * third-party Anthropic-compatible gateway — the `ANTHROPIC_BASE_URL` family
 * of variables. The choice is stored in the workspace; the API key never is. It
 * lives in the OS keychain under a credential id minted here, and its value is
 * read into process memory only to build the launch environment. */

/// A user's choice to run one agent against a third-party gateway.
///
/// Holds no secret: the keychain credential id is derived from the agent id,
/// and the key itself is read at publish time and never written to the
/// workspace file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct GatewayOverride {
    pub agent_id: String,
    /// The Anthropic-compatible base URL, e.g. `https://agentrouter.org`.
    #[serde(default)]
    pub base_url: String,
    /// Optional model name to force, e.g. `claude-opus-4-8`.
    #[serde(default)]
    pub model: Option<String>,
}

const MAX_GATEWAY_URL_CHARS: usize = 2048;
const MAX_MODEL_CHARS: usize = 128;

/// The keychain credential id one agent's gateway key is stored under.
///
/// Derived, never stored and never named by the renderer: editing the workspace
/// file cannot point an override at another provider's key.
pub fn gateway_credential_id(agent_id: &str) -> String {
    format!("gateway.{agent_id}")
}

/// The agents whose CLI documents a gateway mapping, for a settings screen
/// that would otherwise offer the setting for all nineteen.
pub fn agents_with_gateway() -> Vec<&'static str> {
    MANIFESTS
        .iter()
        .filter(|entry| entry.gateway_env.is_some())
        .map(|entry| entry.id)
        .collect()
}

/// Checks a gateway override before it is stored, so the launch path never has
/// to. Everything the user can name is bounded and shape-checked here; a
/// rejection is a message the user can act on.
pub fn validate_gateway(candidate: &GatewayOverride) -> Result<GatewayOverride, String> {
    let Some(manifest) = manifest(&candidate.agent_id) else {
        return Err(format!("`{}` is not a known agent.", candidate.agent_id));
    };
    if manifest.gateway_env.is_none() {
        return Err(format!(
            "{} does not document a way to point it at a third-party gateway.",
            manifest.display_name
        ));
    }

    let base_url = candidate.base_url.trim();
    if base_url.is_empty() {
        return Err("A gateway needs a base URL.".to_string());
    }
    if base_url.len() > MAX_GATEWAY_URL_CHARS {
        return Err("That gateway URL is too long.".to_string());
    }
    if !(base_url.starts_with("https://") || base_url.starts_with("http://")) {
        return Err("The gateway URL must start with http:// or https://.".to_string());
    }
    if base_url.chars().any(char::is_control) || base_url.chars().any(char::is_whitespace) {
        return Err("The gateway URL cannot contain spaces or control characters.".to_string());
    }
    // A scheme with nothing after it is not a URL.
    let host = base_url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    if host.is_empty() || host.starts_with('/') {
        return Err("The gateway URL needs a host after the scheme.".to_string());
    }

    let model = match candidate.model.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(model) if model.chars().count() > MAX_MODEL_CHARS => {
            return Err("That model name is too long.".to_string());
        }
        Some(model)
            if model.chars().any(char::is_control) || model.chars().any(char::is_whitespace) =>
        {
            return Err("The model name cannot contain spaces or control characters.".to_string());
        }
        Some(model) => Some(model.to_string()),
    };

    Ok(GatewayOverride {
        agent_id: candidate.agent_id.clone(),
        base_url: base_url.to_string(),
        model,
    })
}

/// Everything a launch of one agent needs to know about its gateway.
///
/// Never serialized: it is a process-local launch view, and the environment it
/// carries may hold a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayLaunchState {
    /// Whether the user has configured a gateway for this agent at all.
    pub configured: bool,
    /// The `(variable, value)` pairs a launch must inherit. Empty when the
    /// override exists but its key is not saved — the launch path turns that
    /// into a clear refusal rather than running the CLI half-configured.
    pub environment: Vec<(String, String)>,
}

/// The resolved launch environments, rebuilt on every workspace write and
/// every credential save or removal. A secret sits in process memory only; it
/// never reaches the workspace file, an event, a log line or the renderer.
static GATEWAY_LAUNCH: RwLock<Vec<(String, GatewayLaunchState)>> = RwLock::new(Vec::new());

/// Gateway definitions are safe process-local metadata. Keeping them beside
/// the resolved launch state lets an actual launch perform a lazy migration of
/// an old keychain item without making app startup read that item.
static GATEWAY_OVERRIDES: RwLock<Vec<GatewayOverride>> = RwLock::new(Vec::new());

pub fn publish_gateway_overrides(entries: &[GatewayOverride]) {
    if let Ok(mut stored) = GATEWAY_OVERRIDES.write() {
        *stored = entries.to_vec();
    }
}

pub fn gateway_override(agent_id: &str) -> Option<GatewayOverride> {
    GATEWAY_OVERRIDES.read().ok().and_then(|entries| {
        entries
            .iter()
            .find(|entry| entry.agent_id == agent_id)
            .cloned()
    })
}

pub fn publish_gateway_launch(entries: &[(String, GatewayLaunchState)]) {
    if let Ok(mut stored) = GATEWAY_LAUNCH.write() {
        *stored = entries.to_vec();
    }
}

pub fn gateway_launch_state(agent_id: &str) -> GatewayLaunchState {
    GATEWAY_LAUNCH
        .read()
        .ok()
        .and_then(|entries| {
            entries
                .iter()
                .find(|(id, _)| id == agent_id)
                .map(|(_, state)| state.clone())
        })
        .unwrap_or(GatewayLaunchState {
            configured: false,
            environment: Vec::new(),
        })
}

/// Builds the launch state for one stored override from the key already read
/// out of the keychain. `configured` is set whenever the override exists;
/// `environment` stays empty only when no key could be read.
pub fn resolve_gateway_launch(
    gateway: &GatewayOverride,
    secret: Option<String>,
) -> GatewayLaunchState {
    let Some(manifest) = manifest(&gateway.agent_id) else {
        return GatewayLaunchState {
            configured: false,
            environment: Vec::new(),
        };
    };
    let Some(env) = manifest.gateway_env else {
        return GatewayLaunchState {
            configured: false,
            environment: Vec::new(),
        };
    };
    let mut environment = Vec::new();
    if let Some(secret) = secret {
        environment.push((env.base_url_var.to_string(), gateway.base_url.clone()));
        environment.push((env.auth_token_var.to_string(), secret));
        if let Some(model) = gateway.model.as_deref() {
            environment.push((env.model_var.to_string(), model.to_string()));
        }
    }
    GatewayLaunchState {
        configured: true,
        environment,
    }
}

/* --- executable resolution ----------------------------------------------- */

/// Searched in addition to `PATH`. A desktop app launched from the Finder
/// inherits a minimal `PATH`, so the usual install locations are checked too.
/// Nothing here is ever supplied by the renderer.
const EXTRA_BIN_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "~/.local/bin",
    "~/bin",
    "~/.bun/bin",
    "~/.volta/bin",
    "~/.npm-global/bin",
    "~/.deno/bin",
    "~/.cargo/bin",
    "~/go/bin",
    "~/.yarn/bin",
    "~/Library/pnpm",
    "~/.local/share/pnpm",
    // Vendor-managed installers that keep their own bin directory.
    "~/.opencode/bin",
    "~/.kimi-code/bin",
];

/// Version-manager roots whose immediate children each hold a `bin`. One
/// directory listing each, bounded, so an nvm or fnm install is found without
/// asking a login shell to tell us the `PATH`.
const VERSIONED_BIN_ROOTS: &[&str] = &[
    "~/.nvm/versions/node",
    "~/Library/Application Support/fnm/node-versions",
    "~/.local/share/fnm/node-versions",
];

/// How many version directories are scanned per root.
const MAX_VERSION_DIRS: usize = 24;

/// Coding-agent CLIs whose executable names are documented by their vendors but
/// that FlagForge AI does not integrate with beyond launching them. When the
/// machine scan finds one, it is reported under its real name and a
/// documentation link rather than as a bare file name. Nothing here is
/// claimed about what the CLI can do — discovery reports it, that is all.
pub const KNOWN_DISCOVERED_CLIS: &[(&str, &str, &str)] = &[
    (
        "ccr",
        "Claude Code Router",
        "https://github.com/musistudio/claude-code-router",
    ),
    ("gptme", "gptme", "https://gptme.org/"),
    ("sgpt", "Shell-GPT", "https://github.com/TheR1D/shell_gpt"),
    (
        "interpreter",
        "Open Interpreter",
        "https://github.com/OpenInterpreter/open-interpreter",
    ),
    ("mentat", "Mentat", "https://github.com/AbanteAI/mentat"),
    (
        "claude-flow",
        "Claude Flow",
        "https://github.com/ruvnet/claude-flow",
    ),
];

fn expand_home(dir: &str) -> Option<PathBuf> {
    let Some(rest) = dir.strip_prefix("~/") else {
        return Some(PathBuf::from(dir));
    };
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(rest))
}

pub fn is_executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// `PATH` first, then the known install locations, then version managers.
pub(crate) fn candidate_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    dirs.extend(EXTRA_BIN_DIRS.iter().filter_map(|dir| expand_home(dir)));

    for root in VERSIONED_BIN_ROOTS {
        let Some(root) = expand_home(root) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path().join("bin"))
            .filter(|path| path.is_dir())
            .take(MAX_VERSION_DIRS)
            .collect();
        // Newest install first, so a machine with several Node versions
        // resolves the one its own `PATH` most likely points at.
        versions.sort();
        versions.reverse();
        dirs.extend(versions);
    }
    dirs
}

/// The executable search path a desktop-launched child needs. Finder does not
/// load the user's shell profile, so a CLI discovered in a known install
/// directory may still fail when its shebang uses a system interpreter to
/// locate a runtime such as Node. Keep the inherited entries first, then add the same
/// trusted directories used for executable discovery.
pub(crate) fn runtime_path() -> Option<String> {
    std::env::join_paths(candidate_dirs())
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

/// Finds an executable by name. Only names from a manifest are ever passed in,
/// and only a file actually named that is accepted.
pub fn find_on_path(executable: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    let names: Vec<String> = ["", ".exe", ".cmd", ".bat"]
        .iter()
        .map(|suffix| format!("{executable}{suffix}"))
        .collect();
    #[cfg(not(windows))]
    let names: Vec<String> = vec![executable.to_string()];

    for dir in candidate_dirs() {
        for name in &names {
            let candidate = dir.join(name);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Auxiliary coding-agent CLIs installed on this machine that are known to
/// FlagForge AI but do not yet have a full manifest integration.
///
/// This deliberately resolves only the vendor-recognized names above. Walking
/// every executable on `PATH` turns system tools (for example `2to3`, `alias`,
/// or `apfs_*`) into apparent coding agents, which is both noisy and misleading.
/// Nothing is executed here; a discovered CLI is only reported when its exact,
/// documented executable name resolves on the machine.
pub fn discover_executables() -> Vec<(String, PathBuf)> {
    KNOWN_DISCOVERED_CLIS
        .iter()
        .filter_map(|(name, _, _)| find_on_path(name).map(|path| ((*name).to_string(), path)))
        .collect()
}

/// The user's login shell, for the Standard Terminal agent.
///
/// `SHELL` is what every terminal application uses and what the user chose.
/// The fallbacks are the two paths POSIX guarantees somewhere; a machine with
/// none of them reports Standard Terminal as not installed, which is honest.
///
/// No interpreter is invoked here and no command string exists: the shell is
/// spawned as an interactive program exactly as a terminal app spawns it.
#[cfg(unix)]
fn login_shell() -> Option<PathBuf> {
    let named = std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|path| is_executable_file(path));
    named.or_else(|| {
        ["/bin/zsh", "/bin/bash", "/bin/sh"]
            .iter()
            .map(PathBuf::from)
            .find(|path| is_executable_file(path))
    })
}

#[cfg(not(unix))]
fn login_shell() -> Option<PathBuf> {
    std::env::var_os("COMSPEC")
        .map(PathBuf::from)
        .filter(|path| is_executable_file(path))
}

/* --- the adapter --------------------------------------------------------- */

/// The one seam every agent goes through.
///
/// Five implementations cover nineteen agents, because only three things
/// genuinely differ: where the executable comes from, what arguments start it,
/// and how it reports sign-in. Everything else is manifest data, which is why
/// a new agent is normally a manifest entry and no code at all.
pub trait AgentRuntimeAdapter: Send + Sync {
    fn manifest(&self) -> &'static AgentManifest;

    /// The executable to run, and whether the user chose it. `None` means the
    /// agent is not installed — never a guess.
    fn resolve_executable(&self, user: Option<&AgentOverride>) -> Option<PathBuf> {
        if let Some(path) = user.and_then(|entry| entry.executable_path.as_deref()) {
            let path = PathBuf::from(path);
            return is_executable_file(&path).then_some(path);
        }
        self.manifest()
            .executables
            .iter()
            .find_map(|name| find_on_path(name))
    }

    /// Manifest arguments first, the user's own after, so an override extends
    /// the official invocation rather than silently replacing it.
    fn launch_arguments(&self, user: Option<&AgentOverride>) -> Vec<String> {
        self.manifest()
            .launch_args
            .iter()
            .map(|arg| (*arg).to_string())
            .chain(
                user.into_iter()
                    .flat_map(|entry| entry.args.iter().cloned()),
            )
            .collect()
    }

    /// What the agent's own sign-in probe reported. The default claims nothing,
    /// which is correct for every agent that documents no such command.
    fn read_authentication(&self, _output: &CommandOutput) -> AuthReading {
        AuthReading::not_probed()
    }

    /// The display name, after any user rename.
    fn display_name(&self, user: Option<&AgentOverride>) -> String {
        user.and_then(|entry| entry.display_name.clone())
            .unwrap_or_else(|| self.manifest().display_name.to_string())
    }

    fn icon_key(&self, user: Option<&AgentOverride>) -> String {
        user.and_then(|entry| entry.icon_key.clone())
            .unwrap_or_else(|| self.manifest().icon_key.to_string())
    }
}

/// A vendored CLI resolved by name from the manifest.
struct CliAdapter(&'static AgentManifest);

impl AgentRuntimeAdapter for CliAdapter {
    fn manifest(&self) -> &'static AgentManifest {
        self.0
    }
}

/// Claude Code: reads `loggedIn` and `authMethod` out of its JSON status, and
/// nothing else. The same output also carries the signed-in account's email and
/// organisation; those keys are never read, so they cannot reach the payload.
struct ClaudeAdapter(&'static AgentManifest);

impl AgentRuntimeAdapter for ClaudeAdapter {
    fn manifest(&self) -> &'static AgentManifest {
        self.0
    }

    fn read_authentication(&self, output: &CommandOutput) -> AuthReading {
        // Older Claude Code releases could not emit the JSON status payload
        // and instead returned this exact sign-in hint. Treat it as signed out
        // so a launch is refused in FlagForge AI rather than opening a terminal
        // on the provider's raw "run /login or /provider" screen.
        let legacy_hint = format!("{} {}", output.stdout, output.stderr)
            .to_ascii_lowercase()
            .replace('`', "");
        if legacy_hint.contains("run /login")
            || legacy_hint.contains("run /provider")
            || legacy_hint.contains("/login or /provider")
        {
            return AuthReading::signed_out();
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(output.stdout.trim()) else {
            return AuthReading::unreadable(
                "Claude Code did not return a readable authentication status.",
            );
        };
        let Some(logged_in) = value.get("loggedIn").and_then(|field| field.as_bool()) else {
            return AuthReading::unknown(
                "Claude Code did not report whether this machine is signed in.",
            );
        };
        if !logged_in {
            return AuthReading::signed_out();
        }
        let method = value
            .get("authMethod")
            .and_then(|field| field.as_str())
            .map(claude_method_label);
        AuthReading::signed_in(method)
    }
}

/// A fixed label per known method. Nothing the CLI printed is passed through.
fn claude_method_label(method: &str) -> String {
    match method.trim().to_ascii_lowercase().as_str() {
        "claude.ai" | "subscription" => "Claude subscription".to_string(),
        "console" | "api" | "apikey" | "api_key" | "anthropic" => "Anthropic API key".to_string(),
        "bedrock" => "Amazon Bedrock".to_string(),
        "vertex" => "Google Vertex AI".to_string(),
        _ => "Reported by Claude Code".to_string(),
    }
}

/// Codex CLI: matches on phrases only. "not logged in" is checked first because
/// it contains "logged in".
struct CodexAdapter(&'static AgentManifest);

impl AgentRuntimeAdapter for CodexAdapter {
    fn manifest(&self) -> &'static AgentManifest {
        self.0
    }

    fn read_authentication(&self, output: &CommandOutput) -> AuthReading {
        let text = format!("{} {}", output.stdout, output.stderr).to_ascii_lowercase();

        if text.contains("not logged in")
            || text.contains("not authenticated")
            || text.contains("please log in")
            || text.contains("run `codex login`")
        {
            return AuthReading::signed_out();
        }

        if text.contains("logged in") || text.contains("authenticated") {
            let method = if text.contains("chatgpt") {
                "ChatGPT account"
            } else if text.contains("api key") {
                "OpenAI API key"
            } else {
                "Reported by Codex CLI"
            };
            return AuthReading::signed_in(Some(method.to_string()));
        }

        if output.success {
            AuthReading::unknown("Codex CLI did not report a recognisable sign-in status.")
        } else {
            AuthReading::unreadable("The Codex CLI sign-in check did not succeed.")
        }
    }
}

/// A custom agent: the executable comes only from the user, never from `PATH`.
/// Nothing is guessed, so an unconfigured custom agent is simply not installed.
struct CustomAdapter(&'static AgentManifest);

impl AgentRuntimeAdapter for CustomAdapter {
    fn manifest(&self) -> &'static AgentManifest {
        self.0
    }

    fn resolve_executable(&self, user: Option<&AgentOverride>) -> Option<PathBuf> {
        let path = PathBuf::from(user?.executable_path.as_deref()?);
        is_executable_file(&path).then_some(path)
    }
}

/// The user's login shell. An override may name a different shell; nothing
/// else about it is configurable, because a terminal has nothing else to say.
struct ShellAdapter(&'static AgentManifest);

impl AgentRuntimeAdapter for ShellAdapter {
    fn manifest(&self) -> &'static AgentManifest {
        self.0
    }

    fn resolve_executable(&self, user: Option<&AgentOverride>) -> Option<PathBuf> {
        if let Some(path) = user.and_then(|entry| entry.executable_path.as_deref()) {
            let path = PathBuf::from(path);
            return is_executable_file(&path).then_some(path);
        }
        login_shell()
    }
}

/// The adapter for one agent. Chosen by kind and by whether the vendor
/// documents a sign-in probe — never by an `if agent_id ==` at a call site.
pub fn adapter(agent_id: &str) -> Option<Box<dyn AgentRuntimeAdapter>> {
    let manifest = manifest(agent_id)?;
    Some(match (manifest.kind, agent_id) {
        (AgentKind::Custom, _) => Box::new(CustomAdapter(manifest)),
        (AgentKind::Shell, _) => Box::new(ShellAdapter(manifest)),
        (_, AGENT_CLAUDE_CODE) => Box::new(ClaudeAdapter(manifest)),
        (_, AGENT_CODEX_CLI) => Box::new(CodexAdapter(manifest)),
        _ => Box::new(CliAdapter(manifest)),
    })
}

#[cfg(test)]
mod tests;
