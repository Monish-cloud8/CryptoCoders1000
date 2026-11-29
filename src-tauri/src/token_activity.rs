//! Token activity collected from the local histories written by installed CLIs.
//!
//! This module intentionally reads provider-owned records instead of trying to
//! infer usage from prompt length, process output, or FlagForge AI's own chats.
//! Each supported provider has a small adapter because their on-disk formats are
//! different. A provider with no readable history is returned as installed but
//! unavailable, so the UI never presents an invented zero as real usage.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use serde_json::Value;

use crate::agents::AgentKind;
use crate::runtime::{RuntimeDetection, RuntimeInstallationStatus};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TokenActivityRecord {
    pub provider_id: String,
    pub tokens: u64,
    pub timestamp: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TokenActivityProvider {
    pub provider_id: String,
    pub display_name: String,
    pub icon_key: String,
    pub data_available: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TokenActivitySnapshot {
    pub scanned_at: i64,
    pub records: Vec<TokenActivityRecord>,
    pub providers: Vec<TokenActivityProvider>,
}

const CLAUDE: &str = crate::agents::AGENT_CLAUDE_CODE;
const CODEX: &str = crate::agents::AGENT_CODEX_CLI;
const GEMINI: &str = crate::agents::AGENT_GEMINI_CLI;
const OPENCODE: &str = crate::agents::AGENT_OPENCODE;

fn supports_history(runtime_id: &str) -> bool {
    matches!(runtime_id, CLAUDE | CODEX | GEMINI | OPENCODE)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    size: u64,
    modified: Option<SystemTime>,
    sqlite_wal: Option<(u64, Option<SystemTime>)>,
}

#[derive(Debug, Clone)]
struct CachedFile {
    stamp: FileStamp,
    records: Vec<TokenActivityRecord>,
}

fn token_history_cache() -> &'static Mutex<HashMap<PathBuf, CachedFile>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedFile>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = fs::metadata(path).ok()?;
    let sqlite_wal = if path.extension().and_then(|extension| extension.to_str()) == Some("db") {
        let mut wal_path = path.as_os_str().to_os_string();
        wal_path.push("-wal");
        fs::metadata(PathBuf::from(wal_path))
            .ok()
            .map(|metadata| (metadata.len(), metadata.modified().ok()))
    } else {
        None
    };
    Some(FileStamp {
        size: metadata.len(),
        modified: metadata.modified().ok(),
        sqlite_wal,
    })
}

/// Reuses a provider file's parsed records until its size or modification time
/// changes. Directory traversal still notices new/deleted sessions, while the
/// expensive JSON/SQLite work is limited to files that moved.
fn cached_file_records(
    path: &Path,
    parse: impl FnOnce() -> Vec<TokenActivityRecord>,
) -> Vec<TokenActivityRecord> {
    let stamp = file_stamp(path);
    let mut cache = token_history_cache()
        .lock()
        .expect("token activity cache lock");
    if let Some(cached) = cache.get(path) {
        if stamp.as_ref() == Some(&cached.stamp) {
            return cached.records.clone();
        }
    }

    let records = parse();
    if let Some(stamp) = stamp {
        cache.insert(
            path.to_path_buf(),
            CachedFile {
                stamp,
                records: records.clone(),
            },
        );
    } else {
        cache.remove(path);
    }
    records
}

/// Scans every installed CLI with a provider-specific local history adapter.
pub fn collect(runtimes: &[RuntimeDetection]) -> TokenActivitySnapshot {
    let home = home_dir();
    let mut records = Vec::new();
    let mut providers = Vec::new();

    for runtime in runtimes.iter().filter(|runtime| {
        runtime.kind == AgentKind::Cli
            && runtime.installation_status == RuntimeInstallationStatus::Installed
            && supports_history(&runtime.runtime_id)
    }) {
        let before = records.len();
        if let Some(home) = home.as_deref() {
            match runtime.runtime_id.as_str() {
                CLAUDE => collect_claude(home, &mut records),
                CODEX => collect_codex(home, &mut records),
                GEMINI => collect_gemini(home, &mut records),
                OPENCODE => collect_opencode(home, &mut records),
                _ => {}
            }
        }

        let data_available = records.len() > before;
        let note = (!data_available).then(|| "No local token usage records found.".to_string());
        providers.push(TokenActivityProvider {
            provider_id: runtime.runtime_id.clone(),
            display_name: runtime.display_name.clone(),
            icon_key: runtime.icon_key.clone(),
            data_available,
            note,
        });
    }

    records.sort_by_key(|record| record.timestamp);
    TokenActivitySnapshot {
        scanned_at: now_millis(),
        records,
        providers,
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn collect_claude(home: &Path, records: &mut Vec<TokenActivityRecord>) {
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".claude"));
    let root = config.join("projects");
    visit_files(&root, &mut |path| {
        if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl") {
            return;
        }
        records.extend(cached_file_records(path, || {
            let fallback_timestamp = file_timestamp(path);
            let Ok(file) = fs::File::open(path) else {
                return Vec::new();
            };
            BufReader::new(file)
                .lines()
                .map_while(Result::ok)
                .filter_map(|line| {
                    let event = serde_json::from_str::<Value>(&line).ok()?;
                    if event.get("type").and_then(Value::as_str) != Some("assistant") {
                        return None;
                    }
                    let usage = event.pointer("/message/usage")?;
                    let tokens = sum_fields(
                        usage,
                        &[
                            "input_tokens",
                            "output_tokens",
                            "cache_creation_input_tokens",
                            "cache_read_input_tokens",
                        ],
                    );
                    (tokens > 0).then(|| TokenActivityRecord {
                        provider_id: CLAUDE.to_string(),
                        tokens,
                        timestamp: event_timestamp(&event)
                            .or(fallback_timestamp)
                            .unwrap_or_else(now_millis),
                    })
                })
                .collect()
        }));
    });
}

