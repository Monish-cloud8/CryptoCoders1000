//! The pre-workspace storage format.
//!
//! Only the shapes survive: they are read once so `records::load` can migrate
//! the old `recent-projects.json` into the workspace, and never written again.
//! `now_millis` lives here because every record type already depends on it.

use crate::detect::ProjectDetectionResult;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Per-process uniqueness for persisted identities created concurrently.
///
/// Milliseconds alone collide as soon as two launches share a clock tick. The
/// process id separates app instances and this counter separates every caller
/// inside one instance, including callers on different blocking threads.
static ID_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn unique_id(prefix: &str) -> String {
    let sequence = ID_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!(
        "{prefix}_{}_{}_{}",
        now_millis(),
        std::process::id(),
        sequence
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectProfile {
    pub name: String,
    pub path: String,
    pub detection: ProjectDetectionResult,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecentProject {
    #[serde(flatten)]
    pub profile: ProjectProfile,
    pub last_opened: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn the_legacy_shape_still_round_trips_for_migration() {
        let entry = RecentProject {
            profile: ProjectProfile {
                name: "alpha".to_string(),
                path: "/projects/alpha".to_string(),
                detection: ProjectDetectionResult {
                    is_git_repo: true,
                    languages: vec!["Rust".to_string()],
                    framework: Some("Tauri".to_string()),
                    is_empty: false,
                },
            },
            last_opened: 1234,
        };

        let json = serde_json::to_string(&entry).unwrap();
        let parsed: RecentProject = serde_json::from_str(&json).unwrap();

        assert_eq!(parsed, entry);
        assert!(json.contains("lastOpened"));
        assert!(json.contains("\"path\""));
    }

    #[test]
    fn ids_created_concurrently_never_share_an_identity() {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                std::thread::spawn(|| (0..256).map(|_| unique_id("swr")).collect::<Vec<String>>())
            })
            .collect();
        let ids: Vec<_> = workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect();
        let unique: BTreeSet<_> = ids.iter().collect();

        assert_eq!(unique.len(), ids.len());
        assert!(ids.iter().all(|id| {
            id.starts_with("swr_")
                && id
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '_')
        }));
    }
}
