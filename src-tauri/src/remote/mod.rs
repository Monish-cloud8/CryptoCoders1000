//! Remote-ready, transport-neutral backend surface.
//!
//! This module owns DTOs, stable errors, in-process events, and the outbound
//! relay adapter. Tauri commands remain outside the relay request path.

pub mod api;
pub mod device_registry;
pub mod diagnostics;
pub mod direct_server;
pub mod errors;
pub mod events;
pub mod identity;
pub mod live_voice;
pub mod protocol;
pub mod relay_client;
pub mod relay_v2;
pub mod router;
pub mod secure_channel;
pub mod supervisor;
pub mod types;

pub use api::RemoteApi;
pub use errors::{RemoteError, RemoteResult};
pub use events::{EventEnvelope, EventHub, EventSubscription, EventType};
pub use protocol::{Operation, WireEnvelope};
pub use types::{
    AgentEventSummary, AgentProviderInfo, AgentRunSummary, Conversation, ConversationMessage,
    ConversationMessageRole, ProjectSessionList, ProjectSummary, RemoteAttentionItem,
    RemoteAttentionOption, RemoteProofCheckFinding, RemoteProofCheckProfile, RemoteProofCheckScan,
    RemoteProofCheckWorkspace, RemoteSwarmAgent, RemoteSwarmDashboard, RemoteSwarmMessage,
    RemoteSwarmRun, RemoteSwarmTask, RemoteWorkspaceLayout, RemoteWorkspaceSummary,
    RemoteWorkspaceTerminal, RuntimeSessionSummary, SessionDetail, SessionKind, SessionTarget,
};