fn collect_codex(home: &Path, records: &mut Vec<TokenActivityRecord>) {
    let config = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    let root = config.join("sessions");
    visit_files(&root, &mut |path| {
        if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl") {
            return;
        }
        records.extend(cached_file_records(path, || {
            let fallback_timestamp = file_timestamp(path);
            let Ok(file) = fs::File::open(path) else {
                return Vec::new();
            };
            let mut previous_total = 0_u64;
            let mut parsed = Vec::new();
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                let Ok(event) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if event.pointer("/payload/type").and_then(Value::as_str) != Some("token_count") {
                    continue;
                }
                let Some(total) = event
                    .pointer("/payload/info/total_token_usage/total_tokens")
                    .and_then(Value::as_u64)
                else {
                    continue;
                };
                // Codex stores a cumulative total per rollout. Record only the
                // delta so repeated token_count events never inflate the graph.
                if total <= previous_total {
                    previous_total = total;
                    continue;
                }
                parsed.push(TokenActivityRecord {
                    provider_id: CODEX.to_string(),
                    tokens: total - previous_total,
                    timestamp: event_timestamp(&event)
                        .or(fallback_timestamp)
                        .unwrap_or_else(now_millis),
                });
                previous_total = total;
            }
            parsed
        }));
    });
}

fn collect_gemini(home: &Path, records: &mut Vec<TokenActivityRecord>) {
    let root = home.join(".gemini/tmp");
    visit_files(&root, &mut |path| {
        let extension = path.extension().and_then(|extension| extension.to_str());
        if !matches!(extension, Some("json") | Some("jsonl")) {
            return;
        }
        records.extend(cached_file_records(path, || {
            let Ok(text) = fs::read_to_string(path) else {
                return Vec::new();
            };
            let fallback_timestamp = file_timestamp(path);
            let mut parsed = Vec::new();
            for value in json_values(&text, extension == Some("jsonl")) {
                let messages = value
                    .get("messages")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_else(|| vec![value]);
                for value in messages {
                    let Some(message) = value.as_object() else {
                        continue;
                    };
                    if message.get("type").and_then(Value::as_str) != Some("gemini") {
                        continue;
                    }
                    let Some(tokens) = message.get("tokens") else {
                        continue;
                    };
                    let total = token_object_total(tokens);
                    if total == 0 {
                        continue;
                    }
                    parsed.push(TokenActivityRecord {
                        provider_id: GEMINI.to_string(),
                        tokens: total,
                        timestamp: event_timestamp(&value)
                            .or(fallback_timestamp)
                            .unwrap_or_else(now_millis),
                    });
                }
            }
            parsed
        }));
    });
}

