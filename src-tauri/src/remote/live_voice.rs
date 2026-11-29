//! Server-backed GPT-Live bridge for the authenticated remote client.
//!
//! The manager deliberately owns the provider socket instead of the Tauri
//! command/UI path. It permits one live session per desktop and forwards only
//! bounded, explicitly allowed client events.

use super::errors::{RemoteError, RemoteResult};
use super::events::{EventType, SharedEventHub};
use super::protocol::{
    self, VoiceSessionActionPayload, VoiceSessionStartPayload, VoiceSessionStartedPayload,
    VoiceSessionStopPayload, MAX_VOICE_AUDIO_BASE64_BYTES, MAX_VOICE_INSTRUCTIONS_BYTES,
};
use crate::credentials::{CredentialStore, MacOsKeychainCredentialStore};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;
use tokio_tungstenite::connect_async_with_config;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::{Message, WebSocketConfig};
use uuid::Uuid;

pub const OPENAI_LIVE_SESSIONS_URL: &str = "wss://api.openai.com/v1/live/sessions";
const LIVE_MODEL: &str = "gpt-live-1";
const LIVE_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const LIVE_SESSION_START_TIMEOUT: Duration = Duration::from_secs(15);
// Connection and session.started are separate provider round trips. Keep the
// manager's outer wait longer than either inner timeout so a slow but healthy
// startup is not reported as a failed remote mutation.
const LIVE_START_TIMEOUT: Duration = Duration::from_secs(35);
const LIVE_STOP_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_PROVIDER_MESSAGE_BYTES: usize = 256 * 1024;
const GENERIC_PROVIDER_ERROR: &str = "Live voice provider error.";

#[derive(Debug)]
enum LiveCommand {
    Audio {
        audio_base64: String,
    },
    Forward(Value),
    Stop {
        reply: oneshot::Sender<RemoteResult<()>>,
    },
    Shutdown,
}

struct ActiveVoiceSession {
    owner: Uuid,
    session_id: Option<String>,
    commands: mpsc::Sender<LiveCommand>,
}

pub struct LiveVoiceManager {
    events: SharedEventHub,
    active: Mutex<Option<ActiveVoiceSession>>,
}

impl LiveVoiceManager {
    pub fn new(events: SharedEventHub) -> Self {
        Self {
            events,
            active: Mutex::new(None),
        }
    }

    pub async fn start(
        self: &Arc<Self>,
        payload: VoiceSessionStartPayload,
    ) -> RemoteResult<VoiceSessionStartedPayload> {
        payload.validate()?;
        let api_key = openai_api_key().ok_or(RemoteError::AuthenticationFailed)?;
        let owner = Uuid::new_v4();
        let (commands, command_receiver) = mpsc::channel(32);
        let (started_sender, started_receiver) = oneshot::channel();

        {
            let mut active = self.active.lock().map_err(|_| RemoteError::Internal)?;
            if active.is_some() {
                return Err(RemoteError::Conflict);
            }
            *active = Some(ActiveVoiceSession {
                owner,
                session_id: None,
                commands,
            });
        }

        let manager = Arc::downgrade(self);
        let events = self.events.clone();
        tauri::async_runtime::spawn(run_live_session(
            owner,
            api_key,
            payload,
            command_receiver,
            started_sender,
            events,
            manager,
        ));

        let started = match timeout(LIVE_START_TIMEOUT, started_receiver).await {
            Ok(Ok(Ok(session_id))) => session_id,
            Ok(Ok(Err(error))) => {
                self.clear_if_owner(owner);
                return Err(error);
            }
            Ok(Err(_)) | Err(_) => {
                self.clear_if_owner(owner);
                return Err(RemoteError::ProviderUnavailable);
            }
        };

        if !self.mark_started(owner, &started) {
            return Err(RemoteError::DeviceOffline);
        }
        Ok(VoiceSessionStartedPayload {
            session_id: started,
        })
    }

    pub fn audio(
        &self,
        session_id: &str,
        audio_base64: String,
    ) -> RemoteResult<VoiceSessionActionPayload> {
        protocol::validate_voice_session_id(session_id)?;
        let sender = self.sender_for_session(session_id)?;
        match sender.try_send(LiveCommand::Audio { audio_base64 }) {
            Ok(()) => {}
            // Audio appends are an unacknowledged live stream. If the provider
            // is briefly behind, dropping one newest frame preserves the
            // session and avoids filling the relay with rate-limit errors.
            Err(mpsc::error::TrySendError::Full(_)) => {}
            Err(mpsc::error::TrySendError::Closed(_)) => return Err(RemoteError::DeviceOffline),
        }
        Ok(VoiceSessionActionPayload { ok: true })
    }

