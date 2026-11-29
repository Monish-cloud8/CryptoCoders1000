//! Small in-process event hub. It is deliberately transport-agnostic: each
//! subscriber receives its own channel, so a future relay cannot consume the
//! desktop subscriber's event.

use crate::store::now_millis;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex};

pub const EVENT_SUBSCRIBER_CAPACITY: usize = 512;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum EventType {
    AgentSessionStarted,
    AgentSessionStatusChanged,
    UserMessage,
    AssistantMessage,
    AssistantUpdate,
    AgentTurnCompleted,
    AgentTurnFailed,
    RuntimeSessionExited,
    ToolStarted,
    ToolCompleted,
    ToolFailed,
    RuntimeOutput,
    VoiceSessionStarted,
    #[serde(
        rename = "voice-input-transcript",
        alias = "voice-input-transcript-delta"
    )]
    VoiceInputTranscriptDelta,
    #[serde(rename = "voice-output-audio", alias = "voice-output-audio-delta")]
    VoiceOutputAudioDelta,
    #[serde(
        rename = "voice-output-transcript",
        alias = "voice-output-transcript-delta"
    )]
    VoiceOutputTranscriptDelta,
    VoiceDelegationCreated,
    VoiceError,
    VoiceSessionClosed,
}

impl EventType {
    pub const fn is_voice(self) -> bool {
        matches!(
            self,
            Self::VoiceSessionStarted
                | Self::VoiceInputTranscriptDelta
                | Self::VoiceOutputAudioDelta
                | Self::VoiceOutputTranscriptDelta
                | Self::VoiceDelegationCreated
                | Self::VoiceError
                | Self::VoiceSessionClosed
        )
    }

    /// High-frequency panes (Codex CLI, shells) can burst these on start.
    /// They are safe to drop under backpressure; disconnecting is not.
    pub const fn is_ephemeral_output(self) -> bool {
        matches!(self, Self::RuntimeOutput) || self.is_voice()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EventEnvelope {
    pub event_id: String,
    pub event_type: EventType,
    pub timestamp: u64,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub sequence: Option<u64>,
    pub payload: Value,
}

pub struct EventSubscription {
    receiver: Receiver<EventEnvelope>,
}

impl EventSubscription {
    pub fn recv(&self) -> Result<EventEnvelope, mpsc::RecvError> {
        self.receiver.recv()
    }

    pub fn try_recv(&self) -> Result<EventEnvelope, TryRecvError> {
        self.receiver.try_recv()
    }

    pub fn recv_timeout(
        &self,
        timeout: std::time::Duration,
    ) -> Result<EventEnvelope, RecvTimeoutError> {
        self.receiver.recv_timeout(timeout)
    }
}

#[derive(Default)]
pub struct EventHub {
    next_event_id: AtomicU64,
    subscribers: Mutex<Vec<SyncSender<EventEnvelope>>>,
}

impl EventHub {
    pub fn subscribe(&self) -> EventSubscription {
        let (sender, receiver) = mpsc::sync_channel(EVENT_SUBSCRIBER_CAPACITY);
        if let Ok(mut subscribers) = self.subscribers.lock() {
            subscribers.push(sender);
        }
        EventSubscription { receiver }
    }

    pub fn publish(
        &self,
        event_type: EventType,
        project_id: Option<&str>,
        session_id: Option<&str>,
        conversation_id: Option<&str>,
        sequence: Option<u64>,
        payload: Value,
    ) -> EventEnvelope {
        let event = EventEnvelope {
            event_id: format!(
                "evt_{}_{}",
                now_millis(),
                self.next_event_id.fetch_add(1, Ordering::Relaxed)
            ),
            event_type,
            timestamp: now_millis(),
            project_id: project_id.map(str::to_string),
            session_id: session_id.map(str::to_string),
            conversation_id: conversation_id.map(str::to_string),
            sequence,
            payload,
        };

        if let Ok(mut subscribers) = self.subscribers.lock() {
            subscribers.retain(|subscriber| match subscriber.try_send(event.clone()) {
                Ok(()) => true,
                Err(TrySendError::Disconnected(_)) => false,
                // A full bounded hub must drop the frame and keep the
                // subscriber. Returning false here used to remove the relay
                // client subscription when Codex/runtime PTY output burst on
                // pane start; connection_loop then saw a closed event channel
                // and tore down the desktop socket mid-request, so the phone
                // reported "Connection to FlagForge AI Desktop was lost."
                Err(TrySendError::Full(_)) => true,
            });
        }
        event
    }

    pub fn has_subscribers(&self) -> bool {
        self.subscribers
            .lock()
            .map(|items| !items.is_empty())
            .unwrap_or(false)
    }

    #[cfg(test)]
    fn subscriber_count(&self) -> usize {
        self.subscribers
            .lock()
            .map(|items| items.len())
            .unwrap_or(0)
    }
}

pub type SharedEventHub = Arc<EventHub>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_reaches_each_subscriber() {
        let hub = EventHub::default();
        assert!(!hub.has_subscribers());
        let first = hub.subscribe();
        let second = hub.subscribe();
        assert!(hub.has_subscribers());
        assert_eq!(hub.subscriber_count(), 2);

        let expected = hub.publish(
            EventType::AssistantMessage,
            Some("prj_1"),
            Some("ses_1"),
            Some("acv_1"),
            Some(7),
            serde_json::json!({ "content": "done" }),
        );

        assert_eq!(first.recv().unwrap(), expected);
        assert_eq!(second.recv().unwrap(), expected);
    }

    #[test]
    fn voice_events_do_not_consume_the_desktop_sequence_cursor() {
        let hub = EventHub::default();
        let subscription = hub.subscribe();
        let event = hub.publish(
            EventType::VoiceOutputAudioDelta,
            None,
            Some("sess_live_1"),
            None,
            None,
            serde_json::json!({
                "sessionId": "sess_live_1",
                "audioBase64": "AA=="
            }),
        );

        assert_eq!(event.sequence, None);
        assert!(EventType::VoiceOutputAudioDelta.is_voice());
        assert!(!EventType::AssistantMessage.is_voice());
        assert_eq!(
            serde_json::to_value(EventType::VoiceOutputAudioDelta).unwrap(),
            serde_json::json!("voice-output-audio")
        );
        assert_eq!(subscription.recv().unwrap(), event);
    }

    #[test]
    fn runtime_output_backpressure_keeps_the_subscriber() {
        let hub = EventHub::default();
        let subscription = hub.subscribe();
        assert_eq!(hub.subscriber_count(), 1);

        for index in 0..(EVENT_SUBSCRIBER_CAPACITY + 64) {
            hub.publish(
                EventType::RuntimeOutput,
                Some("prj_1"),
                Some("ses_1"),
                None,
                Some(index as u64),
                serde_json::json!({ "chunk": index }),
            );
        }

        // A full hub must drop frames, not remove the relay subscriber.
        assert_eq!(hub.subscriber_count(), 1);
        assert!(subscription.try_recv().is_ok());
        assert!(EventType::RuntimeOutput.is_ephemeral_output());
    }
}