fn collect_opencode(home: &Path, records: &mut Vec<TokenActivityRecord>) {
    let path = opencode_database_path(home);
    if !path.is_file() {
        return;
    }
    records.extend(cached_file_records(&path, || {
        let Ok(connection) = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        else {
            return Vec::new();
        };
        let Ok(mut statement) = connection.prepare(
            "SELECT time_created, data FROM message WHERE json_extract(data, '$.role') = 'assistant'",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = statement.query_map([], |row| {
            let timestamp = row.get::<_, i64>(0)?;
            let data = row.get::<_, String>(1)?;
            Ok((timestamp, data))
        }) else {
            return Vec::new();
        };
        rows.flatten()
            .filter_map(|row| {
                let message = serde_json::from_str::<Value>(&row.1).ok()?;
                let tokens = message.get("tokens")?;
                let total = token_object_total(tokens);
                (total > 0).then(|| TokenActivityRecord {
                    provider_id: OPENCODE.to_string(),
                    tokens: total,
                    timestamp: normalize_epoch(row.0),
                })
            })
            .collect()
    }));
}

fn opencode_database_path(home: &Path) -> PathBuf {
    if let Some(data_dir) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(data_dir).join("opencode/opencode.db");
    }
    #[cfg(windows)]
    if let Some(data_dir) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(data_dir).join("opencode/opencode.db");
    }
    home.join(".local/share/opencode/opencode.db")
}

fn visit_files(root: &Path, callback: &mut impl FnMut(&Path)) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            visit_files(&path, callback);
        } else if file_type.is_file() {
            callback(&path);
        }
    }
}

fn json_values(text: &str, lines: bool) -> Vec<Value> {
    if lines {
        return text
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .collect();
    }
    match serde_json::from_str::<Value>(text).ok() {
        Some(Value::Array(values)) => values,
        Some(value) => vec![value],
        None => Vec::new(),
    }
}

fn sum_fields(value: &Value, fields: &[&str]) -> u64 {
    fields
        .iter()
        .filter_map(|field| value.get(*field).and_then(Value::as_u64))
        .sum()
}

fn token_object_total(tokens: &Value) -> u64 {
    if let Some(total) = tokens.get("total").and_then(Value::as_u64) {
        return total;
    }
    let cache = tokens.get("cache");
    sum_fields(
        tokens,
        &["input", "output", "reasoning", "thoughts", "tool", "cached"],
    ) + cache
        .map(|value| sum_fields(value, &["read", "write"]))
        .unwrap_or(0)
}

fn event_timestamp(event: &Value) -> Option<i64> {
    let value = event.get("timestamp")?;
    if let Some(number) = value.as_i64() {
        return Some(normalize_epoch(number));
    }
    value.as_str().and_then(parse_rfc3339)
}

fn file_timestamp(path: &Path) -> Option<i64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64)
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn normalize_epoch(value: i64) -> i64 {
    if value.abs() < 100_000_000_000 {
        value.saturating_mul(1_000)
    } else {
        value
    }
}

/// Parses the RFC3339 timestamps used by the providers without introducing a
/// date/time dependency into the native shell.
pub(crate) fn parse_rfc3339(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.len() < 19 {
        return None;
    }
    let year = digits(bytes, 0, 4)?;
    let month = digits(bytes, 5, 2)?;
    let day = digits(bytes, 8, 2)?;
    let hour = digits(bytes, 11, 2)?;
    let minute = digits(bytes, 14, 2)?;
    let second = digits(bytes, 17, 2)?;
    let mut cursor = 19;
    let mut millis = 0_i64;
    if bytes.get(cursor) == Some(&b'.') {
        cursor += 1;
        let start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        let fraction = &value[start..cursor];
        let padded = format!("{fraction:0<3}");
        millis = padded.get(..3)?.parse().ok()?;
    }
    let offset_minutes = match bytes.get(cursor) {
        Some(b'Z') | Some(b'z') => 0,
        Some(b'+' | b'-') => {
            let sign = if bytes[cursor] == b'+' { 1_i64 } else { -1_i64 };
            let offset_hour = digits(bytes, cursor + 1, 2)?;
            let minute_start = if bytes.get(cursor + 3) == Some(&b':') {
                cursor + 4
            } else {
                cursor + 3
            };
            let offset_minute = digits(bytes, minute_start, 2)?;
            sign * (offset_hour * 60 + offset_minute)
        }
        _ => return None,
    };
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    Some(
        (days * 86_400 + hour * 3_600 + minute * 60 + second - offset_minutes * 60) * 1_000
            + millis,
    )
}

fn digits(bytes: &[u8], start: usize, length: usize) -> Option<i64> {
    let end = start.checked_add(length)?;
    let slice = bytes.get(start..end)?;
    if !slice.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(slice).ok()?.parse().ok()
}

