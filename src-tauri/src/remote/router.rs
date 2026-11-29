//! Transport-neutral request admission, idempotency, and product dispatch.
//!
//! Socket transports authenticate a peer, then hand product requests to this
//! router. Keeping mutation admission and the in-flight budget here lets relay
//! reconnects — and future direct/relay failover — share the same dedupe state.

use super::api::RemoteApi;
use super::errors::{RemoteError, RemoteResult};
use super::live_voice::LiveVoiceManager;
use super::protocol::{self, Operation, RequestEnvelope, WireEnvelope};
use super::types::{SessionDetail, SessionTarget};
use serde::de::DeserializeOwned;
use serde_json::json;
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const MAX_IN_FLIGHT_REQUESTS: usize = 128;
const RECENT_MUTATION_CAPACITY: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RemoteTransportKind {
    Relay,
    #[allow(dead_code)]
    Direct,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteRequestContext {
    pub transport: RemoteTransportKind,
    pub peer_id: Option<String>,
}

impl RemoteRequestContext {
    pub(crate) fn relay() -> Self {
        Self {
            transport: RemoteTransportKind::Relay,
            peer_id: None,
        }
    }

    pub(crate) fn direct(peer_id: String) -> Self {
        Self {
            transport: RemoteTransportKind::Direct,
            peer_id: Some(peer_id),
        }
    }
}

#[derive(Default)]
pub(crate) struct RemoteRouter {
    in_flight: AtomicUsize,
    mutations: MutationCache,
}

pub(crate) enum RequestAdmission {
    Dispatch(DispatchPermit),
    Immediate(WireEnvelope),
    Drop,
}

pub(crate) struct DispatchPermit {
    mutation_id: Option<String>,
}

impl RemoteRouter {
    pub(crate) fn admit(&self, request: &RequestEnvelope) -> RequestAdmission {
        // GPT-Live audio is intentionally best-effort and has no response or
        // mutation replay entry, even though the operation is mutating.
        if request.operation == Operation::VoiceSessionAudio {
            return if self.try_acquire() {
                RequestAdmission::Dispatch(DispatchPermit { mutation_id: None })
            } else {
                RequestAdmission::Drop
            };
        }

        if !request.operation.is_remote_api() {
            return RequestAdmission::Immediate(protocol::error(
                request,
                RemoteError::UnsupportedOperation,
            ));
        }

        self.admit_checked(request, request.operation.is_mutating())
    }

    pub(crate) fn admit_direct_maintenance_mutation(
        &self,
        request: &RequestEnvelope,
    ) -> RequestAdmission {
        if request.operation != Operation::DesktopPairingCreate {
            return RequestAdmission::Immediate(protocol::error(
                request,
                RemoteError::UnsupportedOperation,
            ));
        }
        self.admit_checked(request, true)
    }

    fn admit_checked(&self, request: &RequestEnvelope, mutating: bool) -> RequestAdmission {
        let mutation_id = if mutating {
            match self.mutations.start(&request.id) {
                MutationStart::Cached(response) => {
                    return RequestAdmission::Immediate(response);
                }
                MutationStart::Duplicate => {
                    return RequestAdmission::Immediate(protocol::error(
                        request,
                        RemoteError::DuplicateRequest,
                    ));
                }
                MutationStart::New => Some(request.id.clone()),
            }
        } else {
            None
        };

        if !self.try_acquire() {
            let response = protocol::error(request, RemoteError::RateLimited);
            if let Some(id) = mutation_id {
                self.mutations.finish(&id, response.clone());
            }
            return RequestAdmission::Immediate(response);
        }

        RequestAdmission::Dispatch(DispatchPermit { mutation_id })
    }

    pub(crate) async fn dispatch(
        &self,
        app: &tauri::AppHandle,
        api: &RemoteApi,
        voice: &Arc<LiveVoiceManager>,
        context: &RemoteRequestContext,
        request: &RequestEnvelope,
    ) -> WireEnvelope {
        // The current relay authorizes at the room boundary. The context is
        // carried now so a direct transport can add peer-aware policy without
        // changing product operation signatures later.
        let _ = (context.transport, context.peer_id.as_deref());
        dispatch_request(app, api, voice, request).await
    }

    pub(crate) fn finish(&self, permit: DispatchPermit, response: Option<&WireEnvelope>) {
        self.in_flight.fetch_sub(1, Ordering::AcqRel);
        if let (Some(id), Some(response)) = (permit.mutation_id, response) {
            self.mutations.finish(&id, response.clone());
        }
    }

    fn try_acquire(&self) -> bool {
        if self.in_flight.fetch_add(1, Ordering::AcqRel) >= MAX_IN_FLIGHT_REQUESTS {
            self.in_flight.fetch_sub(1, Ordering::AcqRel);
            false
        } else {
            true
        }
    }
}

#[derive(Default)]
struct MutationCache {
    state: Mutex<MutationCacheState>,
}

#[derive(Default)]
struct MutationCacheState {
    completed: VecDeque<(String, WireEnvelope)>,
    in_flight: HashSet<String>,
}

enum MutationStart {
    New,
    Duplicate,
    Cached(WireEnvelope),
}

impl MutationCache {
    fn start(&self, id: &str) -> MutationStart {
        self.state
            .lock()
            .map(|mut state| {
                if let Some((_, response)) = state.completed.iter().find(|(key, _)| key == id) {
                    return MutationStart::Cached(response.clone());
                }
                if !state.in_flight.insert(id.to_string()) {
                    MutationStart::Duplicate
                } else {
                    MutationStart::New
                }
            })
            .unwrap_or(MutationStart::Duplicate)
    }

    fn finish(&self, id: &str, response: WireEnvelope) {
        if let Ok(mut state) = self.state.lock() {
            state.in_flight.remove(id);
            state.completed.push_back((id.to_string(), response));
            while state.completed.len() > RECENT_MUTATION_CAPACITY {
                state.completed.pop_front();
            }
        }
    }
}

async fn dispatch_request(
    app: &tauri::AppHandle,
    api: &RemoteApi,
    voice: &Arc<LiveVoiceManager>,
    request: &RequestEnvelope,
) -> WireEnvelope {
    if !matches!(
        request.operation,
        Operation::RuntimeStop
            | Operation::RuntimeInterrupt
            | Operation::ManagerPlanCancel
            | Operation::AgentConversationStop
            | Operation::AutomationCancel
    ) && crate::auth::require_pro(app).await.is_err()
    {
        return protocol::error(request, RemoteError::PermissionDenied);
    }
    let result = match request.operation {
        Operation::ProjectsList => api
            .list_projects()
            .await
            .and_then(|value| serde_json::to_value(value).map_err(|_| RemoteError::Internal)),
        Operation::WorkspacesList => api
            .list_workspaces()
            .await
            .and_then(|value| serde_json::to_value(value).map_err(|_| RemoteError::Internal)),
        Operation::ProjectSessionsList => {
            let payload = parse_payload::<protocol::ProjectSessionsListPayload>(request);
            match payload {
                Ok(payload) => api
                    .list_project_sessions(&payload.project_id)
                    .await
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Err(error) => Err(error),
            }
        }
        Operation::ProjectGitStatus => {
            let payload = parse_payload::<protocol::ProjectGitStatusPayload>(request);
            match payload {
                Ok(payload) => api
                    .get_project_git_status(&payload.project_id)
                    .await
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Err(error) => Err(error),
            }
        }
        Operation::ProjectGitDiff => {
            let payload = parse_payload::<protocol::ProjectGitStatusPayload>(request);
            match payload {
                Ok(payload) => api
                    .get_project_git_diff(&payload.project_id)
                    .await
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Err(error) => Err(error),
            }
        }
        Operation::ProjectGitCommit => {
            let payload = parse_payload::<protocol::ProjectGitCommitPayload>(request);
            match payload {
                Ok(payload) if !payload.project_id.is_empty() => api
                    .git_commit(&payload.project_id, &payload.message, payload.stage_all)
                    .await
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::ProjectGitPush => {
            let payload = parse_payload::<protocol::ProjectGitStatusPayload>(request);
            match payload {
                Ok(payload) if !payload.project_id.is_empty() => {
                    api.git_push(&payload.project_id).await.and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    })
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::ProjectGitCheckout => {
            let payload = parse_payload::<protocol::ProjectGitCheckoutPayload>(request);
            match payload {
                Ok(payload) if !payload.project_id.is_empty() => api
                    .git_checkout(&payload.project_id, &payload.branch, payload.create)
                    .await
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::ProjectFilesSearch => {
            let payload = parse_payload::<protocol::ProjectFilesSearchPayload>(request);
            match payload {
                Ok(payload) => api
                    .search_project_files(&payload.project_id, &payload.query, payload.limit)
                    .await
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Err(error) => Err(error),
            }
        }
        Operation::ProviderStatusesList => api
            .list_provider_statuses()
            .await
            .and_then(|value| serde_json::to_value(value).map_err(|_| RemoteError::Internal)),
        Operation::AutomationsState => crate::automations_state(app.clone())
            .map(super::api::automations_state_dto)
            .map_err(|_| RemoteError::Internal)
            .and_then(|value| serde_json::to_value(value).map_err(|_| RemoteError::Internal)),
        Operation::AutomationCreate => {
            let payload = parse_payload::<protocol::AutomationCreatePayload>(request);
            match payload {
                Ok(payload) => crate::create_automation(app.clone(), payload.draft)
                    .map(|record| super::api::automation_record_dto(&record))
                    .map_err(|error| map_automation_command_error(&error))
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Err(error) => Err(error),
            }
        }
        Operation::AutomationUpdate => {
            let payload = parse_payload::<protocol::AutomationUpdatePayload>(request);
            match payload {
                Ok(payload) if !payload.automation_id.is_empty() => {
                    crate::update_automation(app.clone(), payload.automation_id, payload.draft)
                        .map(|record| super::api::automation_record_dto(&record))
                        .map_err(|error| map_automation_command_error(&error))
                        .and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        })
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::AutomationEnable => {
            let payload = parse_payload::<protocol::AutomationEnablePayload>(request);
            match payload {
                Ok(payload) if !payload.automation_id.is_empty() => crate::set_automation_enabled(
                    app.clone(),
                    payload.automation_id,
                    payload.enabled,
                )
                .map(|record| super::api::automation_record_dto(&record))
                .map_err(|error| map_automation_command_error(&error))
                .and_then(|value| serde_json::to_value(value).map_err(|_| RemoteError::Internal)),
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::AutomationDelete => {
            let payload = parse_payload::<protocol::AutomationIdPayload>(request);
            match payload {
                Ok(payload) if !payload.automation_id.is_empty() => {
                    crate::delete_automation(app.clone(), payload.automation_id)
                        .map(|_| json!({ "ok": true }))
                        .map_err(|error| map_automation_command_error(&error))
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::AutomationRun => {
            let payload = parse_payload::<protocol::AutomationIdPayload>(request);
            match payload {
                Ok(payload) if !payload.automation_id.is_empty() => {
                    crate::run_automation_now(app.clone(), payload.automation_id)
                        .await
                        .map(|run| super::api::automation_run_dto(&run))
                        .map_err(|error| map_automation_command_error(&error))
                        .and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        })
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::AutomationCancel => {
            let payload = parse_payload::<protocol::AutomationRunIdPayload>(request);
            match payload {
                Ok(payload) if !payload.run_id.is_empty() => {
                    crate::cancel_automation_run(app.clone(), payload.run_id)
                        .map(|_| json!({ "ok": true }))
                        .map_err(|error| map_automation_command_error(&error))
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::AutomationProof => {
            let payload = parse_payload::<protocol::AutomationRunIdPayload>(request);
            match payload {
                Ok(payload) if !payload.run_id.is_empty() => {
                    crate::automation_run_proof(app.clone(), payload.run_id)
                        .await
                        .map(super::api::automation_proof_dto)
                        .map_err(|error| map_automation_command_error(&error))
                        .and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        })
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::AutomationApprove => {
            let payload = parse_payload::<protocol::AutomationRunIdPayload>(request);
            match payload {
                Ok(payload) if !payload.run_id.is_empty() => {
                    crate::approve_automation_run(app.clone(), payload.run_id)
                        .await
                        .map(|run| super::api::automation_run_dto(&run))
                        .map_err(|error| map_automation_command_error(&error))
                        .and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        })
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::AutomationDiscard => {
            let payload = parse_payload::<protocol::AutomationRunIdPayload>(request);
            match payload {
                Ok(payload) if !payload.run_id.is_empty() => {
                    crate::discard_automation_run(app.clone(), payload.run_id)
                        .await
                        .map(|run| super::api::automation_run_dto(&run))
                        .map_err(|error| map_automation_command_error(&error))
                        .and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        })
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::UsageTokenActivity => crate::token_activity()
            .await
            .map(super::api::token_activity_dto)
            .map_err(|_| RemoteError::Internal)
            .and_then(|value| serde_json::to_value(value).map_err(|_| RemoteError::Internal)),
        Operation::SkillsList => {
            let payload = parse_payload::<protocol::SkillsListPayload>(request);
            match payload {
                Ok(payload) => {
                    let project_path = match payload.project_id.as_deref() {
                        Some(project_id) if !project_id.is_empty() => {
                            match api.project_path_for_remote(project_id) {
                                Ok(path) => Some(path),
                                Err(error) => return protocol::error(request, error),
                            }
                        }
                        Some(_) => return protocol::error(request, RemoteError::InvalidRequest),
                        None => None,
                    };
                    crate::list_installed_skills(app.clone(), project_path)
                        .await
                        .map(super::api::skills_list_dto)
                        .map_err(|_| RemoteError::Internal)
                        .and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        })
                }
                Err(error) => Err(error),
            }
        }
        Operation::PluginsState => crate::plugin_state()
            .await
            .map(super::api::plugins_state_dto)
            .map_err(|_| RemoteError::Internal)
            .and_then(|value| serde_json::to_value(value).map_err(|_| RemoteError::Internal)),
        Operation::ProjectFilesList => {
            let payload = parse_payload::<protocol::ProjectFilePathPayload>(request);
            match payload {
                Ok(payload) => api
                    .list_project_files(&payload.project_id, &payload.path)
                    .await
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Err(error) => Err(error),
            }
        }
        Operation::ProjectFileRead => {
            let payload = parse_payload::<protocol::ProjectFilePathPayload>(request);
            match payload {
                Ok(payload) => api
                    .read_project_file(&payload.project_id, &payload.path)
                    .await
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Err(error) => Err(error),
            }
        }
        Operation::ProjectFileWrite => {
            let payload = parse_payload::<protocol::ProjectFileWritePayload>(request);
            match payload {
                Ok(payload) => api
                    .write_project_file(
                        &payload.project_id,
                        &payload.path,
                        &payload.text,
                        payload.expected_modified_at,
                        payload.expected_revision.as_deref(),
                    )
                    .await
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Err(error) => Err(error),
            }
        }
        Operation::AgentRunEventsList => {
            let payload = parse_payload::<protocol::AgentRunEventsPayload>(request);
            match payload {
                Ok(payload) => api
                    .list_agent_run_events(&payload.run_id)
                    .await
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Err(error) => Err(error),
            }
        }
        Operation::AttentionList => api
            .list_attention()
            .await
            .and_then(|value| serde_json::to_value(value).map_err(|_| RemoteError::Internal)),
        Operation::ManagerMessageSend => {
            let payload = parse_payload::<protocol::ManagerMessageSendPayload>(request);
            match payload {
                Ok(payload)
                    if !payload.workspace_configuration_id.is_empty()
                        && !payload.text.trim().is_empty() =>
                {
                    crate::remote_send_manager_message(
                        app.clone(),
                        payload.workspace_configuration_id,
                        payload.text,
                    )
                    .await
                    .map_err(|_| RemoteError::InvalidRequest)
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::ManagerPlanApprove => {
            let payload = parse_payload::<protocol::ManagerPlanApprovePayload>(request);
            match payload {
                Ok(payload) => crate::remote_approve_manager_plan(
                    app.clone(),
                    payload.request_id,
                    payload.shared_folder_acknowledged,
                )
                .map(|_| json!({ "ok": true }))
                .map_err(|_| RemoteError::Conflict),
                Err(error) => Err(error),
            }
        }
        Operation::ManagerPlanCancel => {
            let payload = parse_payload::<protocol::ManagerPlanCancelPayload>(request);
            match payload {
                Ok(payload) => {
                    crate::remote_cancel_manager_request(app.clone(), payload.request_id)
                        .map(|_| json!({ "ok": true }))
                        .map_err(|_| RemoteError::Internal)
                }
                Err(error) => Err(error),
            }
        }
        Operation::ManagerQuestionsAnswer => {
            let payload = parse_payload::<protocol::ManagerQuestionsAnswerPayload>(request);
            match payload {
                Ok(payload) => crate::remote_answer_manager_questions(
                    app.clone(),
                    payload.request_id,
                    payload.answers,
                )
                .await
                .map(|_| json!({ "ok": true }))
                .map_err(|_| RemoteError::Conflict),
                Err(error) => Err(error),
            }
        }
        Operation::SessionGet => {
            let payload = parse_payload::<protocol::SessionTargetPayload>(request);
            match payload {
                Ok(payload) => {
                    let target: SessionTarget = payload.target.into();
                    match authorize_target(api, &target).await {
                        Ok(()) => api.get_session(target).await.and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        }),
                        Err(error) => Err(error),
                    }
                }
                Err(error) => Err(error),
            }
        }
        Operation::SessionHistoryGet => {
            let payload = parse_payload::<protocol::SessionTargetPayload>(request);
            match payload {
                Ok(payload) => {
                    let target: SessionTarget = payload.target.into();
                    match authorize_target(api, &target).await {
                        Ok(()) => api.get_session_history(target).await.and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        }),
                        Err(error) => Err(error),
                    }
                }
                Err(error) => Err(error),
            }
        }
        Operation::SessionMessageSend => {
            let payload = parse_payload::<protocol::SessionMessageSendPayload>(request);
            match payload {
                Ok(payload) => {
                    let target: SessionTarget = payload.target.into();
                    match authorize_target(api, &target).await {
                        Ok(()) => api
                            .send_session_message(target, &payload.message)
                            .await
                            .map(|_| json!({})),
                        Err(error) => Err(error),
                    }
                }
                Err(error) => Err(error),
            }
        }
        Operation::AgentsList => api
            .list_agents()
            .await
            .and_then(|value| serde_json::to_value(value).map_err(|_| RemoteError::Internal)),
        Operation::AgentConversationStart => {
            match parse_payload::<protocol::AgentConversationStartPayload>(request) {
                Ok(payload) => {
                    let result = if payload.project_id.is_some()
                        || payload.working_directory.is_some()
                        || payload.provider_id.is_some()
                        || payload.model_id.is_some()
                        || payload.effort.is_some()
                    {
                        match payload.project_id.as_deref() {
                            Some(project_id) => {
                                api.start_code_conversation(
                                    payload.agent_id.as_deref(),
                                    payload.provider_id.as_deref(),
                                    payload.model_id.as_deref(),
                                    payload.effort.as_deref(),
                                    project_id,
                                    payload.working_directory.as_deref().unwrap_or(""),
                                    &payload.message,
                                )
                                .await
                            }
                            None => Err(RemoteError::InvalidRequest),
                        }
                    } else {
                        match payload.agent_id.as_deref() {
                            Some(agent_id) => {
                                api.start_agent_conversation(agent_id, &payload.message)
                                    .await
                            }
                            None => Err(RemoteError::InvalidRequest),
                        }
                    };
                    result.and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    })
                }
                Err(error) => Err(error),
            }
        }
        Operation::AgentConversationStop => {
            let payload = parse_payload::<protocol::AgentConversationStopPayload>(request);
            match payload {
                Ok(payload) => {
                    let target = SessionTarget::AgentConversation(payload.conversation_id.clone());
                    match authorize_target(api, &target).await {
                        Ok(()) => api
                            .stop_agent_conversation(&payload.conversation_id)
                            .map(|_| json!({ "ok": true })),
                        Err(error) => Err(error),
                    }
                }
                Err(error) => Err(error),
            }
        }
        Operation::RuntimeInputSend => {
            let payload = parse_payload::<protocol::RuntimeInputSendPayload>(request);
            match payload {
                Ok(payload) => api
                    .send_runtime_input(&payload.session_id, &payload.data)
                    .map(|_| json!({})),
                Err(error) => Err(error),
            }
        }
        Operation::RuntimeInterrupt => {
            let payload = parse_payload::<protocol::RuntimeSessionPayload>(request);
            match payload {
                Ok(payload) => api
                    .interrupt_runtime(&payload.session_id)
                    .map(|_| json!({})),
                Err(error) => Err(error),
            }
        }
        Operation::RuntimeStop => {
            let payload = parse_payload::<protocol::RuntimeSessionPayload>(request);
            match payload {
                Ok(payload) => api
                    .stop_runtime(&payload.session_id)
                    .await
                    .map(|_| json!({})),
                Err(error) => Err(error),
            }
        }
        Operation::RuntimeResize => {
            let payload = parse_payload::<protocol::RuntimeResizePayload>(request);
            match payload {
                Ok(payload) => api
                    .resize_runtime(&payload.session_id, payload.columns, payload.rows)
                    .map(|_| json!({})),
                Err(error) => Err(error),
            }
        }
        Operation::RuntimeOutputGet => {
            let payload = parse_payload::<protocol::RuntimeSessionPayload>(request);
            match payload {
                Ok(payload) => api
                    .get_runtime_output(&payload.session_id)
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Err(error) => Err(error),
            }
        }
        Operation::RuntimeModelsList => {
            let payload = parse_payload::<protocol::RuntimeSessionPayload>(request);
            match payload {
                Ok(payload) => {
                    api.list_runtime_models(&payload.session_id)
                        .await
                        .and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        })
                }
                Err(error) => Err(error),
            }
        }
        Operation::RuntimeModelSelect => {
            let payload = parse_payload::<protocol::RuntimeModelSelectPayload>(request);
            match payload {
                Ok(payload) => api
                    .select_runtime_model(
                        &payload.session_id,
                        &payload.model_id,
                        payload.effort.as_deref(),
                    )
                    .await
                    .and_then(|value| {
                        serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                    }),
                Err(error) => Err(error),
            }
        }
        Operation::ComputerStatus => serde_json::to_value(crate::computer_use::remote_status())
            .map_err(|_| RemoteError::Internal),
        Operation::ComputerSnapshot => {
            match tokio::task::spawn_blocking(crate::computer_use::remote_snapshot).await {
                Ok(Ok(snapshot)) => {
                    serde_json::to_value(snapshot).map_err(|_| RemoteError::Internal)
                }
                Ok(Err(error)) => Err(map_computer_error(error)),
                Err(_) => Err(RemoteError::Internal),
            }
        }
        Operation::ComputerInput => {
            let payload = parse_payload::<protocol::ComputerInputPayload>(request);
            match payload {
                Ok(payload) => {
                    match tokio::task::spawn_blocking(move || {
                        dispatch_computer_input(payload.action)
                    })
                    .await
                    {
                        Ok(Ok(())) => Ok(json!({ "ok": true })),
                        Ok(Err(error)) => Err(map_computer_error(error)),
                        Err(_) => Err(RemoteError::Internal),
                    }
                }
                Err(error) => Err(error),
            }
        }
        Operation::WorkspaceSessionsStart => {
            let payload = parse_payload::<protocol::WorkspaceSessionsStartPayload>(request);
            match payload {
                Ok(payload)
                    if (20..=500).contains(&payload.columns)
                        && (5..=200).contains(&payload.rows)
                        && !payload.workspace_configuration_id.is_empty() =>
                {
                    let workspace_id = payload.workspace_configuration_id;
                    let columns = payload.columns;
                    let rows = payload.rows;
                    let app_handle = (*app).clone();
                    match tokio::task::spawn_blocking(move || {
                        crate::launch_workspace_sessions(app_handle, &workspace_id, columns, rows)
                    })
                    .await
                    {
                        Ok(Ok(summary)) => {
                            serde_json::to_value(summary).map_err(|_| RemoteError::Internal)
                        }
                        Ok(Err(error)) if error.contains("no longer saved") => {
                            Err(RemoteError::NotFound)
                        }
                        Ok(Err(_)) => Err(RemoteError::SessionUnavailable),
                        Err(_) => Err(RemoteError::Internal),
                    }
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::WorkspaceSessionStart => {
            let payload = parse_payload::<protocol::WorkspaceSessionStartPayload>(request);
            match payload {
                Ok(payload)
                    if (20..=500).contains(&payload.columns)
                        && (5..=200).contains(&payload.rows)
                        && !payload.workspace_configuration_id.is_empty()
                        && !payload.terminal_configuration_id.is_empty() =>
                {
                    let workspace_id = payload.workspace_configuration_id;
                    let terminal_id = payload.terminal_configuration_id;
                    let columns = payload.columns;
                    let rows = payload.rows;
                    let app_handle = (*app).clone();
                    match tokio::task::spawn_blocking(move || {
                        crate::launch_workspace_terminal_session(
                            app_handle,
                            &workspace_id,
                            &terminal_id,
                            columns,
                            rows,
                        )
                    })
                    .await
                    {
                        Ok(Ok(outcome)) => {
                            serde_json::to_value(outcome).map_err(|_| RemoteError::Internal)
                        }
                        Ok(Err(error)) if error.contains("no longer saved") => {
                            Err(RemoteError::NotFound)
                        }
                        Ok(Err(error)) if error.contains("no runtime assigned") => {
                            Err(RemoteError::InvalidRequest)
                        }
                        Ok(Err(_)) => Err(RemoteError::SessionUnavailable),
                        Err(_) => Err(RemoteError::Internal),
                    }
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::SwarmDashboardsList => api
            .list_swarm_dashboards()
            .await
            .and_then(|value| serde_json::to_value(value).map_err(|_| RemoteError::Internal)),
        Operation::SwarmMessageSend => {
            let payload = parse_payload::<protocol::SwarmMessageSendPayload>(request);
            match payload {
                Ok(payload)
                    if !payload.workspace_configuration_id.is_empty()
                        && !payload.content.trim().is_empty()
                        && payload.content.len() <= crate::swarm::MAX_MESSAGE_CONTENT
                        && payload.recipient_agent_ids.len() <= 100 =>
                {
                    let app_handle = app.clone();
                    let workspace_id = payload.workspace_configuration_id.clone();
                    let recipients = payload.recipient_agent_ids;
                    let content = payload.content;
                    let urgent = payload.urgent;
                    match tokio::task::spawn_blocking(move || {
                        crate::send_swarm_message(
                            app_handle,
                            workspace_id,
                            recipients,
                            content,
                            Some(urgent),
                        )
                    })
                    .await
                    {
                        Ok(Ok(_)) => api.list_swarm_dashboards().await.and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        }),
                        Ok(Err(error)) => Err(map_swarm_command_error(&error)),
                        Err(_) => Err(RemoteError::Internal),
                    }
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::SwarmAdvance => {
            let payload = parse_payload::<protocol::SwarmWorkspacePayload>(request);
            match payload {
                Ok(payload) if !payload.workspace_configuration_id.is_empty() => {
                    match crate::advance_swarm(app.clone(), payload.workspace_configuration_id)
                        .await
                    {
                        Ok(_) => api.list_swarm_dashboards().await.and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        }),
                        Err(error) => Err(map_swarm_command_error(&error)),
                    }
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::SwarmAgentRestart => {
            let payload = parse_payload::<protocol::SwarmAgentRestartPayload>(request);
            match payload {
                Ok(payload)
                    if !payload.workspace_configuration_id.is_empty()
                        && !payload.agent_id.is_empty() =>
                {
                    match crate::restart_squad_agent(
                        app.clone(),
                        payload.workspace_configuration_id,
                        payload.agent_id,
                    )
                    .await
                    {
                        Ok(_) => api.list_swarm_dashboards().await.and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        }),
                        Err(error) => Err(map_swarm_command_error(&error)),
                    }
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::ProofCheckWorkspacesList => api
            .list_proofcheck_workspaces()
            .await
            .and_then(|value| serde_json::to_value(value).map_err(|_| RemoteError::Internal)),
        Operation::ProofCheckWorkspaceCreate => {
            let payload = parse_payload::<protocol::ProofCheckWorkspaceCreatePayload>(request);
            match payload {
                Ok(payload)
                    if !payload.project_id.is_empty() && !payload.name.trim().is_empty() =>
                {
                    let app_handle = app.clone();
                    match tokio::task::spawn_blocking(move || {
                        crate::create_proofcheck_workspace_for_project(
                            app_handle,
                            payload.project_id,
                            payload.name,
                        )
                    })
                    .await
                    {
                        Ok(Ok(_)) => api.list_proofcheck_workspaces().await.and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        }),
                        Ok(Err(error)) => Err(map_proofcheck_command_error(&error)),
                        Err(_) => Err(RemoteError::Internal),
                    }
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::ProofCheckScanStart => {
            let payload = parse_payload::<protocol::ProofCheckScanStartPayload>(request);
            match payload {
                Ok(payload) if !payload.workspace_id.is_empty() => {
                    let app_handle = app.clone();
                    match tokio::task::spawn_blocking(move || {
                        crate::start_proofcheck_scan(
                            app_handle,
                            payload.workspace_id,
                            payload.mode,
                            Some(false),
                            None,
                        )
                    })
                    .await
                    {
                        Ok(Ok(_)) => api.list_proofcheck_workspaces().await.and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        }),
                        Ok(Err(error)) => Err(map_proofcheck_command_error(&error)),
                        Err(_) => Err(RemoteError::Internal),
                    }
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::ProofCheckScanCancel => {
            let payload = parse_payload::<protocol::ProofCheckScanCancelPayload>(request);
            match payload {
                Ok(payload) if !payload.scan_id.is_empty() => {
                    crate::cancel_proofcheck_scan(app.clone(), payload.scan_id)
                        .map(|_| json!({ "ok": true }))
                        .map_err(|error| map_proofcheck_command_error(&error))
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::ProofCheckTriageSet => {
            let payload = parse_payload::<protocol::ProofCheckTriageSetPayload>(request);
            match payload {
                Ok(payload)
                    if !payload.workspace_id.is_empty()
                        && !payload.scan_id.is_empty()
                        && !payload.finding_id.is_empty() =>
                {
                    let app_handle = app.clone();
                    match tokio::task::spawn_blocking(move || {
                        crate::set_proofcheck_triage(
                            app_handle,
                            payload.workspace_id,
                            payload.scan_id,
                            payload.finding_id,
                            payload.triage,
                        )
                    })
                    .await
                    {
                        Ok(Ok(_)) => api.list_proofcheck_workspaces().await.and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        }),
                        Ok(Err(error)) => Err(map_proofcheck_command_error(&error)),
                        Err(_) => Err(RemoteError::Internal),
                    }
                }
                Ok(_) => Err(RemoteError::InvalidRequest),
                Err(error) => Err(error),
            }
        }
        Operation::VoiceSessionStart => {
            let payload = parse_payload::<protocol::VoiceSessionStartPayload>(request);
            match payload {
                Ok(payload) => voice.start(payload).await.and_then(|value| {
                    serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                }),
                Err(error) => Err(error),
            }
        }
        Operation::VoiceSessionAudio => {
            let payload = parse_payload::<protocol::VoiceSessionAudioPayload>(request);
            match payload {
                Ok(payload) => payload.validate().and_then(|_| {
                    voice
                        .audio(&payload.session_id, payload.audio_base64)
                        .and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        })
                }),
                Err(error) => Err(error),
            }
        }
        Operation::VoiceSessionStop => {
            let payload = parse_payload::<protocol::VoiceSessionStopPayload>(request);
            match payload {
                Ok(payload) => voice.stop(payload).await.and_then(|value| {
                    serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                }),
                Err(error) => Err(error),
            }
        }
        Operation::VoiceSessionCommand => {
            let payload = parse_payload::<protocol::VoiceSessionCommandPayload>(request);
            match payload {
                Ok(payload) => payload.validate().and_then(|_| {
                    voice
                        .command(&payload.session_id, payload.event)
                        .and_then(|value| {
                            serde_json::to_value(value).map_err(|_| RemoteError::Internal)
                        })
                }),
                Err(error) => Err(error),
            }
        }
        _ => Err(RemoteError::UnsupportedOperation),
    };

    match result {
        Ok(payload) => protocol::response(request, payload)
            .unwrap_or_else(|_| protocol::error(request, RemoteError::Internal)),
        Err(error) => protocol::error(request, error),
    }
}

async fn authorize_target(api: &RemoteApi, target: &SessionTarget) -> RemoteResult<()> {
    if matches!(target, SessionTarget::AgentConversation(_)) {
        let detail = api.get_session(target.clone()).await?;
        if let SessionDetail::AgentConversation { conversation } = detail {
            if conversation.project_id.is_none() {
                let agent_id = conversation
                    .agent_id
                    .as_deref()
                    .ok_or(RemoteError::PermissionDenied)?;
                let profiles = api.list_agents().await?;
                if !profiles.iter().any(|profile| profile.id == agent_id) {
                    return Err(RemoteError::PermissionDenied);
                }
            }
        }
    }
    Ok(())
}

fn parse_payload<T: DeserializeOwned>(request: &RequestEnvelope) -> RemoteResult<T> {
    serde_json::from_value(request.payload.clone()).map_err(|_| RemoteError::MalformedPayload)
}

fn map_automation_command_error(error: &str) -> RemoteError {
    if error.contains("no longer recorded") || error.contains("not recorded") {
        RemoteError::NotFound
    } else if error.contains("already")
        || error.contains("awaiting approval")
        || error.contains("Cancel the run")
        || error.contains("Only a run awaiting approval")
    {
        RemoteError::Conflict
    } else if error.contains("project") && error.contains("workspace") {
        RemoteError::ProjectNotFound
    } else {
        RemoteError::InvalidRequest
    }
}

fn dispatch_computer_input(
    action: protocol::ComputerInputAction,
) -> Result<(), crate::computer_use::RemoteComputerError> {
    use protocol::ComputerInputAction;
    match action {
        ComputerInputAction::Tap { snapshot_id, x, y } => crate::computer_use::remote_click(
            &snapshot_id,
            x,
            y,
            crate::computer_use::RemoteClickKind::Tap,
        ),
        ComputerInputAction::DoubleClick { snapshot_id, x, y } => {
            crate::computer_use::remote_click(
                &snapshot_id,
                x,
                y,
                crate::computer_use::RemoteClickKind::DoubleClick,
            )
        }
        ComputerInputAction::RightClick { snapshot_id, x, y } => crate::computer_use::remote_click(
            &snapshot_id,
            x,
            y,
            crate::computer_use::RemoteClickKind::RightClick,
        ),
        ComputerInputAction::Scroll {
            snapshot_id,
            x,
            y,
            direction,
            amount,
        } => crate::computer_use::remote_scroll(
            &snapshot_id,
            x,
            y,
            direction.as_driver_name(),
            amount,
        ),
        ComputerInputAction::TypeText { text } => crate::computer_use::remote_type_text(&text),
        ComputerInputAction::Key { key } => {
            crate::computer_use::remote_press_key(key.as_driver_name())
        }
        ComputerInputAction::Hotkey { modifiers, key } => {
            let modifiers = modifiers
                .iter()
                .map(|modifier| modifier.as_driver_name())
                .collect::<Vec<_>>();
            crate::computer_use::remote_hotkey(key.as_driver_name(), &modifiers)
        }
    }
}

fn map_computer_error(error: crate::computer_use::RemoteComputerError) -> RemoteError {
    match error {
        crate::computer_use::RemoteComputerError::PermissionDenied => RemoteError::PermissionDenied,
        crate::computer_use::RemoteComputerError::NotReady
        | crate::computer_use::RemoteComputerError::DriverFailed => {
            RemoteError::ProviderUnavailable
        }
        crate::computer_use::RemoteComputerError::InvalidInput => RemoteError::InvalidRequest,
        crate::computer_use::RemoteComputerError::StaleSnapshot => RemoteError::Conflict,
        crate::computer_use::RemoteComputerError::MessageTooLarge => RemoteError::MessageTooLarge,
        crate::computer_use::RemoteComputerError::Internal => RemoteError::Internal,
    }
}

fn map_swarm_command_error(error: &str) -> RemoteError {
    if error.contains("not running") || error.contains("no squad") {
        RemoteError::NotFound
    } else if error.contains("recipient") || error.contains("message") {
        RemoteError::InvalidRequest
    } else if error.contains("stale") || error.contains("already exists") {
        RemoteError::Conflict
    } else {
        RemoteError::Internal
    }
}

fn map_proofcheck_command_error(error: &str) -> RemoteError {
    if error.contains("no longer") || error.contains("not found") {
        RemoteError::NotFound
    } else if error.contains("already running") || error.contains("changed") {
        RemoteError::Conflict
    } else if error.contains("name") || error.contains("required") {
        RemoteError::InvalidRequest
    } else {
        RemoteError::Internal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn router_rejects_in_flight_mutation_and_replays_completed_response() {
        let router = RemoteRouter::default();
        let request = RequestEnvelope::new(Operation::SessionMessageSend, json!({})).unwrap();
        let RequestAdmission::Dispatch(permit) = router.admit(&request) else {
            panic!("first mutation should be admitted");
        };
        let RequestAdmission::Immediate(WireEnvelope::Error(duplicate)) = router.admit(&request)
        else {
            panic!("in-flight mutation should be rejected");
        };
        assert_eq!(duplicate.error, RemoteError::DuplicateRequest);

        let response = protocol::error(&request, RemoteError::Internal);
        router.finish(permit, Some(&response));
        assert!(matches!(
            router.admit(&request),
            RequestAdmission::Immediate(value) if value == response
        ));
    }

    #[test]
    fn direct_pairing_maintenance_is_not_remote_api_but_is_deduped() {
        let router = RemoteRouter::default();
        let request = RequestEnvelope::new(Operation::DesktopPairingCreate, json!({})).unwrap();
        assert!(!request.operation.is_remote_api());
        assert!(matches!(
            router.admit(&request),
            RequestAdmission::Immediate(WireEnvelope::Error(error))
                if error.error == RemoteError::UnsupportedOperation
        ));

        let RequestAdmission::Dispatch(permit) = router.admit_direct_maintenance_mutation(&request)
        else {
            panic!("direct maintenance request should be admitted");
        };
        assert!(matches!(
            router.admit_direct_maintenance_mutation(&request),
            RequestAdmission::Immediate(WireEnvelope::Error(error))
                if error.error == RemoteError::DuplicateRequest
        ));
        let response = protocol::error(&request, RemoteError::DeviceOffline);
        router.finish(permit, Some(&response));
        assert!(matches!(
            router.admit_direct_maintenance_mutation(&request),
            RequestAdmission::Immediate(value) if value == response
        ));
    }

    #[test]
    fn router_applies_one_shared_in_flight_budget() {
        let router = RemoteRouter::default();
        let mut permits = Vec::new();
        for _ in 0..MAX_IN_FLIGHT_REQUESTS {
            let request = RequestEnvelope::new(Operation::ProjectsList, json!({})).unwrap();
            let RequestAdmission::Dispatch(permit) = router.admit(&request) else {
                panic!("request within the shared budget should be admitted");
            };
            permits.push(permit);
        }

        let request = RequestEnvelope::new(Operation::ProjectsList, json!({})).unwrap();
        let RequestAdmission::Immediate(WireEnvelope::Error(error)) = router.admit(&request) else {
            panic!("request past the shared budget should be rate limited");
        };
        assert_eq!(error.error, RemoteError::RateLimited);

        for permit in permits {
            router.finish(permit, None);
        }
    }

    #[test]
    fn relay_context_carries_transport_without_peer_identity() {
        let context = RemoteRequestContext::relay();
        assert_eq!(context.transport, RemoteTransportKind::Relay);
        assert_eq!(context.peer_id, None);
    }
}
