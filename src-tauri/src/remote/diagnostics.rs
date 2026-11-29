//! Bounded diagnostics for direct mobile connectivity.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_DIAGNOSTIC_CAPACITY: usize = 200;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticCode {
    ListenerStarted,
    ListenerStopped,
    ConnectionOpened,
    ServerBusy,
    HandshakeStarted,
    ProtocolIncompatible,
    PreAuthTimeout,
    AuthenticationRejected,
    Authenticated,
    FrameRejected,
    ReplayRejected,
    HeartbeatTimeout,
    DeviceRevoked,
    ConnectionClosed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticEvent {
    pub timestamp_ms: u64,
    pub code: DiagnosticCode,
    pub device_id: Option<String>,
    pub remote_addr: Option<String>,
    pub detail: Option<String>,
}

#[derive(Debug)]
pub struct DirectDiagnostics {
    capacity: usize,
    events: Mutex<VecDeque<DiagnosticEvent>>,
}

impl Default for DirectDiagnostics {
    fn default() -> Self {
        Self::new(DEFAULT_DIAGNOSTIC_CAPACITY)
    }
}

impl DirectDiagnostics {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            events: Mutex::new(VecDeque::with_capacity(capacity.max(1))),
        }
    }

    pub fn record(
        &self,
        code: DiagnosticCode,
        device_id: Option<&str>,
        remote_addr: Option<SocketAddr>,
        detail: Option<&str>,
    ) {
        let Ok(mut events) = self.events.lock() else {
            return;
        };
        while events.len() >= self.capacity {
            events.pop_front();
        }
        events.push_back(DiagnosticEvent {
            timestamp_ms: now_ms(),
            code,
            device_id: device_id.map(|value| value.chars().take(128).collect()),
            remote_addr: remote_addr.map(|value| value.to_string()),
            detail: detail.map(|value| value.chars().take(240).collect()),
        });
    }

    pub fn snapshot(&self) -> Vec<DiagnosticEvent> {
        self.events
            .lock()
            .map(|events| events.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        if let Ok(mut events) = self.events.lock() {
            events.clear();
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_is_bounded_and_ordered() {
        let diagnostics = DirectDiagnostics::new(2);
        diagnostics.record(DiagnosticCode::ConnectionOpened, None, None, Some("one"));
        diagnostics.record(DiagnosticCode::HandshakeStarted, None, None, Some("two"));
        diagnostics.record(
            DiagnosticCode::Authenticated,
            Some("device"),
            None,
            Some("three"),
        );
        let events = diagnostics.snapshot();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].code, DiagnosticCode::HandshakeStarted);
        assert_eq!(events[1].code, DiagnosticCode::Authenticated);
        assert_eq!(events[1].device_id.as_deref(), Some("device"));
    }
}
