//! Task requests and prompt validation.
//!
//! Persistence lives in [`crate::records`]; this module owns the shapes the UI
//! speaks and the rules a request has to satisfy.

use crate::classify::{ModelDecision, TaskClassification};
use crate::context::ProjectContext;
use crate::plan::TaskPlan;
use serde::{Deserialize, Serialize};

pub const MIN_PROMPT_CHARS: usize = 5;
pub const MAX_PROMPT_CHARS: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    Draft,
    Planned,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskRequest {
    pub id: String,
    pub project_path: String,
    pub prompt: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub status: TaskStatus,
}

/// The full outcome of one planning run, as the UI consumes it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanResult {
    pub task_request: TaskRequest,
    pub context: ProjectContext,
    pub classification: TaskClassification,
    pub decision: ModelDecision,
    pub plan: TaskPlan,
}

/// The one-draft-one-plan view the current UI still uses, built from records.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTaskState {
    pub draft: Option<TaskRequest>,
    pub latest_plan: Option<PlanResult>,
}

/// Trims and length-checks a request. Drafts skip the minimum so a
/// half-typed prompt still saves; planning requires the full range.
pub fn validate_prompt(prompt: &str, require_minimum: bool) -> Result<String, String> {
    let trimmed = prompt.trim();
    let length = trimmed.chars().count();

    if length > MAX_PROMPT_CHARS {
        return Err(format!(
            "Your request is {length} characters. The limit is {MAX_PROMPT_CHARS}."
        ));
    }
    if require_minimum && length < MIN_PROMPT_CHARS {
        return Err(format!(
            "Describe what you want to build in at least {MIN_PROMPT_CHARS} characters."
        ));
    }

    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_requests_below_the_minimum_when_planning() {
        assert!(validate_prompt("hi", true).is_err());
        assert!(validate_prompt("    ", true).is_err());
        assert!(validate_prompt("add a toggle", true).is_ok());
    }

    #[test]
    fn drafts_may_be_shorter_than_the_planning_minimum() {
        assert_eq!(validate_prompt("hi", false).unwrap(), "hi");
        assert_eq!(validate_prompt("", false).unwrap(), "");
    }

    #[test]
    fn rejects_requests_over_the_maximum() {
        let too_long = "a".repeat(MAX_PROMPT_CHARS + 1);
        assert!(validate_prompt(&too_long, true).is_err());
        assert!(validate_prompt(&too_long, false).is_err());

        let at_limit = "a".repeat(MAX_PROMPT_CHARS);
        assert!(validate_prompt(&at_limit, true).is_ok());
    }

    #[test]
    fn counts_characters_not_bytes() {
        let emoji = "🙂".repeat(MAX_PROMPT_CHARS);
        assert!(validate_prompt(&emoji, true).is_ok());
    }

    #[test]
    fn validation_trims_surrounding_whitespace() {
        assert_eq!(
            validate_prompt("  add a toggle  ", true).unwrap(),
            "add a toggle"
        );
    }
}
