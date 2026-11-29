//! A ProofCheck workspace: a named, remembered pairing of a project directory
//! with the profile discovered for it and the history of scans run against it.
//! The user picks the directory once; the workspace keeps the absolute path so
//! reopening never asks again unless the folder moved or access was lost.
//!
//! This module owns the record and the pure list operations. Directory
//! validation, discovery and scan execution live in `lib.rs`, which has the
//! filesystem and the session manager.

use serde::{Deserialize, Serialize};

use super::discovery::ProjectProfile;
use super::scan::{ScanRecord, SCAN_HISTORY};

pub const MAX_NAME_CHARS: usize = 72;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheckWorkspace {
    pub id: String,
    pub name: String,
    /// The canonical absolute path chosen at creation. Never derived from the
    /// renderer after that.
    pub project_dir: String,
    pub profile: ProjectProfile,
    pub created_at: u64,
    #[serde(default)]
    pub last_scan_at: Option<u64>,
    /// Whether the directory was reachable and readable at the last check.
    #[serde(default = "default_true")]
    pub folder_accessible: bool,
    pub scans: Vec<ScanRecord>,
}

fn default_true() -> bool {
    true
}

impl ProofCheckWorkspace {
    /// Inserts or replaces a scan by id, newest-first, and prunes terminal
    /// history beyond the cap. A live scan is never pruned.
    pub fn upsert_scan(&mut self, scan: ScanRecord) {
        self.last_scan_at = Some(scan.started_at.max(self.last_scan_at.unwrap_or(0)));
        match self
            .scans
            .iter_mut()
            .find(|existing| existing.id == scan.id)
        {
            Some(existing) => *existing = scan,
            None => self.scans.insert(0, scan),
        }
        self.prune_history();
    }

    fn prune_history(&mut self) {
        let terminal: Vec<usize> = self
            .scans
            .iter()
            .enumerate()
            .filter(|(_, scan)| !scan.status.is_live())
            .map(|(index, _)| index)
            .collect();
        if terminal.len() <= SCAN_HISTORY {
            return;
        }
        // Drop the oldest terminal scans (highest indices, since newest-first).
        let to_drop = terminal.len() - SCAN_HISTORY;
        for index in terminal.iter().rev().take(to_drop) {
            self.scans.remove(*index);
        }
    }

    /// The next per-workspace scan number.
    pub fn next_scan_number(&self) -> u32 {
        self.scans.iter().map(|scan| scan.number).max().unwrap_or(0) + 1
    }
    // Selecting the previous completed scan for history comparison is done on
    // the renderer (`previousCompleted` in `proofcheck2.ts`), beside the
    // comparison it feeds.
}

/// Trims and bounds a user-supplied workspace name. Empty names are rejected.
pub fn clean_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("A workspace needs a name.".to_string());
    }
    let cleaned: String = trimmed.chars().take(MAX_NAME_CHARS).collect();
    Ok(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proofcheck::discovery::{ProjectProfile, ProjectType};
    use crate::proofcheck::scan::{ScanCompletionStatus, ScanMode, ScanStatus};

    fn profile() -> ProjectProfile {
        ProjectProfile {
            project_type: ProjectType::WebApp,
            frameworks: vec!["React".into()],
            languages: vec!["TypeScript".into()],
            package_managers: vec!["npm".into()],
            has_backend: false,
            has_frontend: true,
            has_database: false,
            has_api: false,
            has_authentication: false,
            has_ai: false,
            has_containers: false,
            has_infrastructure: false,
            has_mobile: false,
            is_git_repo: true,
            is_empty: false,
            manifests: vec![],
            evidence: vec![],
            discovery: Default::default(),
        }
    }

    fn workspace() -> ProofCheckWorkspace {
        ProofCheckWorkspace {
            id: "pcw_1".into(),
            name: "App Launch".into(),
            project_dir: "/tmp/app".into(),
            profile: profile(),
            created_at: 1,
            last_scan_at: None,
            folder_accessible: true,
            scans: vec![],
        }
    }

    fn scan(id: &str, number: u32, status: ScanStatus, started: u64) -> ScanRecord {
        ScanRecord {
            id: id.into(),
            workspace_id: "pcw_1".into(),
            number,
            mode: ScanMode::Standard,
            status,
            completion_status: ScanCompletionStatus::Complete,
            profile: profile(),
            started_at: started,
            finished_at: None,
            stages: vec![],
            timeline: vec![],
            findings: vec![],
            command_checks: vec![],
            coverage: vec![],
            breakdown: None,
            summary: None,
            final_review: None,
            agent_runtime: None,
            runtime_target: None,
            runtime_candidates: vec![],
            checks_skipped: vec![],
            tools_unavailable: vec![],
            files_analyzed: 0,
            dependencies_checked: 0,
            routes_tested: 0,
            analysis_symbols: 0,
            analysis_edges: 0,
            repo_dirty_before: false,
            repo_modified: false,
            failure_reason: None,
            investigation: None,
        }
    }

    #[test]
    fn clean_name_rejects_empty() {
        assert!(clean_name("   ").is_err());
        assert_eq!(clean_name("  My App  ").unwrap(), "My App");
    }

    #[test]
    fn upsert_inserts_newest_first_and_bumps_number() {
        let mut ws = workspace();
        assert_eq!(ws.next_scan_number(), 1);
        ws.upsert_scan(scan("s1", 1, ScanStatus::Complete, 10));
        assert_eq!(ws.next_scan_number(), 2);
        ws.upsert_scan(scan("s2", 2, ScanStatus::Complete, 20));
        assert_eq!(ws.scans[0].id, "s2"); // newest first
        assert_eq!(ws.last_scan_at, Some(20));
    }

    #[test]
    fn upsert_replaces_by_id() {
        let mut ws = workspace();
        ws.upsert_scan(scan("s1", 1, ScanStatus::Running, 10));
        let mut done = scan("s1", 1, ScanStatus::Complete, 10);
        done.files_analyzed = 5;
        ws.upsert_scan(done);
        assert_eq!(ws.scans.len(), 1);
        assert_eq!(ws.scans[0].status, ScanStatus::Complete);
    }

    #[test]
    fn history_prunes_terminal_but_keeps_live() {
        let mut ws = workspace();
        // One live scan plus more terminal scans than the cap.
        ws.upsert_scan(scan("live", 999, ScanStatus::Running, 1));
        for i in 0..(SCAN_HISTORY as u32 + 5) {
            ws.upsert_scan(scan(
                &format!("s{i}"),
                i,
                ScanStatus::Complete,
                100 + i as u64,
            ));
        }
        let live_kept = ws.scans.iter().any(|s| s.id == "live");
        assert!(live_kept, "the live scan must never be pruned");
        let terminal = ws.scans.iter().filter(|s| !s.status.is_live()).count();
        assert!(terminal <= SCAN_HISTORY);
    }
}