fn days_from_civil(year: i64, month: i64, day: i64) -> Option<i64> {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("proofstack-token-activity-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn parses_provider_timestamps_to_epoch_millis() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(
            parse_rfc3339("2026-08-30T17:00:00-05:00"),
            parse_rfc3339("2026-08-30T22:00:00Z")
        );
    }

    #[test]
    fn sums_nested_and_flat_token_shapes() {
        let value = serde_json::json!({
            "input": 10,
            "output": 4,
            "reasoning": 2,
            "cache": { "read": 6, "write": 3 }
        });
        assert_eq!(token_object_total(&value), 25);
        assert_eq!(
            token_object_total(&serde_json::json!({ "total": 18, "input": 10 })),
            18
        );
    }

    #[test]
    fn reads_gemini_message_arrays_and_jsonl_values() {
        let values = json_values(
            r#"{"messages":[{"type":"gemini","tokens":{"input":4,"output":3}}]}"#,
            false,
        );
        let messages = values[0].get("messages").and_then(Value::as_array).unwrap();
        assert_eq!(token_object_total(&messages[0]["tokens"]), 7);

        let lines = json_values(
            "{\"type\":\"gemini\",\"tokens\":{\"total\":9}}\n{\"type\":\"user\"}",
            true,
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(token_object_total(&lines[0]["tokens"]), 9);
    }

    #[test]
    fn reads_claude_usage_from_assistant_transcripts() {
        let root = temp_root("claude");
        let dir = root.join(".claude/projects/example");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("session.jsonl"),
            r#"{"type":"assistant","timestamp":"2026-08-30T22:00:00Z","message":{"usage":{"input_tokens":10,"output_tokens":4,"cache_creation_input_tokens":3,"cache_read_input_tokens":8}}}"#,
        )
        .unwrap();

        let mut records = Vec::new();
        collect_claude(&root, &mut records);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].provider_id, CLAUDE);
        assert_eq!(records[0].tokens, 25);
        assert_eq!(
            records[0].timestamp,
            parse_rfc3339("2026-08-30T22:00:00Z").unwrap()
        );
    }

    #[test]
    fn invalidates_cached_history_when_a_file_changes() {
        let root = temp_root("cache-refresh");
        let dir = root.join(".claude/projects/example");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.jsonl");
        fs::write(
            &path,
            r#"{"type":"assistant","message":{"usage":{"input_tokens":10,"output_tokens":4}}}"#,
        )
        .unwrap();

        let mut first = Vec::new();
        collect_claude(&root, &mut first);
        assert_eq!(first[0].tokens, 14);

        fs::write(
            &path,
            r#"{"type":"assistant","message":{"usage":{"input_tokens":100,"output_tokens":40,"cache_read_input_tokens":8}}}"#,
        )
        .unwrap();
        let mut second = Vec::new();
        collect_claude(&root, &mut second);
        assert_eq!(second[0].tokens, 148);
    }

    #[test]
    fn turns_codex_cumulative_token_events_into_deltas() {
        let root = temp_root("codex");
        let dir = root.join(".codex/sessions/2026/08/30");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("rollout.jsonl"),
            concat!(
                r#"{"type":"event_msg","timestamp":"2026-08-30T20:00:00Z","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":10}}}}"#,
                "\n",
                r#"{"type":"event_msg","timestamp":"2026-08-30T20:01:00Z","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":22}}}}"#,
            ),
        )
        .unwrap();

        let mut records = Vec::new();
        collect_codex(&root, &mut records);
        assert_eq!(
            records
                .iter()
                .map(|record| record.tokens)
                .collect::<Vec<_>>(),
            [10, 12]
        );
    }

    #[test]
    fn normalizes_seconds_and_milliseconds() {
        assert_eq!(normalize_epoch(1_700_000_000), 1_700_000_000_000);
        assert_eq!(normalize_epoch(1_700_000_000_000), 1_700_000_000_000);
    }

    #[test]
    fn generic_path_commands_are_not_token_providers() {
        assert!(supports_history(CLAUDE));
        assert!(supports_history(CODEX));
        assert!(supports_history(GEMINI));
        assert!(supports_history(OPENCODE));
        assert!(!supports_history("cli-["));
        assert!(!supports_history("cli-2to3"));
        assert!(!supports_history("cli-2to3-3-10"));
    }
}