    pub fn command(
        &self,
        session_id: &str,
        event: Value,
    ) -> RemoteResult<VoiceSessionActionPayload> {
        protocol::validate_voice_session_id(session_id)?;
        let sender = self.sender_for_session(session_id)?;
        sender
            .try_send(LiveCommand::Forward(event))
            .map_err(map_command_send_error)?;
        Ok(VoiceSessionActionPayload { ok: true })
    }

    pub async fn stop(
        &self,
        payload: VoiceSessionStopPayload,
    ) -> RemoteResult<VoiceSessionActionPayload> {
        payload.validate()?;
        let sender = self.sender_for_session(&payload.session_id)?;
        let (reply, receiver) = oneshot::channel();
        sender
            .try_send(LiveCommand::Stop { reply })
            .map_err(map_command_send_error)?;
        match timeout(LIVE_STOP_TIMEOUT, receiver).await {
            Ok(Ok(result)) => result.map(|_| VoiceSessionActionPayload { ok: true }),
            Ok(Err(_)) | Err(_) => Err(RemoteError::DeviceOffline),
        }
    }

    pub fn shutdown(&self) {
        if let Ok(active) = self.active.lock() {
            if let Some(active) = active.as_ref() {
                let _ = active.commands.try_send(LiveCommand::Shutdown);
            }
        }
    }

    fn sender_for_session(&self, session_id: &str) -> RemoteResult<mpsc::Sender<LiveCommand>> {
        let active = self.active.lock().map_err(|_| RemoteError::Internal)?;
        let Some(active) = active.as_ref() else {
            return Err(RemoteError::SessionNotFound);
        };
        if active.session_id.as_deref() != Some(session_id) {
            return Err(RemoteError::SessionNotFound);
        }
        Ok(active.commands.clone())
    }

    fn mark_started(&self, owner: Uuid, session_id: &str) -> bool {
        let Ok(mut active) = self.active.lock() else {
            return false;
        };
        let Some(active) = active.as_mut() else {
            return false;
        };
        if active.owner != owner {
            return false;
        }
        active.session_id = Some(session_id.to_string());
        true
    }

    fn clear_if_owner(&self, owner: Uuid) {
        if let Ok(mut active) = self.active.lock() {
            if active.as_ref().is_some_and(|active| active.owner == owner) {
                *active = None;
            }
        }
    }
}

fn map_command_send_error(error: mpsc::error::TrySendError<LiveCommand>) -> RemoteError {
    match error {
        mpsc::error::TrySendError::Full(_) => RemoteError::RateLimited,
        mpsc::error::TrySendError::Closed(_) => RemoteError::DeviceOffline,
    }
}

