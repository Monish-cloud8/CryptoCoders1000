//! Every bound the read-only context pipeline obeys, in one place.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextLimits {
    /// Largest single file FlagForge AI will ever open.
    pub max_read_bytes: u64,
    /// How deep the scan walks looking for candidate files.
    pub max_walk_depth: usize,
    /// How deep the displayed tree goes.
    pub max_tree_depth: usize,
    pub max_tree_entries: usize,
    pub max_scanned_entries: usize,
    pub max_candidate_files: usize,
    /// Files listed as relevant, with or without an excerpt.
    pub max_relevant_files: usize,
    /// Of those, how many are actually opened and excerpted.
    pub max_files_with_content: usize,
    /// Ceiling for one file's excerpt, counted on the line-numbered text.
    pub max_excerpt_chars: usize,
    /// Ceiling for all excerpts combined.
    pub max_total_context_chars: usize,
    /// Lines kept either side of a matching line so an excerpt reads sensibly.
    pub excerpt_context_lines: usize,
    /// Longest single line kept in an excerpt; longer lines are elided.
    pub max_line_chars: usize,
    pub max_declarations_per_file: usize,
    pub max_changed_files_preview: usize,
    /// Above this many entries the UI collapses the tree by default.
    pub large_project_entries: usize,
}

impl Default for ContextLimits {
    fn default() -> Self {
        Self {
            max_read_bytes: 512 * 1024,
            max_walk_depth: 4,
            max_tree_depth: 3,
            max_tree_entries: 300,
            max_scanned_entries: 5000,
            max_candidate_files: 1500,
            max_relevant_files: 12,
            max_files_with_content: 8,
            max_excerpt_chars: 12_000,
            max_total_context_chars: 60_000,
            excerpt_context_lines: 6,
            max_line_chars: 400,
            max_declarations_per_file: 40,
            max_changed_files_preview: 20,
            large_project_entries: 120,
        }
    }
}
