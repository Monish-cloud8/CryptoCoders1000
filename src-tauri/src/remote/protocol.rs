//! Versioned, transport-safe wire protocol for the remote relay.
//!
//! This module is the only Rust representation serialized onto the relay
//! socket. Payloads are deliberately JSON values at the envelope boundary and
//! become typed request structs before they reach [`crate::remote::RemoteApi`].

use super::errors::{RemoteError, RemoteResult};
use super::events::EventEnvelope as DesktopEventEnvelope;
use super::types::SessionTarget;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

pub const PROTOCOL_VERSION: u16 = 1;
pub const MAX_MESSAGE_BYTES: usize = 256 * 1024;
pub const MAX_VOICE_AUDIO_RAW_BYTES: usize = 16 * 1024;
pub const MAX_VOICE_AUDIO_BASE64_BYTES: usize = 32 * 1024;
pub const MAX_VOICE_COMMAND_BYTES: usize = 32 * 1024;
pub const MAX_VOICE_ASSISTANT_NAME_BYTES: usize = 128;
pub const MAX_VOICE_INSTRUCTIONS_BYTES: usize = 16 * 1024;
pub const MAX_VOICE_CONTEXT_BYTES: usize = 16 * 1024;
pub const MAX_VOICE_WORKSPACE_ID_BYTES: usize = 128;
pub const MAX_VOICE_SESSION_ID_BYTES: usize = 128;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EnvelopeKind {
    Request,
    Response,
    Error,
    Event,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Operation {
    #[serde(rename = "ping")]
    Ping,
    #[serde(rename = "desktop.status")]
    DesktopStatus,
    #[serde(rename = "projects.list")]
    ProjectsList,
    #[serde(rename = "workspaces.list")]
    WorkspacesList,
    #[serde(rename = "project.sessions.list")]
    ProjectSessionsList,
    #[serde(rename = "project.git.status")]
    ProjectGitStatus,
    #[serde(rename = "project.git.diff")]
    ProjectGitDiff,
    #[serde(rename = "project.files.search")]
    ProjectFilesSearch,
    #[serde(rename = "providers.status.list")]
    ProviderStatusesList,
    #[serde(rename = "automations.state")]
    AutomationsState,
    #[serde(rename = "automation.create")]
    AutomationCreate,
    #[serde(rename = "automation.update")]
    AutomationUpdate,
    #[serde(rename = "automation.enable")]
    AutomationEnable,
    #[serde(rename = "automation.delete")]
    AutomationDelete,
    #[serde(rename = "automation.run")]
    AutomationRun,
    #[serde(rename = "automation.cancel")]
    AutomationCancel,
    #[serde(rename = "automation.proof")]
    AutomationProof,
    #[serde(rename = "automation.approve")]
    AutomationApprove,
    #[serde(rename = "automation.discard")]
    AutomationDiscard,
    #[serde(rename = "usage.token_activity")]
    UsageTokenActivity,
    #[serde(rename = "skills.list")]
    SkillsList,
    #[serde(rename = "plugins.state")]
    PluginsState,
    #[serde(rename = "project.files.list")]
    ProjectFilesList,
    #[serde(rename = "project.file.read")]
    ProjectFileRead,
    #[serde(rename = "project.file.write")]
    ProjectFileWrite,
    #[serde(rename = "agent.run.events.list")]
    AgentRunEventsList,
    #[serde(rename = "attention.list")]
    AttentionList,
    #[serde(rename = "manager.message.send")]
    ManagerMessageSend,
    #[serde(rename = "manager.plan.approve")]
    ManagerPlanApprove,
    #[serde(rename = "manager.plan.cancel")]
    ManagerPlanCancel,
    #[serde(rename = "manager.questions.answer")]
    ManagerQuestionsAnswer,
    #[serde(rename = "session.get")]
    SessionGet,
    #[serde(rename = "session.history.get")]
    SessionHistoryGet,
    #[serde(rename = "session.message.send")]
    SessionMessageSend,
    #[serde(rename = "agent.conversation.stop")]
    AgentConversationStop,
    #[serde(rename = "agents.list")]
    AgentsList,
    #[serde(rename = "agent.conversation.start")]
    AgentConversationStart,
    #[serde(rename = "runtime.input.send")]
    RuntimeInputSend,
    #[serde(rename = "runtime.interrupt")]
    RuntimeInterrupt,
    #[serde(rename = "runtime.stop")]
    RuntimeStop,
    #[serde(rename = "runtime.resize")]
    RuntimeResize,
    #[serde(rename = "runtime.output.get")]
    RuntimeOutputGet,
    #[serde(rename = "runtime.models.list")]
    RuntimeModelsList,
    #[serde(rename = "runtime.model.select")]
    RuntimeModelSelect,
    #[serde(rename = "computer.status")]
    ComputerStatus,
    #[serde(rename = "computer.snapshot")]
    ComputerSnapshot,
    #[serde(rename = "computer.input")]
    ComputerInput,
    #[serde(rename = "workspace.sessions.start")]
    WorkspaceSessionsStart,
    #[serde(rename = "workspace.session.start")]
    WorkspaceSessionStart,
    #[serde(rename = "project.git.commit")]
    ProjectGitCommit,
    #[serde(rename = "project.git.push")]
    ProjectGitPush,
    #[serde(rename = "project.git.checkout")]
    ProjectGitCheckout,
    #[serde(rename = "swarm.dashboards.list")]
    SwarmDashboardsList,
    #[serde(rename = "swarm.message.send")]
    SwarmMessageSend,
    #[serde(rename = "swarm.advance")]
    SwarmAdvance,
    #[serde(rename = "swarm.agent.restart")]
    SwarmAgentRestart,
    #[serde(rename = "proofcheck.workspaces.list")]
    ProofCheckWorkspacesList,
    #[serde(rename = "proofcheck.workspace.create")]
    ProofCheckWorkspaceCreate,
    #[serde(rename = "proofcheck.scan.start")]
    ProofCheckScanStart,
    #[serde(rename = "proofcheck.scan.cancel")]
    ProofCheckScanCancel,
    #[serde(rename = "proofcheck.triage.set")]
    ProofCheckTriageSet,
    #[serde(rename = "desktop.authenticate")]
    DesktopAuthenticate,
    #[serde(rename = "desktop.pairing.create")]
    DesktopPairingCreate,
    #[serde(rename = "client.pair")]
    ClientPair,
    #[serde(rename = "client.authenticate")]
    ClientAuthenticate,
    #[serde(rename = "voice.session.start")]
    VoiceSessionStart,
    #[serde(rename = "voice.session.audio")]
    VoiceSessionAudio,
    #[serde(rename = "voice.session.stop")]
    VoiceSessionStop,
    #[serde(rename = "voice.session.command")]
    VoiceSessionCommand,
}

impl Operation {
    pub const fn is_remote_api(self) -> bool {
        matches!(
            self,
            Self::ProjectsList
                | Self::WorkspacesList
                | Self::ProjectSessionsList
                | Self::ProjectGitStatus
                | Self::ProjectGitDiff
                | Self::ProjectFilesSearch
                | Self::ProviderStatusesList
                | Self::AutomationsState
                | Self::AutomationCreate
                | Self::AutomationUpdate
                | Self::AutomationEnable
                | Self::AutomationDelete
                | Self::AutomationRun
                | Self::AutomationCancel
                | Self::AutomationProof
                | Self::AutomationApprove
                | Self::AutomationDiscard
                | Self::UsageTokenActivity
                | Self::SkillsList
                | Self::PluginsState
                | Self::ProjectFilesList
                | Self::ProjectFileRead
                | Self::ProjectFileWrite
                | Self::AgentRunEventsList
                | Self::AttentionList
                | Self::ManagerMessageSend
                | Self::ManagerPlanApprove
                | Self::ManagerPlanCancel
                | Self::ManagerQuestionsAnswer
                | Self::SessionGet
                | Self::SessionHistoryGet
                | Self::SessionMessageSend
                | Self::AgentConversationStop
                | Self::AgentsList
                | Self::AgentConversationStart
                | Self::RuntimeInputSend
                | Self::RuntimeInterrupt
                | Self::RuntimeStop
                | Self::RuntimeResize
                | Self::RuntimeOutputGet
                | Self::RuntimeModelsList
                | Self::RuntimeModelSelect
                | Self::ComputerStatus
                | Self::ComputerSnapshot
                | Self::ComputerInput
                | Self::WorkspaceSessionsStart
                | Self::WorkspaceSessionStart
                | Self::ProjectGitCommit
                | Self::ProjectGitPush
                | Self::ProjectGitCheckout
                | Self::SwarmDashboardsList
                | Self::SwarmMessageSend
                | Self::SwarmAdvance
                | Self::SwarmAgentRestart
                | Self::ProofCheckWorkspacesList
                | Self::ProofCheckWorkspaceCreate
                | Self::ProofCheckScanStart
                | Self::ProofCheckScanCancel
                | Self::ProofCheckTriageSet
                | Self::VoiceSessionStart
                | Self::VoiceSessionAudio
                | Self::VoiceSessionStop
                | Self::VoiceSessionCommand
        )
    }

    pub const fn is_mutating(self) -> bool {
        matches!(
            self,
            Self::SessionMessageSend
                | Self::AgentConversationStart
                | Self::AgentConversationStop
                | Self::RuntimeInputSend
                | Self::RuntimeInterrupt
                | Self::RuntimeStop
                | Self::RuntimeResize
                | Self::RuntimeModelSelect
                | Self::ComputerInput
                | Self::ProjectFileWrite
                | Self::ManagerMessageSend
                | Self::AutomationCreate
                | Self::AutomationUpdate
                | Self::AutomationEnable
                | Self::AutomationDelete
                | Self::AutomationRun
                | Self::AutomationCancel
                | Self::AutomationApprove
                | Self::AutomationDiscard
                | Self::ManagerPlanApprove
                | Self::ManagerPlanCancel
                | Self::ManagerQuestionsAnswer
                | Self::WorkspaceSessionsStart
                | Self::WorkspaceSessionStart
                | Self::ProjectGitCommit
                | Self::ProjectGitPush
                | Self::ProjectGitCheckout
                | Self::SwarmMessageSend
                | Self::SwarmAdvance
                | Self::SwarmAgentRestart
                | Self::ProofCheckWorkspaceCreate
                | Self::ProofCheckScanStart
                | Self::ProofCheckScanCancel
                | Self::ProofCheckTriageSet
                | Self::VoiceSessionStart
                | Self::VoiceSessionAudio
                | Self::VoiceSessionStop
                | Self::VoiceSessionCommand
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind")]
pub enum WireEnvelope {
    #[serde(rename = "request")]
    Request(RequestEnvelope),
    #[serde(rename = "response")]
    Response(ResponseEnvelope),
    #[serde(rename = "error")]
    Error(ErrorEnvelope),
    #[serde(rename = "event")]
    Event(EventEnvelope),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RequestEnvelope {
    pub version: u16,
    pub id: String,
    pub operation: Operation,
    pub payload: Value,
}

impl RequestEnvelope {
    pub fn new(operation: Operation, payload: impl Serialize) -> RemoteResult<Self> {
        Ok(Self {
            version: PROTOCOL_VERSION,
            id: Uuid::new_v4().to_string(),
            operation,
            payload: serde_json::to_value(payload).map_err(|_| RemoteError::InvalidRequest)?,
        })
    }

    pub fn validate(&self) -> RemoteResult<()> {
        validate_version(self.version)?;
        validate_request_id(&self.id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResponseEnvelope {
    pub version: u16,
    pub id: String,
    pub operation: Operation,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ErrorEnvelope {
    pub version: u16,
    pub id: String,
    pub operation: Option<Operation>,
    pub error: RemoteError,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EventEnvelope {
    pub version: u16,
    pub id: String,
    pub sequence: Option<u64>,
    pub event_type: String,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub payload: Value,
}

impl From<DesktopEventEnvelope> for EventEnvelope {
    fn from(event: DesktopEventEnvelope) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            id: event.event_id,
            sequence: event.sequence,
            event_type: serde_json::to_value(event.event_type)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_else(|| "unknown".to_string()),
            project_id: event.project_id,
            session_id: event.session_id,
            conversation_id: event.conversation_id,
            payload: event.payload,
        }
    }
}

pub fn response(request: &RequestEnvelope, payload: impl Serialize) -> RemoteResult<WireEnvelope> {
    Ok(WireEnvelope::Response(ResponseEnvelope {
        version: PROTOCOL_VERSION,
        id: request.id.clone(),
        operation: request.operation,
        payload: serde_json::to_value(payload).map_err(|_| RemoteError::Internal)?,
    }))
}

pub fn error(request: &RequestEnvelope, remote_error: RemoteError) -> WireEnvelope {
    WireEnvelope::Error(ErrorEnvelope {
        version: PROTOCOL_VERSION,
        id: request.id.clone(),
        operation: Some(request.operation),
        error: remote_error,
    })
}

pub fn decode(bytes: &[u8]) -> RemoteResult<WireEnvelope> {
    if bytes.len() > MAX_MESSAGE_BYTES {
        return Err(RemoteError::MessageTooLarge);
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| RemoteError::InvalidRequest)?;
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or(RemoteError::MalformedPayload)?;
    if version != u64::from(PROTOCOL_VERSION) {
        return Err(RemoteError::UnsupportedProtocolVersion);
    }
    let envelope = serde_json::from_value(value).map_err(|_| RemoteError::MalformedPayload)?;
    if let WireEnvelope::Request(request) = &envelope {
        request.validate()?;
    }
    Ok(envelope)
}

fn validate_version(version: u16) -> RemoteResult<()> {
    if version == PROTOCOL_VERSION {
        Ok(())
    } else {
        Err(RemoteError::UnsupportedProtocolVersion)
    }
}

fn validate_request_id(id: &str) -> RemoteResult<()> {
    if id.len() > 128 || Uuid::parse_str(id).is_err() {
        Err(RemoteError::InvalidRequest)
    } else {
        Ok(())
    }
}

fn validate_bounded_text(value: &str, max_bytes: usize, allow_empty: bool) -> RemoteResult<()> {
    if value.len() > max_bytes
        || (!allow_empty && value.trim().is_empty())
        || value.chars().any(|character| {
            character == '\0'
                || (character.is_control()
                    && character != '\n'
                    && character != '\r'
                    && character != '\t')
        })
    {
        Err(RemoteError::InvalidRequest)
    } else {
        Ok(())
    }
}

pub(crate) fn validate_voice_session_id(session_id: &str) -> RemoteResult<()> {
    if session_id.is_empty()
        || session_id.len() > MAX_VOICE_SESSION_ID_BYTES
        || !session_id
            .bytes()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, b'_' | b'-'))
    {
        Err(RemoteError::InvalidRequest)
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSessionsListPayload {
    pub project_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationCreatePayload {
    pub draft: crate::automations::AutomationDraft,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationUpdatePayload {
    pub automation_id: String,
    pub draft: crate::automations::AutomationDraft,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationEnablePayload {
    pub automation_id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationIdPayload {
    pub automation_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRunIdPayload {
    pub run_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SkillsListPayload {
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSessionsStartPayload {
    pub workspace_configuration_id: String,
    pub columns: u16,
    pub rows: u16,
}

/// One saved pane, started on its own from a remote client.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSessionStartPayload {
    pub workspace_configuration_id: String,
    pub terminal_configuration_id: String,
    pub columns: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SwarmMessageSendPayload {
    pub workspace_configuration_id: String,
    pub recipient_agent_ids: Vec<String>,
    pub content: String,
    #[serde(default)]
    pub urgent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SwarmWorkspacePayload {
    pub workspace_configuration_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SwarmAgentRestartPayload {
    pub workspace_configuration_id: String,
    pub agent_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheckWorkspaceCreatePayload {
    pub project_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheckScanStartPayload {
    pub workspace_id: String,
    pub mode: crate::proofcheck::scan::ScanMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheckScanCancelPayload {
    pub scan_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheckTriageSetPayload {
    pub workspace_id: String,
    pub scan_id: String,
    pub finding_id: String,
    pub triage: crate::proofcheck::scan::Triage,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectGitStatusPayload {
    pub project_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectGitCommitPayload {
    pub project_id: String,
    pub message: String,
    #[serde(default = "default_true")]
    pub stage_all: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectGitCheckoutPayload {
    pub project_id: String,
    pub branch: String,
    #[serde(default)]
    pub create: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFilesSearchPayload {
    pub project_id: String,
    pub query: String,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFilePathPayload {
    pub project_id: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFileWritePayload {
    pub project_id: String,
    pub path: String,
    pub text: String,
    pub expected_modified_at: Option<u64>,
    #[serde(default)]
    pub expected_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManagerPlanApprovePayload {
    pub request_id: String,
    pub shared_folder_acknowledged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManagerMessageSendPayload {
    pub workspace_configuration_id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManagerPlanCancelPayload {
    pub request_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManagerQuestionsAnswerPayload {
    pub request_id: String,
    pub answers: Vec<crate::brain::UserAnswer>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunEventsPayload {
    pub run_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionTargetPayload {
    pub target: WireSessionTarget,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionMessageSendPayload {
    pub target: WireSessionTarget,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentConversationStopPayload {
    pub conversation_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    try_from = "AgentConversationStartPayloadWire"
)]
pub struct AgentConversationStartPayload {
    /// Existing Agent Mode callers provide a saved profile id. Code callers
    /// may omit it and choose a Desktop-installed provider directly.
    pub agent_id: Option<String>,
    pub provider_id: Option<String>,
    pub model_id: Option<String>,
    pub effort: Option<String>,
    pub project_id: Option<String>,
    /// Project-relative only. The Desktop resolves and validates it before
    /// launching the provider.
    pub working_directory: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AgentConversationStartPayloadWire {
    agent_id: Option<String>,
    provider_id: Option<String>,
    model_id: Option<String>,
    effort: Option<String>,
    project_id: Option<String>,
    working_directory: Option<String>,
    /// Agent Mode still validates this as required at the API boundary. Code
    /// threads may be created before their first prompt, so the wire field is
    /// optional for that mode.
    #[serde(default)]
    message: Option<String>,
}

impl TryFrom<AgentConversationStartPayloadWire> for AgentConversationStartPayload {
    type Error = String;

    fn try_from(value: AgentConversationStartPayloadWire) -> Result<Self, Self::Error> {
        let has_code_context = value.project_id.is_some();
        let has_code_options = value.provider_id.is_some()
            || value.model_id.is_some()
            || value.effort.is_some()
            || value.working_directory.is_some();
        if has_code_options && !has_code_context {
            return Err("Code conversation options require projectId.".to_string());
        }
        Ok(Self {
            agent_id: value.agent_id,
            provider_id: value.provider_id,
            model_id: value.model_id,
            effort: value.effort,
            project_id: value.project_id,
            working_directory: value.working_directory,
            message: value.message.unwrap_or_default(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSessionPayload {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInputSendPayload {
    pub session_id: String,
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeResizePayload {
    pub session_id: String,
    pub columns: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeModelSelectPayload {
    pub session_id: String,
    pub model_id: String,
    #[serde(default)]
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSessionStartPayload {
    pub assistant_name: String,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    #[serde(alias = "workspaceConfigurationId")]
    pub workspace_id: Option<String>,
}

impl VoiceSessionStartPayload {
    pub fn validate(&self) -> RemoteResult<()> {
        validate_bounded_text(&self.assistant_name, MAX_VOICE_ASSISTANT_NAME_BYTES, false)?;
        validate_bounded_text(&self.instructions, MAX_VOICE_INSTRUCTIONS_BYTES, true)?;
        if let Some(context) = &self.context {
            validate_bounded_text(context, MAX_VOICE_CONTEXT_BYTES, true)?;
        }
        if let Some(workspace_id) = &self.workspace_id {
            validate_bounded_text(workspace_id, MAX_VOICE_WORKSPACE_ID_BYTES, false)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSessionAudioPayload {
    pub session_id: String,
    pub audio_base64: String,
}

impl VoiceSessionAudioPayload {
    pub fn validate(&self) -> RemoteResult<()> {
        validate_voice_session_id(&self.session_id)?;
        if self.audio_base64.is_empty() || self.audio_base64.len() > MAX_VOICE_AUDIO_BASE64_BYTES {
            return Err(RemoteError::MessageTooLarge);
        }
        let decoded = self.decode_audio()?;
        if decoded.is_empty() || decoded.len() % 2 != 0 {
            return Err(RemoteError::InvalidRequest);
        }
        if decoded.len() > MAX_VOICE_AUDIO_RAW_BYTES {
            return Err(RemoteError::MessageTooLarge);
        }
        Ok(())
    }

    pub fn decode_audio(&self) -> RemoteResult<Vec<u8>> {
        base64::engine::general_purpose::STANDARD
            .decode(self.audio_base64.as_bytes())
            .map_err(|_| RemoteError::InvalidRequest)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSessionStopPayload {
    pub session_id: String,
}

impl VoiceSessionStopPayload {
    pub fn validate(&self) -> RemoteResult<()> {
        validate_voice_session_id(&self.session_id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSessionCommandPayload {
    pub session_id: String,
    pub event: Value,
}

impl VoiceSessionCommandPayload {
    pub fn validate(&self) -> RemoteResult<()> {
        validate_voice_session_id(&self.session_id)?;
        let Value::Object(event) = &self.event else {
            return Err(RemoteError::MalformedPayload);
        };
        let event_type = event
            .get("type")
            .and_then(Value::as_str)
            .ok_or(RemoteError::MalformedPayload)?;
        if !matches!(
            event_type,
            "session.commentary.append"
                | "session.thinking.append"
                | "session.instructions.append"
                | "response.item.create"
                | "response.create"
                | "session.input_audio.mute"
                | "session.input_audio.unmute"
                | "session.close"
        ) {
            return Err(RemoteError::UnsupportedOperation);
        }
        if serde_json::to_vec(&self.event)
            .map_err(|_| RemoteError::MalformedPayload)?
            .len()
            > MAX_VOICE_COMMAND_BYTES
        {
            return Err(RemoteError::MessageTooLarge);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSessionStartedPayload {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSessionActionPayload {
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ComputerInputPayload {
    pub action: ComputerInputAction,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ComputerInputAction {
    Tap {
        snapshot_id: String,
        x: f64,
        y: f64,
    },
    DoubleClick {
        snapshot_id: String,
        x: f64,
        y: f64,
    },
    RightClick {
        snapshot_id: String,
        x: f64,
        y: f64,
    },
    Scroll {
        snapshot_id: String,
        x: f64,
        y: f64,
        direction: ComputerScrollDirection,
        amount: u8,
    },
    TypeText {
        text: String,
    },
    Key {
        key: ComputerKey,
    },
    Hotkey {
        modifiers: Vec<ComputerModifier>,
        key: ComputerKey,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ComputerScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

impl ComputerScrollDirection {
    pub const fn as_driver_name(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ComputerModifier {
    Cmd,
    Shift,
    Option,
    Ctrl,
}

impl ComputerModifier {
    pub const fn as_driver_name(self) -> &'static str {
        match self {
            Self::Cmd => "cmd",
            Self::Shift => "shift",
            Self::Option => "option",
            Self::Ctrl => "ctrl",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ComputerKey {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    #[serde(rename = "0")]
    Digit0,
    #[serde(rename = "1")]
    Digit1,
    #[serde(rename = "2")]
    Digit2,
    #[serde(rename = "3")]
    Digit3,
    #[serde(rename = "4")]
    Digit4,
    #[serde(rename = "5")]
    Digit5,
    #[serde(rename = "6")]
    Digit6,
    #[serde(rename = "7")]
    Digit7,
    #[serde(rename = "8")]
    Digit8,
    #[serde(rename = "9")]
    Digit9,
    Return,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Space,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
}

impl ComputerKey {
    pub const fn as_driver_name(self) -> &'static str {
        match self {
            Self::A => "a",
            Self::B => "b",
            Self::C => "c",
            Self::D => "d",
            Self::E => "e",
            Self::F => "f",
            Self::G => "g",
            Self::H => "h",
            Self::I => "i",
            Self::J => "j",
            Self::K => "k",
            Self::L => "l",
            Self::M => "m",
            Self::N => "n",
            Self::O => "o",
            Self::P => "p",
            Self::Q => "q",
            Self::R => "r",
            Self::S => "s",
            Self::T => "t",
            Self::U => "u",
            Self::V => "v",
            Self::W => "w",
            Self::X => "x",
            Self::Y => "y",
            Self::Z => "z",
            Self::Digit0 => "0",
            Self::Digit1 => "1",
            Self::Digit2 => "2",
            Self::Digit3 => "3",
            Self::Digit4 => "4",
            Self::Digit5 => "5",
            Self::Digit6 => "6",
            Self::Digit7 => "7",
            Self::Digit8 => "8",
            Self::Digit9 => "9",
            Self::Return => "return",
            Self::Tab => "tab",
            Self::Escape => "escape",
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
            Self::Space => "space",
            Self::Delete => "delete",
            Self::Home => "home",
            Self::End => "end",
            Self::PageUp => "pageup",
            Self::PageDown => "pagedown",
            Self::F1 => "f1",
            Self::F2 => "f2",
            Self::F3 => "f3",
            Self::F4 => "f4",
            Self::F5 => "f5",
            Self::F6 => "f6",
            Self::F7 => "f7",
            Self::F8 => "f8",
            Self::F9 => "f9",
            Self::F10 => "f10",
            Self::F11 => "f11",
            Self::F12 => "f12",
        }
    }
}

/// Wire ids are intentionally not a stringly typed field. A runtime session,
/// AgentRunRecord, and Agent Mode conversation can never be confused by a
/// caller that deserializes this value correctly.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireSessionTarget {
    RuntimeSession { id: String },
    AgentRun { id: String },
    AgentConversation { id: String },
}

impl From<SessionTarget> for WireSessionTarget {
    fn from(target: SessionTarget) -> Self {
        match target {
            SessionTarget::RuntimeSession(id) => Self::RuntimeSession { id },
            SessionTarget::AgentRun(id) => Self::AgentRun { id },
            SessionTarget::AgentConversation(id) => Self::AgentConversation { id },
        }
    }
}

impl From<WireSessionTarget> for SessionTarget {
    fn from(target: WireSessionTarget) -> Self {
        match target {
            WireSessionTarget::RuntimeSession { id } => Self::RuntimeSession(id),
            WireSessionTarget::AgentRun { id } => Self::AgentRun(id),
            WireSessionTarget::AgentConversation { id } => Self::AgentConversation(id),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopStatusPayload {
    pub online: bool,
    pub connected_at: Option<u64>,
    pub last_seen_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PairingCredentialPayload {
    pub credential: String,
    pub expires_at: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_round_trips_with_version_and_uuid() {
        let request = RequestEnvelope::new(Operation::ProjectsList, serde_json::json!({})).unwrap();
        let encoded = serde_json::to_vec(&WireEnvelope::Request(request.clone())).unwrap();
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, WireEnvelope::Request(request));
        assert!(serde_json::from_slice::<Value>(&encoded)
            .unwrap()
            .get("kind")
            .is_some());
    }

    #[test]
    fn unsupported_version_is_rejected_before_payload_deserialization() {
        let error =
            decode(br#"{"version":99,"kind":"request","id":"x","operation":"ping","payload":{}}"#)
                .unwrap_err();
        assert_eq!(error, RemoteError::UnsupportedProtocolVersion);
    }

    #[test]
    fn malformed_payload_and_unknown_operation_are_safe_errors() {
        assert_eq!(
            decode(br#"not json"#).unwrap_err(),
            RemoteError::InvalidRequest
        );
        assert_eq!(
            decode(br#"{"version":1,"kind":"request","id":"00000000-0000-0000-0000-000000000001","operation":"nope","payload":{}}"#).unwrap_err(),
            RemoteError::MalformedPayload
        );
    }

    #[test]
    fn session_target_namespaces_are_explicit_on_the_wire() {
        let target = WireSessionTarget::AgentConversation {
            id: "acv_1".to_string(),
        };
        assert_eq!(
            serde_json::to_value(target).unwrap(),
            serde_json::json!({"kind":"agent_conversation","id":"acv_1"})
        );
    }

    #[test]
    fn errors_never_serialize_sensitive_detail() {
        let request = RequestEnvelope::new(Operation::ProjectsList, serde_json::json!({})).unwrap();
        let encoded = serde_json::to_string(&error(&request, RemoteError::Internal)).unwrap();
        assert!(encoded.contains("internal"));
        assert!(!encoded.contains("/Users/"));
        assert!(!encoded.contains("secret"));
    }

    #[test]
    fn runtime_controls_and_output_replay_have_explicit_wire_names() {
        for operation in [
            Operation::RuntimeInputSend,
            Operation::RuntimeInterrupt,
            Operation::RuntimeStop,
            Operation::RuntimeResize,
        ] {
            assert!(operation.is_remote_api());
            assert!(operation.is_mutating());
        }
        let encoded = serde_json::to_string(&Operation::RuntimeInputSend).unwrap();
        assert_eq!(encoded, "\"runtime.input.send\"");
        assert!(Operation::RuntimeOutputGet.is_remote_api());
        assert!(!Operation::RuntimeOutputGet.is_mutating());
        assert_eq!(
            serde_json::to_string(&Operation::RuntimeOutputGet).unwrap(),
            "\"runtime.output.get\""
        );
        assert!(Operation::RuntimeModelsList.is_remote_api());
        assert!(!Operation::RuntimeModelsList.is_mutating());
        assert!(Operation::RuntimeModelSelect.is_remote_api());
        assert!(Operation::RuntimeModelSelect.is_mutating());
        assert_eq!(
            serde_json::to_string(&Operation::RuntimeModelsList).unwrap(),
            "\"runtime.models.list\""
        );
        assert_eq!(
            serde_json::to_string(&Operation::RuntimeModelSelect).unwrap(),
            "\"runtime.model.select\""
        );
        let selection: RuntimeModelSelectPayload = serde_json::from_value(serde_json::json!({
            "sessionId": "sess_one",
            "modelId": "gpt-6-astra"
        }))
        .unwrap();
        assert_eq!(selection.session_id, "sess_one");
        assert_eq!(selection.model_id, "gpt-6-astra");
        assert_eq!(selection.effort, None);
        let selection_with_effort: RuntimeModelSelectPayload =
            serde_json::from_value(serde_json::json!({
                "sessionId": "sess_one",
                "modelId": "gpt-6-astra",
                "effort": "high"
            }))
            .unwrap();
        assert_eq!(selection_with_effort.effort.as_deref(), Some("high"));
        assert!(
            serde_json::from_value::<RuntimeModelSelectPayload>(serde_json::json!({
                "sessionId": "sess_one",
                "modelId": "gpt-6-astra",
                "data": "\r"
            }))
            .is_err()
        );
        for operation in [
            Operation::ProjectGitStatus,
            Operation::ProjectGitDiff,
            Operation::ProjectFilesSearch,
            Operation::ProviderStatusesList,
            Operation::AttentionList,
            Operation::ManagerMessageSend,
            Operation::ManagerPlanApprove,
            Operation::ManagerPlanCancel,
            Operation::ManagerQuestionsAnswer,
        ] {
            assert!(operation.is_remote_api());
        }
        assert!(Operation::ManagerPlanApprove.is_mutating());
        assert_eq!(
            serde_json::to_string(&Operation::ManagerMessageSend).unwrap(),
            "\"manager.message.send\""
        );
        assert!(Operation::ManagerMessageSend.is_mutating());
        assert!(Operation::ManagerQuestionsAnswer.is_mutating());
    }

    #[test]
    fn agent_conversation_stop_is_a_typed_remote_mutation() {
        assert!(Operation::AgentsList.is_remote_api());
        assert!(!Operation::AgentsList.is_mutating());
        assert!(Operation::AgentConversationStart.is_remote_api());
        assert!(Operation::AgentConversationStart.is_mutating());
        assert_eq!(
            serde_json::to_string(&Operation::AgentsList).unwrap(),
            "\"agents.list\""
        );
        assert_eq!(
            serde_json::to_string(&Operation::AgentConversationStart).unwrap(),
            "\"agent.conversation.start\""
        );
        assert!(
            serde_json::from_value::<AgentConversationStartPayload>(serde_json::json!({
                "agentId": "a", "message": "hello", "providerId": "override"
            }))
            .is_err()
        );
        assert!(Operation::AgentConversationStop.is_remote_api());
        assert!(Operation::AgentConversationStop.is_mutating());
        assert_eq!(
            serde_json::to_string(&Operation::AgentConversationStop).unwrap(),
            "\"agent.conversation.stop\""
        );

        let payload = AgentConversationStopPayload {
            conversation_id: "acv_one".into(),
        };
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            serde_json::json!({"conversationId":"acv_one"})
        );
    }

    #[test]
    fn code_conversation_start_allows_an_empty_first_turn() {
        let payload: AgentConversationStartPayload = serde_json::from_value(serde_json::json!({
            "providerId": "claude-code",
            "projectId": "project_proofstack",
            "workingDirectory": ""
        }))
        .unwrap();

        assert_eq!(payload.project_id.as_deref(), Some("project_proofstack"));
        assert_eq!(payload.message, "");
    }

    #[test]
    fn workspace_listing_and_start_are_forwarded_with_start_as_a_mutation() {
        assert!(Operation::WorkspacesList.is_remote_api());
        assert!(!Operation::WorkspacesList.is_mutating());
        assert_eq!(
            serde_json::to_string(&Operation::WorkspacesList).unwrap(),
            "\"workspaces.list\""
        );
        assert!(Operation::WorkspaceSessionsStart.is_remote_api());
        assert!(Operation::WorkspaceSessionsStart.is_mutating());
        assert!(Operation::WorkspaceSessionStart.is_remote_api());
        assert!(Operation::WorkspaceSessionStart.is_mutating());
        assert_eq!(
            serde_json::to_string(&Operation::WorkspaceSessionStart).unwrap(),
            "\"workspace.session.start\""
        );
        let single = WorkspaceSessionStartPayload {
            workspace_configuration_id: "ws_one".into(),
            terminal_configuration_id: "term_one".into(),
            columns: 100,
            rows: 30,
        };
        assert_eq!(
            serde_json::to_value(single).unwrap(),
            serde_json::json!({
                "workspaceConfigurationId": "ws_one",
                "terminalConfigurationId": "term_one",
                "columns": 100,
                "rows": 30
            })
        );
        let payload = WorkspaceSessionsStartPayload {
            workspace_configuration_id: "ws_one".into(),
            columns: 100,
            rows: 30,
        };
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            serde_json::json!({
                "workspaceConfigurationId": "ws_one",
                "columns": 100,
                "rows": 30
            })
        );
    }

    #[test]
    fn product_controls_are_remote_and_mutation_classification_is_explicit() {
        for operation in [
            Operation::SwarmDashboardsList,
            Operation::ProofCheckWorkspacesList,
        ] {
            assert!(operation.is_remote_api());
            assert!(!operation.is_mutating());
        }
        for operation in [
            Operation::SwarmMessageSend,
            Operation::SwarmAdvance,
            Operation::SwarmAgentRestart,
            Operation::ProofCheckWorkspaceCreate,
            Operation::ProofCheckScanStart,
            Operation::ProofCheckScanCancel,
            Operation::ProofCheckTriageSet,
        ] {
            assert!(operation.is_remote_api());
            assert!(operation.is_mutating());
        }
        assert_eq!(
            serde_json::to_string(&Operation::SwarmMessageSend).unwrap(),
            "\"swarm.message.send\""
        );
        assert_eq!(
            serde_json::to_string(&Operation::ProofCheckTriageSet).unwrap(),
            "\"proofcheck.triage.set\""
        );
    }

    #[test]
    fn computer_control_wire_is_typed_and_input_is_the_only_mutation() {
        for operation in [Operation::ComputerStatus, Operation::ComputerSnapshot] {
            assert!(operation.is_remote_api());
            assert!(!operation.is_mutating());
        }
        assert!(Operation::ComputerInput.is_remote_api());
        assert!(Operation::ComputerInput.is_mutating());
        assert_eq!(
            serde_json::to_string(&Operation::ComputerSnapshot).unwrap(),
            "\"computer.snapshot\""
        );

        let payload = ComputerInputPayload {
            action: ComputerInputAction::Hotkey {
                modifiers: vec![ComputerModifier::Cmd, ComputerModifier::Shift],
                key: ComputerKey::P,
            },
        };
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            serde_json::json!({
                "action": {
                    "kind": "hotkey",
                    "modifiers": ["cmd", "shift"],
                    "key": "p"
                }
            })
        );

        let point = ComputerInputPayload {
            action: ComputerInputAction::RightClick {
                snapshot_id: "snap_1".into(),
                x: 25.0,
                y: 50.0,
            },
        };
        assert_eq!(
            serde_json::to_value(point).unwrap()["action"]["snapshotId"],
            "snap_1"
        );
    }

    #[test]
    fn automation_and_read_parity_operations_have_exact_v1_names() {
        for operation in [
            Operation::AutomationsState,
            Operation::AutomationProof,
            Operation::UsageTokenActivity,
            Operation::SkillsList,
            Operation::PluginsState,
        ] {
            assert!(operation.is_remote_api());
            assert!(!operation.is_mutating());
        }
        for operation in [
            Operation::AutomationCreate,
            Operation::AutomationUpdate,
            Operation::AutomationEnable,
            Operation::AutomationDelete,
            Operation::AutomationRun,
            Operation::AutomationCancel,
            Operation::AutomationApprove,
            Operation::AutomationDiscard,
        ] {
            assert!(operation.is_remote_api());
            assert!(operation.is_mutating());
        }
        assert_eq!(
            serde_json::to_string(&Operation::AutomationsState).unwrap(),
            "\"automations.state\""
        );
        assert_eq!(
            serde_json::to_string(&Operation::AutomationCreate).unwrap(),
            "\"automation.create\""
        );
        assert_eq!(
            serde_json::to_string(&Operation::AutomationProof).unwrap(),
            "\"automation.proof\""
        );
        assert_eq!(
            serde_json::to_string(&Operation::UsageTokenActivity).unwrap(),
            "\"usage.token_activity\""
        );
        assert_eq!(
            serde_json::to_string(&Operation::SkillsList).unwrap(),
            "\"skills.list\""
        );
        assert_eq!(
            serde_json::to_string(&Operation::PluginsState).unwrap(),
            "\"plugins.state\""
        );

        let enable = AutomationEnablePayload {
            automation_id: "auto_one".into(),
            enabled: false,
        };
        assert_eq!(
            serde_json::to_value(enable).unwrap(),
            serde_json::json!({"automationId":"auto_one","enabled":false})
        );
        let skills = SkillsListPayload {
            project_id: Some("prj_one".into()),
        };
        assert_eq!(
            serde_json::to_value(skills).unwrap(),
            serde_json::json!({"projectId":"prj_one"})
        );
    }

    #[test]
    fn voice_operations_and_payloads_have_stable_camel_case_names() {
        for operation in [
            Operation::VoiceSessionStart,
            Operation::VoiceSessionAudio,
            Operation::VoiceSessionStop,
            Operation::VoiceSessionCommand,
        ] {
            assert!(operation.is_remote_api());
            assert!(operation.is_mutating());
        }
        assert_eq!(
            serde_json::to_string(&Operation::VoiceSessionStart).unwrap(),
            "\"voice.session.start\""
        );
        assert_eq!(
            serde_json::to_string(&Operation::VoiceSessionCommand).unwrap(),
            "\"voice.session.command\""
        );

        let start = VoiceSessionStartPayload {
            assistant_name: "FlagForge AI".into(),
            instructions: "Be concise.".into(),
            context: Some("Focused workspace".into()),
            workspace_id: Some("ws_one".into()),
        };
        assert_eq!(
            serde_json::to_value(start).unwrap(),
            serde_json::json!({
                "assistantName": "FlagForge AI",
                "instructions": "Be concise.",
                "context": "Focused workspace",
                "workspaceId": "ws_one"
            })
        );
    }

    #[test]
    fn voice_audio_validation_enforces_session_and_pcm16_limits() {
        let audio = base64::engine::general_purpose::STANDARD.encode(vec![0u8; 16 * 1024]);
        let payload = VoiceSessionAudioPayload {
            session_id: "sess_live_1".into(),
            audio_base64: audio,
        };
        assert!(payload.validate().is_ok());

        let odd_pcm = VoiceSessionAudioPayload {
            session_id: "sess_live_1".into(),
            audio_base64: "AQ==".into(),
        };
        assert_eq!(odd_pcm.validate(), Err(RemoteError::InvalidRequest));

        let invalid_session = VoiceSessionAudioPayload {
            session_id: "sess/live".into(),
            audio_base64: "AAAA".into(),
        };
        assert_eq!(invalid_session.validate(), Err(RemoteError::InvalidRequest));

        let oversized_base64 = VoiceSessionAudioPayload {
            session_id: "sess_live_1".into(),
            audio_base64: "A".repeat(MAX_VOICE_AUDIO_BASE64_BYTES + 1),
        };
        assert_eq!(
            oversized_base64.validate(),
            Err(RemoteError::MessageTooLarge)
        );
    }

    #[test]
    fn voice_command_validation_is_allowlisted_and_bounded() {
        let allowed = VoiceSessionCommandPayload {
            session_id: "sess_live_1".into(),
            event: serde_json::json!({
                "type": "response.create",
                "response": {"modalities": ["audio"]}
            }),
        };
        assert!(allowed.validate().is_ok());
        assert_eq!(
            serde_json::to_value(&allowed).unwrap()["sessionId"],
            "sess_live_1"
        );

        let unknown = VoiceSessionCommandPayload {
            session_id: "sess_live_1".into(),
            event: serde_json::json!({"type": "computer.click"}),
        };
        assert_eq!(unknown.validate(), Err(RemoteError::UnsupportedOperation));

        let oversized = VoiceSessionCommandPayload {
            session_id: "sess_live_1".into(),
            event: serde_json::json!({
                "type": "session.commentary.append",
                "text": "x".repeat(MAX_VOICE_COMMAND_BYTES)
            }),
        };
        assert_eq!(oversized.validate(), Err(RemoteError::MessageTooLarge));
    }
}