async fn run_live_session(
    owner: Uuid,
    api_key: String,
    payload: VoiceSessionStartPayload,
    mut commands: mpsc::Receiver<LiveCommand>,
    started_sender: oneshot::Sender<RemoteResult<String>>,
    events: SharedEventHub,
    manager: Weak<LiveVoiceManager>,
) {
    let request = match openai_request(&api_key) {
        Ok(request) => request,
        Err(error) => {
            let _ = started_sender.send(Err(error));
            clear_manager(&manager, owner);
            return;
        }
    };
    let mut websocket_config = WebSocketConfig::default();
    websocket_config.max_message_size = Some(MAX_PROVIDER_MESSAGE_BYTES);
    websocket_config.max_frame_size = Some(MAX_PROVIDER_MESSAGE_BYTES);
    let (mut socket, _) = match timeout(
        LIVE_CONNECT_TIMEOUT,
        connect_async_with_config(request, Some(websocket_config), false),
    )
    .await
    {
        Ok(Ok(connection)) => connection,
        _ => {
            let _ = started_sender.send(Err(RemoteError::ProviderUnavailable));
            clear_manager(&manager, owner);
            return;
        }
    };

    let session_start = session_start_event(&payload);
    if send_json(&mut socket, session_start).await.is_err() {
        let _ = started_sender.send(Err(RemoteError::ProviderUnavailable));
        clear_manager(&manager, owner);
        return;
    }

    let session_id = match timeout(
        LIVE_SESSION_START_TIMEOUT,
        wait_for_session_started(&mut socket),
    )
    .await
    {
        Ok(Ok(session_id)) => session_id,
        _ => {
            let _ = started_sender.send(Err(RemoteError::ProviderUnavailable));
            clear_manager(&manager, owner);
            let _ = socket.close(None).await;
            return;
        }
    };
    if protocol::validate_voice_session_id(&session_id).is_err() {
        let _ = started_sender.send(Err(RemoteError::ProviderUnavailable));
        clear_manager(&manager, owner);
        let _ = socket.close(None).await;
        return;
    }

    publish_started(&events, &session_id);
    if started_sender.send(Ok(session_id.clone())).is_err() {
        clear_manager(&manager, owner);
        let _ = socket.close(None).await;
        return;
    }

    let mut close_requested = false;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(LIVE_STOP_TIMEOUT), if close_requested => break,
            command = commands.recv() => {
                match command {
                    Some(LiveCommand::Audio { audio_base64 }) => {
                        if close_requested {
                            continue;
                        }
                        if send_json(&mut socket, json!({
                            "type": "session.input_audio.append",
                            "audio": audio_base64,
                        })).await.is_err() {
                            publish_error(&events, &session_id);
                            break;
                        }
                    }
                    Some(LiveCommand::Forward(event)) => {
                        let should_close = event.get("type")
                            .and_then(Value::as_str)
                            == Some("session.close");
                        if send_json(&mut socket, event).await.is_err() {
                            publish_error(&events, &session_id);
                            break;
                        }
                        if should_close {
                            close_requested = true;
                        }
                    }
                    Some(LiveCommand::Stop { reply }) => {
                        let result = send_json(&mut socket, json!({
                            "type": "session.close",
                            "event_id": format!("close_{}", Uuid::new_v4()),
                        }))
                            .await
                            .map_err(|_| RemoteError::DeviceOffline);
                        let _ = reply.send(result);
                        close_requested = true;
                    }
                    Some(LiveCommand::Shutdown) | None => break,
                }
            }
            incoming = next_server_event(&mut socket) => {
                match incoming {
                    Ok(Some(LiveServerEvent::InputTranscriptDelta { delta })) => {
                        if delta.len() <= MAX_VOICE_INSTRUCTIONS_BYTES {
                            publish_input_transcript(&events, &session_id, &delta);
                        }
                    }
                    Ok(Some(LiveServerEvent::OutputAudioDelta { audio_base64 })) => {
                        if audio_base64.len() <= MAX_VOICE_AUDIO_BASE64_BYTES {
                            publish_output_audio(&events, &session_id, &audio_base64);
                        } else {
                            publish_error(&events, &session_id);
                        }
                    }
                    Ok(Some(LiveServerEvent::OutputTranscriptDelta { delta })) => {
                        if delta.len() <= MAX_VOICE_INSTRUCTIONS_BYTES {
                            publish_output_transcript(&events, &session_id, &delta);
                        }
                    }
                    Ok(Some(LiveServerEvent::DelegationCreated { delegation_id })) => {
                        publish_delegation_created(&events, &session_id, &delegation_id);
                    }
                    Ok(Some(LiveServerEvent::Error)) => publish_error(&events, &session_id),
                    Ok(Some(LiveServerEvent::Closed)) | Err(_) => break,
                    Ok(Some(LiveServerEvent::SessionStarted { .. })) | Ok(None) => {}
                }
            }
        }
    }

    publish_closed(&events, &session_id);
    let _ = socket.close(None).await;
    clear_manager(&manager, owner);
}

fn clear_manager(manager: &Weak<LiveVoiceManager>, owner: Uuid) {
    if let Some(manager) = manager.upgrade() {
        manager.clear_if_owner(owner);
    }
}

fn openai_api_key() -> Option<String> {
    std::env::var("OPENAI_API_KEY")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            MacOsKeychainCredentialStore
                .read(crate::catalog::PROVIDER_OPENAI)
                .ok()
                .flatten()
                .filter(|value| !value.trim().is_empty())
        })
}

fn openai_request(
    api_key: &str,
) -> RemoteResult<tokio_tungstenite::tungstenite::http::Request<()>> {
    let mut request = OPENAI_LIVE_SESSIONS_URL
        .into_client_request()
        .map_err(|_| RemoteError::ProviderUnavailable)?;
    let authorization = HeaderValue::from_str(&format!("Bearer {api_key}"))
        .map_err(|_| RemoteError::AuthenticationFailed)?;
    request.headers_mut().insert("Authorization", authorization);
    Ok(request)
}

