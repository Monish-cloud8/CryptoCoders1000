//! Stage timings for one turn of work, as a line-per-stage JSONL log.
//!
//! Total turn time says nothing useful: the fix depends entirely on which stage
//! owns the seconds. So every stage is measured on its own and written out as
//! it finishes, rather than accumulated into a total.
//!
//! Off unless `PROOFSTACK_TIMING` is set, so an ordinary run pays nothing but a
//! `OnceLock` read. The path is `PROOFSTACK_TIMING_LOG`, defaulting to
//! `~/proofstack-timings.jsonl`.
//!
//! ponytail: append-only JSONL with a mutex around the file handle. If the log
//! ever costs measurable time in the thing it measures, buffer it on a channel.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn log_file() -> Option<&'static Mutex<std::fs::File>> {
    static FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        std::env::var_os("PROOFSTACK_TIMING")?;
        let path = std::env::var_os("PROOFSTACK_TIMING_LOG")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| PathBuf::from(home).join("proofstack-timings.jsonl"))
            })?;
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
            .map(Mutex::new)
    })
    .as_ref()
}

pub fn enabled() -> bool {
    log_file().is_some()
}

fn unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis())
        .unwrap_or(0)
}

/// Writes one record. `ms` is the stage's own duration; `detail` is whatever
/// makes the number actionable — a count, a byte size, a session id.
pub fn emit(stage: &str, ms: u128, detail: &str) {
    let Some(file) = log_file() else { return };
    let line = format!(
        "{{\"t\":{},\"stage\":\"{}\",\"ms\":{},\"detail\":{}}}\n",
        unix_millis(),
        stage,
        ms,
        serde_json::to_string(detail).unwrap_or_else(|_| "\"\"".to_string()),
    );
    if let Ok(mut handle) = file.lock() {
        let _ = handle.write_all(line.as_bytes());
        let _ = handle.flush();
    }
}

/// A point in time worth naming — first byte out of a PTY, an approval landing.
///
/// No production caller since the Proof Agent was removed; kept because it is
/// part of this module's entry-point contract, which its tests cover.
#[allow(dead_code)]
pub fn mark(stage: &str, detail: &str) {
    emit(stage, 0, detail);
}

/// Times the block it wraps. Emits on drop, so an early return is still measured.
pub struct Span {
    stage: &'static str,
    detail: String,
    started: Instant,
}

impl Span {
    pub fn new(stage: &'static str) -> Self {
        Self {
            stage,
            detail: String::new(),
            started: Instant::now(),
        }
    }

    /// Attaches the number that makes this span mean something. Cheap enough to
    /// call unconditionally; the string is only written if logging is on.
    pub fn detail(&mut self, detail: impl Into<String>) {
        if enabled() {
            self.detail = detail.into();
        }
    }

    pub fn elapsed_ms(&self) -> u128 {
        self.started.elapsed().as_millis()
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        emit(self.stage, self.elapsed_ms(), &self.detail);
    }
}

/// `let _s = span!("stage")` — or `let mut s = span!("stage")` to add detail.
#[macro_export]
macro_rules! span {
    ($stage:expr) => {
        $crate::timing::Span::new($stage)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_measures_its_own_block_and_not_the_program() {
        let span = Span::new("test");
        std::thread::sleep(std::time::Duration::from_millis(20));
        let measured = span.elapsed_ms();
        assert!(measured >= 20, "span measured {measured}ms, expected >= 20");
        assert!(
            measured < 2_000,
            "span measured {measured}ms, expected < 2000"
        );
    }

    #[test]
    fn logging_off_by_default_costs_nothing_and_never_panics() {
        // No PROOFSTACK_TIMING in a plain test process: every entry point is a
        // no-op rather than an unwrap on a missing file.
        assert!(!enabled());
        emit("stage", 5, "detail");
        mark("stage", "detail");
        drop(Span::new("stage"));
    }
}