fn session_start_event(payload: &VoiceSessionStartPayload) -> Value {
    let mut instructions = format!(
        "You are {}. The iOS client is the tool executor. No arbitrary app-control tools are exposed in this session; do not emit tool calls or claim unsupported actions.",
        payload.assistant_name.trim()
    );
    if !payload.instructions.trim().is_empty() {
        instructions.push(' ');
        instructions.push_str(payload.instructions.trim());
    }
    if let Some(context) = payload
        .context
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        instructions.push_str(" Context: ");
        instructions.push_str(context.trim());
    }
    if let Some(workspace_id) = payload.workspace_id.as_deref() {
        instructions.push_str(" Workspace: ");
        instructions.push_str(workspace_id);
    }
    json!({
        "type": "session.start",
        "event_id": format!("start_{}", Uuid::new_v4()),
        "session": {
            "model": LIVE_MODEL,
            "instructions": instructions,
            "audio": {
                "format": { "type": "audio/pcm", "rate": 24000 },
                "output": { "voice": "marin" }
            },
            "delegation": { "type": "client" }
        }
    })
}

async fn wait_for_session_started<S>(socket: &mut S) -> RemoteResult<String>
where
    S: Sink<Message>
        + Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    loop {
        match next_server_event(socket).await? {
            Some(LiveServerEvent::SessionStarted { session_id }) => return Ok(session_id),
            Some(LiveServerEvent::Error) | Some(LiveServerEvent::Closed) => {
                return Err(RemoteError::ProviderUnavailable);
            }
            Some(_) | None => {}
        }
    }
}

async fn next_server_event<S>(socket: &mut S) -> RemoteResult<Option<LiveServerEvent>>
where
    S: Sink<Message>
        + Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let Some(message) = socket.next().await else {
        return Ok(Some(LiveServerEvent::Closed));
    };
    let message = message.map_err(|_| RemoteError::DeviceOffline)?;
    match message {
        Message::Text(text) => Ok(parse_server_event(text.as_ref())),
        Message::Binary(bytes) => Ok(std::str::from_utf8(bytes.as_ref())
            .ok()
            .and_then(parse_server_event)),
        Message::Ping(payload) => {
            socket
                .send(Message::Pong(payload))
                .await
                .map_err(|_| RemoteError::DeviceOffline)?;
            Ok(None)
        }
        Message::Pong(_) | Message::Frame(_) => Ok(None),
        Message::Close(_) => Ok(Some(LiveServerEvent::Closed)),
    }
}

async fn send_json<S>(socket: &mut S, event: Value) -> Result<(), ()>
where
    S: Sink<Message> + Unpin,
{
    let text = serde_json::to_string(&event).map_err(|_| ())?;
    socket
        .send(Message::Text(text.into()))
        .await
        .map_err(|_| ())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LiveServerEvent {
    SessionStarted { session_id: String },
    InputTranscriptDelta { delta: String },
    OutputAudioDelta { audio_base64: String },
    OutputTranscriptDelta { delta: String },
    DelegationCreated { delegation_id: String },
    Error,
    Closed,
}

pub(crate) fn parse_server_event(text: &str) -> Option<LiveServerEvent> {
    let value: Value = serde_json::from_str(text).ok()?;
    let event_type = value.get("type")?.as_str()?;
    match event_type {
        "session.started" => session_id_from_event(&value)
            .map(|session_id| LiveServerEvent::SessionStarted { session_id }),
        "session.input_transcript.delta"
        | "input.transcript.delta"
        | "conversation.item.input_audio_transcription.delta" => string_field(&value, "delta")
            .map(|delta| LiveServerEvent::InputTranscriptDelta { delta }),
        "session.output_audio.delta" | "output.audio.delta" | "response.audio.delta" => {
            string_field(&value, "delta")
                .or_else(|| string_field(&value, "audio"))
                .map(|audio_base64| LiveServerEvent::OutputAudioDelta { audio_base64 })
        }
        "session.output_transcript.delta"
        | "output.transcript.delta"
        | "response.audio_transcript.delta"
        | "response.text.delta" => string_field(&value, "delta")
            .map(|delta| LiveServerEvent::OutputTranscriptDelta { delta }),
        "session.delegation.created" => value
            .get("delegation")
            .and_then(|delegation| delegation.get("id"))
            .and_then(Value::as_str)
            .map(|delegation_id| LiveServerEvent::DelegationCreated {
                delegation_id: delegation_id.to_string(),
            }),
        "error" => Some(LiveServerEvent::Error),
        "session.closed" | "session.ended" => Some(LiveServerEvent::Closed),
        _ => None,
    }
}

fn session_id_from_event(value: &Value) -> Option<String> {
    value
        .get("session")
        .and_then(|session| session.get("id"))
        .and_then(Value::as_str)
        .or_else(|| value.get("sessionId").and_then(Value::as_str))
        .or_else(|| value.get("id").and_then(Value::as_str))
        .map(str::to_string)
}

fn string_field<'a>(value: &'a Value, name: &str) -> Option<String> {
    value.get(name).and_then(Value::as_str).map(str::to_string)
}

fn publish_started(events: &SharedEventHub, session_id: &str) {
    events.publish(
        EventType::VoiceSessionStarted,
        None,
        Some(session_id),
        None,
        None,
        json!({ "sessionId": session_id }),
    );
}

fn publish_input_transcript(events: &SharedEventHub, session_id: &str, delta: &str) {
    events.publish(
        EventType::VoiceInputTranscriptDelta,
        None,
        Some(session_id),
        None,
        None,
        json!({ "sessionId": session_id, "delta": delta }),
    );
}

fn publish_output_audio(events: &SharedEventHub, session_id: &str, audio_base64: &str) {
    events.publish(
        EventType::VoiceOutputAudioDelta,
        None,
        Some(session_id),
        None,
        None,
        json!({ "sessionId": session_id, "audioBase64": audio_base64 }),
    );
}

fn publish_output_transcript(events: &SharedEventHub, session_id: &str, delta: &str) {
    events.publish(
        EventType::VoiceOutputTranscriptDelta,
        None,
        Some(session_id),
        None,
        None,
        json!({ "sessionId": session_id, "delta": delta }),
    );
}

fn publish_delegation_created(events: &SharedEventHub, session_id: &str, delegation_id: &str) {
    events.publish(
        EventType::VoiceDelegationCreated,
        None,
        Some(session_id),
        None,
        None,
        json!({ "sessionId": session_id, "delegationId": delegation_id }),
    );
}

fn publish_error(events: &SharedEventHub, session_id: &str) {
    events.publish(
        EventType::VoiceError,
        None,
        Some(session_id),
        None,
        None,
        json!({ "sessionId": session_id, "message": GENERIC_PROVIDER_ERROR }),
    );
}

fn publish_closed(events: &SharedEventHub, session_id: &str) {
    events.publish(
        EventType::VoiceSessionClosed,
        None,
        Some(session_id),
        None,
        None,
        json!({ "sessionId": session_id }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn start_event_uses_requested_live_model_and_client_delegation() {
        let event = session_start_event(&VoiceSessionStartPayload {
            assistant_name: "FlagForge AI".into(),
            instructions: "Be concise.".into(),
            context: Some("A focused workspace".into()),
            workspace_id: Some("ws_1".into()),
        });

        assert_eq!(event["session"]["model"], "gpt-live-1");
        assert_eq!(
            event["session"]["audio"]["format"],
            json!({ "type": "audio/pcm", "rate": 24000 })
        );
        assert_eq!(event["session"]["audio"]["output"]["voice"], "marin");
        assert_eq!(event["session"]["delegation"]["type"], "client");
        assert!(event["session"]["instructions"]
            .as_str()
            .unwrap()
            .contains("FlagForge AI"));
        assert!(event["session"]["instructions"]
            .as_str()
            .unwrap()
            .contains("iOS client is the tool executor"));
    }

    #[test]
    fn server_event_parser_forwards_only_expected_voice_data() {
        assert_eq!(
            parse_server_event(r#"{"type":"session.started","session":{"id":"sess_1"}}"#),
            Some(LiveServerEvent::SessionStarted {
                session_id: "sess_1".into()
            })
        );
        assert_eq!(
            parse_server_event(r#"{"type":"session.output_audio.delta","delta":"AA=="}"#),
            Some(LiveServerEvent::OutputAudioDelta {
                audio_base64: "AA==".into()
            })
        );
        assert_eq!(
            parse_server_event(r#"{"type":"session.input_transcript.delta","delta":"hi"}"#),
            Some(LiveServerEvent::InputTranscriptDelta { delta: "hi".into() })
        );
        assert_eq!(
            parse_server_event(r#"{"type":"session.output_transcript.delta","delta":"hello"}"#),
            Some(LiveServerEvent::OutputTranscriptDelta {
                delta: "hello".into()
            })
        );
        assert_eq!(
            parse_server_event(r#"{"type":"error","error":{"message":"do not forward"}}"#),
            Some(LiveServerEvent::Error)
        );
        assert_eq!(
            parse_server_event(r#"{"type":"session.closed"}"#),
            Some(LiveServerEvent::Closed)
        );
        assert_eq!(
            parse_server_event(
                r#"{"type":"session.delegation.created","delegation":{"id":"item_123","target":"client"}}"#
            ),
            Some(LiveServerEvent::DelegationCreated {
                delegation_id: "item_123".into()
            })
        );
        assert_eq!(parse_server_event(r#"{"type":"unknown"}"#), None);
    }
}
