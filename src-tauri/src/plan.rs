//! Deterministic mock planning provider.
//!
//! Produces a structured plan from the read-only context so the whole flow works
//! without any model API. It writes nothing and runs nothing.

use crate::classify::{ModelDecision, ModelTier, TaskClassification, TaskComplexity};
use crate::context::{ProjectContext, RelevantFile};
use crate::store::now_millis;
use crate::task::TaskRequest;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

/// A file the plan expects to change, with the evidence that put it there.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", from = "StoredAffectedArea")]
pub struct AffectedArea {
    pub path: String,
    /// Concise, evidence-derived: a declaration match, a content signal or a
    /// specific excerpt line. Never a copy of the source itself.
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImplementationStep {
    pub order: usize,
    pub title: String,
    pub detail: String,
    pub area: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceCriterion {
    pub id: String,
    pub statement: String,
    pub how_to_verify: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlanRisk {
    pub id: String,
    pub description: String,
    pub severity: String,
    pub mitigation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskPlan {
    pub id: String,
    pub task_request_id: String,
    pub summary: String,
    pub assumptions: Vec<String>,
    pub likely_affected_areas: Vec<AffectedArea>,
    pub implementation_steps: Vec<ImplementationStep>,
    pub acceptance_criteria: Vec<AcceptanceCriterion>,
    pub risks: Vec<PlanRisk>,
    pub verification_strategy: Vec<String>,
    pub selected_model_tier: ModelTier,
    pub generated_at: u64,
    /// Always empty in this milestone: planning never edits the project.
    pub changed_files: Vec<String>,
    pub notices: Vec<String>,
    pub is_mock: bool,
}

/// Plans written before areas carried evidence stored a bare path string.
#[derive(Deserialize)]
#[serde(untagged)]
enum StoredAffectedArea {
    Current { path: String, reason: String },
    LegacyPath(String),
}

impl From<StoredAffectedArea> for AffectedArea {
    fn from(stored: StoredAffectedArea) -> Self {
        match stored {
            StoredAffectedArea::Current { path, reason } => AffectedArea { path, reason },
            StoredAffectedArea::LegacyPath(path) => AffectedArea {
                path,
                reason: "Recorded before FlagForge AI captured evidence for affected areas"
                    .to_string(),
            },
        }
    }
}

fn short(prompt: &str, limit: usize) -> String {
    let trimmed = prompt.trim();
    if trimmed.chars().count() <= limit {
        return trimmed.to_string();
    }
    let cut: String = trimmed.chars().take(limit).collect();
    format!("{}…", cut.trim_end())
}

/// How many files were opened and excerpted, as opposed to name-matched.
fn excerpted_count(context: &ProjectContext) -> usize {
    context
        .relevant_files
        .iter()
        .filter(|file| file.content_preview.is_some())
        .count()
}

const AFFECTED_AREA_MIN_EVIDENCE: u32 = 6;

fn reason_weight(reason: &str) -> u32 {
    if reason.starts_with("Structural match:") {
        10
    } else if reason.starts_with("Declaration matches request:") {
        9
    } else if reason.starts_with("Executable source matches related request terms") {
        7
    } else if reason.starts_with("Referenced by strongly relevant file") {
        6
    } else if reason.starts_with("Filename matches your request")
        || reason.starts_with("Folder name matches your request")
        || reason.starts_with("Executable source matches request")
    {
        3
    } else if reason.starts_with("Filename weakly matches")
        || reason.starts_with("Folder weakly matches")
        || reason.starts_with("Declaration weakly matches")
        || reason.starts_with("String literal matches")
        || reason.starts_with("Comment matches")
        || reason.starts_with("Test or fixture matches")
        || reason.starts_with("Documentation matches")
    {
        1
    } else {
        0
    }
}

fn evidence_score(file: &RelevantFile) -> u32 {
    let content = file
        .reasons
        .iter()
        .filter(|reason| {
            reason.starts_with("Structural match:")
                || reason.starts_with("Declaration matches request:")
                || reason.starts_with("Declaration weakly matches")
                || reason.starts_with("Executable source")
                || reason.starts_with("String literal")
                || reason.starts_with("Comment")
                || reason.starts_with("Test or fixture")
                || reason.starts_with("Documentation")
                || reason.starts_with("Referenced by strongly relevant file")
        })
        .map(|reason| reason_weight(reason))
        .max()
        .unwrap_or(0);
    let name = file
        .reasons
        .iter()
        .filter(|reason| reason.starts_with("Filename") || reason.starts_with("Folder"))
        .map(|reason| reason_weight(reason))
        .max()
        .unwrap_or(0);

    content.max(content.saturating_add(name).min(10))
}

fn evidence(file: &RelevantFile) -> String {
    file.reasons
        .iter()
        .max_by_key(|reason| reason_weight(reason))
        .cloned()
        .unwrap_or_else(|| "No strong affected-area evidence".to_string())
}

/// Files whose contents back them up come first; a name-only match never
/// outranks a declaration match.
fn affected_areas(context: &ProjectContext) -> Vec<AffectedArea> {
    let mut ranked: Vec<&RelevantFile> = context
        .relevant_files
        .iter()
        .filter(|file| evidence_score(file) >= AFFECTED_AREA_MIN_EVIDENCE)
        .collect();
    ranked.sort_by_key(|file| {
        (
            std::cmp::Reverse(evidence_score(file)),
            std::cmp::Reverse(file.relevance_score),
            file.relative_path.clone(),
        )
    });
    ranked
        .into_iter()
        .take(6)
        .map(|file| AffectedArea {
            path: file.relative_path.clone(),
            reason: evidence(file),
        })
        .collect()
}

/// The folders the change is expected to stay inside — a scope, not a guess at
/// an exact file list.
fn scope_folders(areas: &[AffectedArea]) -> Vec<String> {
    let folders: BTreeSet<String> = areas
        .iter()
        .map(|area| {
            Path::new(&area.path)
                .parent()
                .map(|parent| parent.to_string_lossy().into_owned())
                .filter(|parent| !parent.is_empty())
                .unwrap_or_else(|| "the project root".to_string())
        })
        .collect();
    folders.into_iter().collect()
}

fn assumptions(request: &TaskRequest, context: &ProjectContext) -> Vec<String> {
    let mut assumptions = vec![format!(
        "The request applies to the project at {}.",
        context.project_path
    )];

    if context.frameworks.is_empty() {
        assumptions
            .push("No framework was detected, so the plan stays framework-neutral.".to_string());
    } else {
        assumptions.push(format!(
            "The project uses {}.",
            context.frameworks.join(", ")
        ));
    }

    if !context.languages.is_empty() {
        assumptions.push(format!(
            "The change is written in {}.",
            context.languages.join(" / ")
        ));
    }

    match (&context.git.current_branch, context.git.is_repository) {
        (Some(branch), _) => assumptions.push(format!(
            "Work starts from the `{branch}` branch and stays reviewable as a diff."
        )),
        (None, true) => assumptions
            .push("The project is a Git repository but the branch could not be read.".to_string()),
        (None, false) => assumptions.push(
            "The project is not a Git repository, so changes cannot be reviewed as a diff."
                .to_string(),
        ),
    }

    let excerpted = excerpted_count(context);
    assumptions.push(if excerpted > 0 {
        format!(
            "Relevance came from names, folders and bounded excerpts of {excerpted} file(s); the rest of each file was not read."
        )
    } else {
        "No file contents were read, so relevance came from names, folders and configuration references only."
            .to_string()
    });
    assumptions.push(format!(
        "The request means what it says literally: “{}”.",
        short(&request.prompt, 140)
    ));

    assumptions
}

fn implementation_steps(
    request: &TaskRequest,
    context: &ProjectContext,
    classification: &TaskClassification,
    targets: &[AffectedArea],
) -> Vec<ImplementationStep> {
    let mut steps: Vec<(String, String, String)> = Vec::new();
    steps.push((
        "Confirm the scope".to_string(),
        format!(
            "Re-read the request — “{}” — and write down what will be true when it is done. Anything not stated is out of scope.",
            short(&request.prompt, 120)
        ),
        "Planning".to_string(),
    ));

    steps.push((
        "Locate the code that owns this behaviour".to_string(),
        if targets.is_empty() {
            "No file met the affected-area evidence threshold. Inspect the broader Relevant Files list before choosing an edit target."
                .to_string()
        } else {
            format!(
                "Start with {}. Each met the affected-area evidence threshold; confirm the excerpt matches your intent before editing.",
                targets
                    .iter()
                    .take(3)
                    .map(|area| format!("`{}` — {}", area.path, area.reason))
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        },
        "Investigation".to_string(),
    ));

    if !context.frameworks.is_empty() {
        steps.push((
            format!("Follow the {} conventions", context.frameworks.join(" / ")),
            "Match the patterns already used in neighbouring files rather than introducing a new one.".to_string(),
            "Implementation".to_string(),
        ));
    }

    if classification.touches_sensitive_area {
        steps.push((
            format!(
                "Review the {} surface before writing code",
                classification.sensitive_areas.join(", ")
            ),
            "List every place the sensitive data enters, is stored and leaves. Decide the validation and error behaviour up front."
                .to_string(),
            "Security".to_string(),
        ));
    }

    steps.push((
        "Make the smallest change that satisfies the request".to_string(),
        match classification.complexity {
            TaskComplexity::Low => {
                "This looks like a single-file edit. Resist widening it.".to_string()
            }
            TaskComplexity::Medium => format!(
                "Expect roughly {} files. Keep each edit independently reviewable.",
                classification.estimated_affected_files
            ),
            TaskComplexity::High => format!(
                "Expect roughly {} files. Split the work into commits that each leave the project working.",
                classification.estimated_affected_files
            ),
        },
        "Implementation".to_string(),
    ));

    let checks: Vec<String> = context
        .likely_build_commands
        .iter()
        .chain(context.likely_test_commands.iter())
        .take(4)
        .cloned()
        .collect();
    steps.push((
        "Run the project's own checks".to_string(),
        if checks.is_empty() {
            "No build or test command was detected. Add one, or verify manually and record how."
                .to_string()
        } else {
            format!(
                "Run {} yourself. FlagForge AI detected these but never executes them.",
                checks
                    .iter()
                    .map(|command| format!("`{command}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
        "Verification".to_string(),
    ));

    steps.push((
        "Review the diff before keeping it".to_string(),
        "Confirm only the intended files changed and that nothing unrelated was reformatted."
            .to_string(),
        "Review".to_string(),
    ));

    steps
        .into_iter()
        .enumerate()
        .map(|(index, (title, detail, area))| ImplementationStep {
            order: index + 1,
            title,
            detail,
            area,
        })
        .collect()
}

fn clean_word(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_alphanumeric())
}

/// The noun immediately before a trigger word: "a settings page" → "settings".
fn subject_before(words: &[&str], trigger: &str) -> Option<String> {
    const FILLER: &[&str] = &[
        "the", "and", "for", "with", "that", "new", "add", "adds", "make", "into", "this",
    ];
    let index = words.iter().position(|word| clean_word(word) == trigger)?;
    words[..index]
        .iter()
        .rev()
        .map(|word| clean_word(word))
        .find(|word| {
            word.len() >= 3 && word.chars().all(|c| c.is_alphabetic()) && !FILLER.contains(word)
        })
        .map(|word| word.to_string())
}

/// Splits the request into separately checkable behaviours. Deterministic and
/// keyword-driven — no model involved.
fn feature_criteria(prompt: &str) -> Vec<(String, String)> {
    let lower = prompt.to_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let mut criteria = Vec::new();

    for surface in ["page", "screen", "view", "panel", "tab"] {
        if words.iter().any(|word| clean_word(word) == surface) {
            let subject = subject_before(&words, surface).unwrap_or_else(|| "the new".to_string());
            criteria.push((
                format!("The {subject} entry in the app's navigation opens a {surface}."),
                format!(
                    "Launch the app, click {subject} in the navigation, and confirm the {surface} renders."
                ),
            ));
            break;
        }
    }

    for control in ["toggle", "switch", "checkbox", "button", "dropdown"] {
        if words.iter().any(|word| clean_word(word) == control) {
            let subject = subject_before(&words, control).unwrap_or_else(|| "the new".to_string());
            criteria.push((
                format!("The {subject} {control} is visible on that screen and can be operated."),
                format!("Find the {subject} {control} on the screen and operate it once."),
            ));
            break;
        }
    }

    if [
        "theme",
        "dark mode",
        "light mode",
        "colour",
        "color",
        "appearance",
    ]
    .iter()
    .any(|term| lower.contains(term))
    {
        criteria.push((
            "The interface changes appearance immediately when the control is used, without a reload or restart."
                .to_string(),
            "Operate the control and watch the current screen repaint in the same session."
                .to_string(),
        ));
    }

    if [
        "restart", "persist", "saved", "save", "remember", "survive", "storage", "reopen",
    ]
    .iter()
    .any(|term| lower.contains(term))
    {
        criteria.push((
            "The chosen preference is still applied after the app is fully quit and reopened."
                .to_string(),
            "Quit the app completely, relaunch it, and confirm the preference is unchanged."
                .to_string(),
        ));
    }

    if !criteria.is_empty() {
        criteria.push((
            "Every screen that worked before the change still loads without errors.".to_string(),
            "Visit each existing screen once and confirm no runtime or console errors appear."
                .to_string(),
        ));
    }

    criteria
}

fn acceptance_criteria(
    request: &TaskRequest,
    context: &ProjectContext,
    classification: &TaskClassification,
    targets: &[AffectedArea],
) -> Vec<AcceptanceCriterion> {
    let mut criteria: Vec<(String, String)> = Vec::new();

    let feature = feature_criteria(&request.prompt);
    if feature.is_empty() {
        criteria.push((
            format!(
                "The behaviour described in the request — “{}” — is observable when the project is run.",
                short(&request.prompt, 110)
            ),
            "Run the project and perform the described action once; record the observed result."
                .to_string(),
        ));
    } else {
        criteria.extend(feature);
    }

    // Scope, not a guessed file list: the exact files are not known until the
    // change is written, and asserting them turns a plan into a straitjacket.
    let scope = scope_folders(targets);
    if !scope.is_empty() {
        criteria.push((
            format!(
                "The change stays inside {}; anything modified outside it is deliberate and called out in review.",
                scope
                    .iter()
                    .map(|folder| format!("`{folder}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            "Compare the changed-file list against these folders before committing.".to_string(),
        ));
    }

    if let Some(command) = context.likely_build_commands.first() {
        criteria.push((
            format!("`{command}` finishes with exit code 0."),
            format!("Run `{command}` from the project root and check the exit code."),
        ));
    }
    if let Some(command) = context.likely_test_commands.first() {
        criteria.push((
            format!("`{command}` reports no new failing tests compared with the current baseline."),
            format!("Record the current failure count, run `{command}`, and compare."),
        ));
    }
    if context.git.is_repository {
        criteria.push((
            "`git status` lists no unexpected modified or untracked files.".to_string(),
            "Run `git status` after the change and read the list.".to_string(),
        ));
    }
    if classification.touches_sensitive_area {
        criteria.push((
            format!(
                "No credentials, tokens or keys appear anywhere in the diff for the {} change.",
                classification.sensitive_areas.join(", ")
            ),
            "Search the diff for secret-looking strings before committing.".to_string(),
        ));
    }

    criteria.push((
        "This plan reports zero changed files.".to_string(),
        "Check the Changed files section of this plan — planning never edits the project."
            .to_string(),
    ));

    criteria
        .into_iter()
        .enumerate()
        .map(|(index, (statement, how_to_verify))| AcceptanceCriterion {
            id: format!("AC-{}", index + 1),
            statement,
            how_to_verify,
        })
        .collect()
}

fn risks(
    context: &ProjectContext,
    classification: &TaskClassification,
    decision: &ModelDecision,
) -> Vec<PlanRisk> {
    let mut risks: Vec<(String, &str, String)> = Vec::new();

    if classification.touches_sensitive_area {
        risks.push((
            format!(
                "The change touches {}, where a mistake has consequences beyond a broken build.",
                classification.sensitive_areas.join(", ")
            ),
            "high",
            "Routed to the Advanced tier and reviewed by a person before merging.".to_string(),
        ));
    }
    if context.relevance_confidence_low {
        risks.push((
            if excerpted_count(context) > 0 {
                "Relevance is deterministic and name-led, and only bounded excerpts were read, so the real entry point may still be missing."
                    .to_string()
            } else {
                "No file contents were read, so relevant files were matched by name alone and the real entry point may be missing."
                    .to_string()
            },
            "medium",
            "Confirm the file list by hand before implementing, or refine the request wording."
                .to_string(),
        ));
    }
    if context.context_limit_reached {
        risks.push((
            "Context limits were reached, so some candidate files were never opened.".to_string(),
            "medium",
            "Narrow the request so the excerpt budget covers the area you care about.".to_string(),
        ));
    }
    if context.tree_truncated {
        risks.push((
            "The file tree was truncated, so parts of the project were not inspected.".to_string(),
            "medium",
            "Narrow the request to a specific area of the project.".to_string(),
        ));
    }
    if context.git.has_uncommitted_changes {
        risks.push((
            "The project appears to have uncommitted changes.".to_string(),
            "medium",
            "Commit or stash existing work so the new change is reviewable on its own.".to_string(),
        ));
    }
    if !context.git.is_repository {
        risks.push((
            "The project is not a Git repository, so there is no way to undo the change."
                .to_string(),
            "high",
            "Initialise version control, or take a copy of the folder, before editing.".to_string(),
        ));
    }
    if classification.confidence < 0.55 {
        risks.push((
            format!(
                "Classification confidence is {:.0}%, so the complexity estimate may be wrong.",
                classification.confidence * 100.0
            ),
            "medium",
            format!(
                "Routing already escalated to {}. Add detail to the request to raise confidence.",
                decision.selected_tier.label()
            ),
        ));
    }
    if context.likely_build_commands.is_empty() && context.likely_test_commands.is_empty() {
        risks.push((
            "No build or test command was detected, so there is no automatic way to check the change."
                .to_string(),
            "medium",
            "Decide the manual verification steps before starting.".to_string(),
        ));
    }

    if risks.is_empty() {
        risks.push((
            "No specific risk was detected from the read-only context.".to_string(),
            "low",
            "Still review the diff before committing.".to_string(),
        ));
    }

    risks
        .into_iter()
        .enumerate()
        .map(|(index, (description, severity, mitigation))| PlanRisk {
            id: format!("R-{}", index + 1),
            description,
            severity: severity.to_string(),
            mitigation,
        })
        .collect()
}

fn verification_strategy(context: &ProjectContext) -> Vec<String> {
    let mut strategy = vec![
        "Work through the acceptance criteria in order; each one names how to check it."
            .to_string(),
    ];

    if context.likely_build_commands.is_empty() && context.likely_test_commands.is_empty() {
        strategy.push(
            "No build or test command was detected — verify manually and write down what you ran."
                .to_string(),
        );
    } else {
        for command in context
            .likely_build_commands
            .iter()
            .chain(context.likely_test_commands.iter())
            .take(4)
        {
            strategy.push(format!("Run `{command}` yourself and record the result."));
        }
    }

    if context.git.is_repository {
        strategy.push("Read the full diff with `git diff` before committing anything.".to_string());
    }
    strategy.push(
        "Re-run FlagForge AI planning after the change to confirm the context still matches."
            .to_string(),
    );

    strategy
}

/// Builds the mock plan. Deterministic apart from the generation timestamp.
pub fn generate(
    request: &TaskRequest,
    context: &ProjectContext,
    classification: &TaskClassification,
    decision: &ModelDecision,
) -> TaskPlan {
    let now = now_millis();
    let targets = affected_areas(context);
    let excerpted = excerpted_count(context);

    let summary = format!(
        "A {complexity} plan for {project}: {prompt} FlagForge AI scanned {entries} entries and considered {candidates} candidate file(s). Source excerpts used: {chars} characters from {excerpted} file(s){limit}. Estimated complete planning context: {estimated} characters; this estimate also includes the request, file tree and unread candidate sizes, so the values need not match. Nothing has been changed yet.",
        complexity = match classification.complexity {
            TaskComplexity::Low => "low-complexity",
            TaskComplexity::Medium => "medium-complexity",
            TaskComplexity::High => "high-complexity",
        },
        project = context.project_name,
        prompt = short(&request.prompt, 160),
        entries = context.total_entries_scanned,
        candidates = context.relevant_files.len(),
        chars = context.total_context_chars,
        estimated = decision.estimated_complete_context_characters,
        limit = if context.context_limit_reached {
            ", stopping at the configured context limit"
        } else {
            ", within the configured context limit"
        },
    );

    TaskPlan {
        id: format!("plan-{now}-{}", request.id),
        task_request_id: request.id.clone(),
        summary,
        assumptions: assumptions(request, context),
        implementation_steps: implementation_steps(request, context, classification, &targets),
        acceptance_criteria: acceptance_criteria(request, context, classification, &targets),
        likely_affected_areas: targets,
        risks: risks(context, classification, decision),
        verification_strategy: verification_strategy(context),
        selected_model_tier: decision.selected_tier,
        generated_at: now,
        changed_files: Vec::new(),
        notices: vec![
            if excerpted > 0 {
                format!(
                    "Bounded excerpts from {excerpted} source file(s) were read read-only; no whole source file was included."
                )
            } else {
                "Filename-only fallback: no source excerpts were read; relevance used file and folder names plus safe configuration references."
                    .to_string()
            },
            "No project files were modified.".to_string(),
            "No commands were executed.".to_string(),
            format!(
                "No external AI model was called. This plan is generated locally from deterministic rules; the {} tier is a routing recommendation for a later milestone.",
                decision.selected_tier.label()
            ),
        ],
        is_mock: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::ModelCatalog;
    use crate::classify::{classify, route};
    use crate::context::build;
    use crate::limits::ContextLimits;
    use crate::task::TaskStatus;
    use crate::testutil::task_request;
    use crate::testutil::TempDir;
    use std::fs;
    use std::path::Path;

    fn plan_for(prompt: &str, files: &[(&str, &str)]) -> (TaskPlan, ProjectContext) {
        let tmp = TempDir::new("plan");
        for (relative, contents) in files {
            let path = tmp.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }

        let context = build(tmp.path(), prompt, &ContextLimits::default());
        let classification = classify(prompt, &context);
        let decision = route(&classification, prompt, &context, &ModelCatalog::builtin());
        let request = task_request(&context.project_path, prompt, TaskStatus::Planned);

        (
            generate(&request, &context, &classification, &decision),
            context,
        )
    }

    fn sample_project() -> Vec<(&'static str, &'static str)> {
        vec![
            (
                "package.json",
                r#"{"dependencies":{"react":"19"},"scripts":{"build":"vite build","test":"vitest"}}"#,
            ),
            (
                "src/components/Settings.tsx",
                "export function SettingsToggle() { return null; }",
            ),
            ("src/main.tsx", "x"),
        ]
    }

    #[test]
    fn plan_has_every_required_section() {
        let (plan, _) = plan_for("add a dark mode toggle to settings", &sample_project());

        assert!(!plan.id.is_empty());
        assert!(!plan.task_request_id.is_empty());
        assert!(!plan.summary.is_empty());
        assert!(!plan.assumptions.is_empty());
        assert!(!plan.likely_affected_areas.is_empty());
        assert!(!plan.implementation_steps.is_empty());
        assert!(!plan.acceptance_criteria.is_empty());
        assert!(!plan.risks.is_empty());
        assert!(!plan.verification_strategy.is_empty());
        assert!(plan.generated_at > 0);
        assert!(plan.is_mock);
    }

    #[test]
    fn changed_files_is_always_empty() {
        for prompt in [
            "rename a label",
            "add oauth login with stripe billing",
            "refactor the entire architecture",
        ] {
            let (plan, _) = plan_for(prompt, &sample_project());
            assert!(
                plan.changed_files.is_empty(),
                "changedFiles was populated for: {prompt}"
            );
        }
    }

    #[test]
    fn implementation_steps_are_ordered_from_one() {
        let (plan, _) = plan_for("add a settings toggle", &sample_project());

        let orders: Vec<usize> = plan
            .implementation_steps
            .iter()
            .map(|step| step.order)
            .collect();
        assert_eq!(orders, (1..=orders.len()).collect::<Vec<_>>());
        assert!(plan
            .implementation_steps
            .iter()
            .all(|step| !step.title.is_empty() && !step.detail.is_empty()));
    }

    #[test]
    fn acceptance_criteria_are_measurable() {
        const VAGUE: &[&str] = &[
            "works well",
            "works correctly",
            "looks good",
            "is correct",
            "is better",
            "as expected",
            "properly",
            "nicely",
            "high quality",
        ];

        let (plan, _) = plan_for("add a dark mode toggle to settings", &sample_project());

        assert!(plan.acceptance_criteria.len() >= 3);
        for criterion in &plan.acceptance_criteria {
            let lower = criterion.statement.to_lowercase();
            for vague in VAGUE {
                assert!(
                    !lower.contains(vague),
                    "vague acceptance criterion: {}",
                    criterion.statement
                );
            }
            assert!(
                !criterion.how_to_verify.trim().is_empty(),
                "criterion {} has no verification step",
                criterion.id
            );
            assert!(criterion.id.starts_with("AC-"));
        }
    }

    #[test]
    fn acceptance_criteria_reference_the_projects_own_commands() {
        let (plan, _) = plan_for("add a settings toggle", &sample_project());
        let statements = plan
            .acceptance_criteria
            .iter()
            .map(|criterion| criterion.statement.clone())
            .collect::<Vec<_>>()
            .join(" ");

        assert!(statements.contains("npm run build"));
        assert!(statements.contains("npm test"));
    }

    #[test]
    fn sensitive_requests_add_a_high_severity_risk() {
        let (plan, _) = plan_for("add oauth login and store the session", &sample_project());

        assert!(plan
            .risks
            .iter()
            .any(|risk| risk.severity == "high" && risk.description.contains("authentication")));
        assert_eq!(plan.selected_model_tier, ModelTier::Advanced);
    }

    #[test]
    fn affected_areas_stay_inside_the_project() {
        let (plan, _) = plan_for("update the settings component", &sample_project());

        assert!(plan
            .likely_affected_areas
            .iter()
            .all(|area| !area.path.starts_with('/') && !area.path.contains("..")));
        assert!(plan
            .likely_affected_areas
            .iter()
            .all(|area| !area.reason.trim().is_empty()));
    }

    /// A project where one source file genuinely matches and the manifests do not.
    fn theme_project() -> Vec<(&'static str, &'static str)> {
        vec![
            (
                "package.json",
                r#"{"dependencies":{"react":"19"},"scripts":{"build":"vite build","test":"vitest"}}"#,
            ),
            ("README.md", "# The project\n\nSettings and themes live here.\n"),
            ("Cargo.toml", "[package]\nname = \"demo\"\n"),
            ("src-tauri/src/main.rs", "fn main() {}\n"),
            (
                "src/components/SettingsPanel.tsx",
                "export function SettingsPanel() {\n  const [view, setView] = useState<View>(\"home\");\n  return null;\n}\n",
            ),
            (
                "src/styles.css",
                ":root {\n  --theme-background: #08090c;\n  --theme-text: #f1f3f8;\n}\n",
            ),
            (
                "src/components/SettingsPanel.test.tsx",
                "test(\"settings panel renders\", () => {});\n",
            ),
        ]
    }

    fn noisy_theme_project() -> Vec<(&'static str, &'static str)> {
        vec![
            (
                "src/App.tsx",
                "export function App() {\n  const [view] = useState<View>(\"home\");\n  return view === \"home\" ? <Home /> : <Settings />;\n}\n",
            ),
            (
                "src/components/Sidebar.tsx",
                "export const NAV_ITEMS = [{ id: \"settings\" }];\nexport function Sidebar({ onNavigate }) { return <button onClick={() => onNavigate(\"settings\")} />; }\n",
            ),
            (
                "src/components/SettingsView.tsx",
                "export function SettingsView() { return <ThemeToggle />; }\n",
            ),
            (
                "src/styles.css",
                ":root { color-scheme: dark; --theme-background: #000; }\n",
            ),
            (
                "src-tauri/src/classify.rs",
                "pub fn classify() {}\n#[cfg(test)]\nmod tests { #[test] fn sample() { let prompt = \"Add a page\"; } }\n",
            ),
            (
                "src-tauri/src/context.rs",
                "pub fn build_context() {}\n// page appears once in planner documentation\n",
            ),
            (
                "src/types.ts",
                "export interface Result { value: string }\n// saved appears once in a comment\n",
            ),
            (
                "fixtures/theme.ts",
                "export const prompt = \"theme settings saved page\";\n",
            ),
        ]
    }

    const STALE_WORDING: &[&str] = &[
        concat!("file names and folders, not ", "file contents"),
        concat!("matched from names and folders ", "only"),
        "no file contents were read",
        concat!("matched these by ", "filename"),
        concat!("matched by filename ", "only"),
    ];

    #[test]
    fn no_stale_filename_only_wording_when_excerpts_were_used() {
        let (plan, context) =
            plan_for("add a settings panel with a theme toggle", &theme_project());
        assert!(
            excerpted_count(&context) > 0,
            "this fixture must produce excerpts"
        );

        let prose = [
            plan.summary.clone(),
            plan.assumptions.join(" "),
            plan.notices.join(" "),
            plan.risks
                .iter()
                .map(|risk| risk.description.clone())
                .collect::<Vec<_>>()
                .join(" "),
            plan.implementation_steps
                .iter()
                .map(|step| format!("{} {}", step.title, step.detail))
                .collect::<Vec<_>>()
                .join(" "),
        ]
        .join(" ")
        .to_lowercase();

        for stale in STALE_WORDING {
            assert!(
                !prose.contains(stale),
                "plan still claims “{stale}” after reading excerpts"
            );
        }
    }

    #[test]
    fn changed_files_ui_uses_dynamic_notices_without_stale_claims() {
        let source = include_str!("../../src/pages/PlanReview.tsx");

        assert!(source.contains("plan.notices.join"));
        assert!(!source.contains(concat!("FlagForge AI only read ", "file and folder names")));
        assert!(!source.contains(concat!("did not open your ", "source files")));
    }

    #[test]
    fn a_project_with_no_readable_content_still_says_so_honestly() {
        let (plan, context) = plan_for("update the thing", &[("logo.png", "binary-ish")]);

        assert_eq!(excerpted_count(&context), 0);
        assert!(plan
            .notices
            .iter()
            .any(|notice| notice.contains("Filename-only fallback")));
    }

    #[test]
    fn the_summary_reports_the_real_context_numbers() {
        let (plan, context) =
            plan_for("add a settings panel with a theme toggle", &theme_project());

        assert!(plan.summary.contains(&format!(
            "{} candidate file(s)",
            context.relevant_files.len()
        )));
        assert!(plan
            .summary
            .contains(&format!("from {} file(s)", excerpted_count(&context))));
        assert!(plan.summary.contains(&format!(
            "Source excerpts used: {} characters",
            context.total_context_chars
        )));
        assert!(plan
            .summary
            .contains("Estimated complete planning context:"));
        assert!(plan.summary.contains("within the configured context limit"));
    }

    #[test]
    fn the_summary_says_when_a_context_limit_was_reached() {
        let files: Vec<(String, String)> = (0..12)
            .map(|i| {
                (
                    format!("src/settings{i}.ts"),
                    "export const settings = 1;\n".repeat(200),
                )
            })
            .collect();
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();

        let (plan, context) = plan_for("change the settings value", &borrowed);

        assert!(context.context_limit_reached);
        assert!(plan
            .summary
            .contains("stopping at the configured context limit"));
        assert!(plan
            .risks
            .iter()
            .any(|risk| risk.description.contains("Context limits were reached")));
    }

    #[test]
    fn notices_separate_reading_from_modifying_running_and_calling_a_model() {
        let (plan, _) = plan_for("add a settings panel with a theme toggle", &theme_project());
        let notices = plan.notices.join(" | ");

        assert!(notices.contains("read read-only"));
        assert!(notices.contains("No project files were modified."));
        assert!(notices.contains("No commands were executed."));
        assert!(notices.contains("No external AI model was called."));
        assert!(notices.contains("routing recommendation for a later milestone"));
    }

    #[test]
    fn content_evidence_reaches_the_affected_areas() {
        let (plan, _) = plan_for("add a settings panel with a theme toggle", &theme_project());

        let panel = plan
            .likely_affected_areas
            .iter()
            .find(|area| area.path == "src/components/SettingsPanel.tsx")
            .expect("the matching source file");

        assert!(
            panel.reason.contains("Declaration")
                || panel.reason.contains("view routing")
                || panel.reason.contains("Executable source"),
            "reason was not evidence-derived: {}",
            panel.reason
        );
    }

    #[test]
    fn generic_page_and_saved_matches_do_not_promote_planner_files() {
        let prompt =
            "Add a settings page with a theme toggle that stays saved after the app restarts.";
        let (plan, _) = plan_for(prompt, &noisy_theme_project());
        let paths: Vec<&str> = plan
            .likely_affected_areas
            .iter()
            .map(|area| area.path.as_str())
            .collect();

        assert!(!paths.contains(&"src-tauri/src/classify.rs"), "{paths:?}");
        assert!(!paths.contains(&"src-tauri/src/context.rs"), "{paths:?}");
        assert!(!paths.contains(&"src/types.ts"), "{paths:?}");
        assert!(!paths.contains(&"fixtures/theme.ts"), "{paths:?}");
        assert!(paths.contains(&"src/App.tsx"), "{paths:?}");
        assert!(paths.contains(&"src/components/Sidebar.tsx"), "{paths:?}");
        assert!(
            paths.contains(&"src/components/SettingsView.tsx"),
            "{paths:?}"
        );
        assert!(paths.contains(&"src/styles.css"), "{paths:?}");
        assert_eq!(paths.len(), 4, "affected areas were padded: {paths:?}");
    }

    #[test]
    fn comments_tests_and_fixtures_weigh_less_than_code_structure() {
        let prompt =
            "Add a settings page with a theme toggle that stays saved after the app restarts.";
        let (plan, context) = plan_for(prompt, &noisy_theme_project());
        let file = |path: &str| {
            context
                .relevant_files
                .iter()
                .find(|file| file.relative_path == path)
                .unwrap_or_else(|| panic!("missing {path}"))
        };

        assert!(file("src-tauri/src/classify.rs")
            .reasons
            .iter()
            .any(|reason| reason.starts_with("Test or fixture matches")));
        assert!(file("src-tauri/src/context.rs")
            .reasons
            .iter()
            .any(|reason| reason.starts_with("Comment matches")));
        assert!(file("fixtures/theme.ts")
            .reasons
            .iter()
            .any(|reason| reason.starts_with("Test or fixture matches")));
        assert!(file("src/components/SettingsView.tsx")
            .reasons
            .iter()
            .any(|reason| reason.starts_with("Declaration matches")));
        assert!(file("src/styles.css")
            .reasons
            .iter()
            .any(|reason| reason.starts_with("Structural match")));
        assert!(
            evidence_score(file("src/components/SettingsView.tsx"))
                > evidence_score(file("src-tauri/src/classify.rs"))
        );
        assert!(evidence_score(file("src/styles.css")) > evidence_score(file("fixtures/theme.ts")));
        assert!(plan.likely_affected_areas.len() < 6);
    }

    #[test]
    fn source_and_complete_context_labels_are_distinct_everywhere() {
        let (plan, _) = plan_for("add a settings panel with a theme toggle", &theme_project());
        let drawer = include_str!("../../src/components/workspace/IntelligenceDrawer.tsx");
        let decision_cards = include_str!("../../src/components/DecisionCards.tsx");

        assert!(plan.summary.contains("Source excerpts used:"));
        assert!(plan
            .summary
            .contains("Estimated complete planning context:"));
        assert!(drawer.contains("Source excerpts used"));
        assert!(decision_cards.contains("Estimated complete planning context"));
    }

    #[test]
    fn generic_manifests_rank_below_real_source_matches() {
        let (plan, _) = plan_for("add a settings panel with a theme toggle", &theme_project());
        let order: Vec<&str> = plan
            .likely_affected_areas
            .iter()
            .map(|area| area.path.as_str())
            .collect();

        let source = order
            .iter()
            .position(|path| *path == "src/components/SettingsPanel.tsx")
            .expect("source file present");

        for generic in [
            "package.json",
            "README.md",
            "Cargo.toml",
            "src-tauri/src/main.rs",
        ] {
            if let Some(position) = order.iter().position(|path| *path == generic) {
                assert!(
                    source < position,
                    "{generic} outranked the real source match"
                );
            }
        }
    }

    #[test]
    fn a_file_is_never_listed_only_for_being_an_important_project_file() {
        let (plan, context) =
            plan_for("add a settings panel with a theme toggle", &theme_project());

        for area in &plan.likely_affected_areas {
            let file = context
                .relevant_files
                .iter()
                .find(|file| file.relative_path == area.path)
                .expect("affected file remains relevant");
            assert!(
                evidence_score(file) >= AFFECTED_AREA_MIN_EVIDENCE,
                "{} was listed on weak evidence ({}) while real matches exist",
                area.path,
                area.reason
            );
        }
        assert!(!plan
            .likely_affected_areas
            .iter()
            .any(|area| area.path == "Cargo.toml" || area.path == "src-tauri/src/main.rs"));
    }

    #[test]
    fn weak_matches_stay_relevant_without_padding_affected_areas() {
        let (plan, context) = plan_for("update the manifest", &[("package.json", "{}")]);

        assert!(plan.likely_affected_areas.is_empty());
        assert!(!context.relevant_files.is_empty());
    }

    #[test]
    fn acceptance_criteria_describe_scope_not_an_exact_file_list() {
        let (plan, _) = plan_for("add a settings panel with a theme toggle", &theme_project());

        assert!(!plan.acceptance_criteria.iter().any(|criterion| criterion
            .statement
            .starts_with("Only these files are modified")));
        assert!(plan
            .acceptance_criteria
            .iter()
            .any(|criterion| criterion.statement.contains("stays inside")));
    }

    #[test]
    fn a_feature_request_produces_separately_checkable_criteria() {
        let (plan, _) = plan_for(
            "Add a settings page with a theme toggle that stays saved after the app restarts.",
            &theme_project(),
        );
        let statements: Vec<String> = plan
            .acceptance_criteria
            .iter()
            .map(|criterion| criterion.statement.to_lowercase())
            .collect();

        let covers = |needles: &[&str]| {
            statements
                .iter()
                .any(|statement| needles.iter().all(|needle| statement.contains(needle)))
        };

        assert!(
            covers(&["settings", "navigation", "page"]),
            "{statements:?}"
        );
        assert!(covers(&["theme", "toggle", "visible"]), "{statements:?}");
        assert!(
            covers(&["changes appearance immediately"]),
            "{statements:?}"
        );
        assert!(covers(&["quit and reopened"]), "{statements:?}");
        assert!(covers(&["still loads without errors"]), "{statements:?}");
    }

    #[test]
    fn the_plan_never_embeds_source_contents() {
        let secret_line = "const VERY_DISTINCT_MARKER = 42;";
        let (plan, context) = plan_for(
            "update the settings marker",
            &[(
                "src/settings.ts",
                "export const settings = {};\nconst VERY_DISTINCT_MARKER = 42;\n",
            )],
        );

        assert!(context
            .relevant_files
            .iter()
            .any(|file| file.content_preview.is_some()));

        let serialized = serde_json::to_string(&plan).unwrap();
        assert!(
            !serialized.contains(secret_line),
            "the plan embedded raw source instead of citing it"
        );
    }

    #[test]
    fn planning_does_not_modify_the_project() {
        let tmp = TempDir::new("plan-readonly");
        for (relative, contents) in sample_project() {
            let path = tmp.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }

        let before = snapshot(tmp.path());

        let prompt = "add a dark mode toggle to settings";
        let context = build(tmp.path(), prompt, &ContextLimits::default());
        let classification = classify(prompt, &context);
        let decision = route(&classification, prompt, &context, &ModelCatalog::builtin());
        let request = task_request(&context.project_path, prompt, TaskStatus::Planned);
        let plan = generate(&request, &context, &classification, &decision);

        assert!(plan.changed_files.is_empty());
        assert_eq!(
            before,
            snapshot(tmp.path()),
            "planning wrote to the project"
        );
    }

    /// Everything before a module's own `mod tests` block — the shipped code.
    fn shipped(source: &str) -> &str {
        source
            .split("#[cfg(test)]\nmod tests {")
            .next()
            .expect("module body before its tests")
    }

    /// Guards the "no shell execution" rule at the source level: if anyone ever
    /// reaches for `std::process::Command`, this fails.
    #[test]
    fn no_module_spawns_a_shell_command() {
        for (name, source) in [
            ("context.rs", include_str!("context.rs")),
            ("classify.rs", include_str!("classify.rs")),
            ("plan.rs", include_str!("plan.rs")),
            ("task.rs", include_str!("task.rs")),
            ("detect.rs", include_str!("detect.rs")),
            ("store.rs", include_str!("store.rs")),
            ("git.rs", include_str!("git.rs")),
            ("excerpt.rs", include_str!("excerpt.rs")),
            ("records.rs", include_str!("records.rs")),
            ("limits.rs", include_str!("limits.rs")),
            ("catalog.rs", include_str!("catalog.rs")),
            ("credentials.rs", include_str!("credentials.rs")),
            ("providers.rs", include_str!("providers.rs")),
            ("planner.rs", include_str!("planner.rs")),
            // Holds every agent manifest and resolves executables on disk, and
            // still starts nothing: detection and sessions remain the only two
            // modules that run anything. The application command surface is
            // intentionally outside this planning-only check.
            ("agents.rs", include_str!("agents.rs")),
        ] {
            for forbidden in ["process::Command", "Command::new", "std::process::exit"] {
                assert!(
                    !shipped(source).contains(forbidden),
                    "{name} references {forbidden}: FlagForge AI must not execute commands"
                );
            }
        }
    }

    /// The two modules that may start a process must never start a *shell*.
    /// `runtime.rs` runs each CLI's own version and status commands; `session.rs`
    /// spawns the CLI itself on a PTY. Both take a path and an argument list —
    /// no command string is ever assembled, and no interpreter is invoked.
    #[test]
    fn the_process_modules_never_invoke_a_shell() {
        for (name, source) in [
            ("runtime.rs", include_str!("runtime.rs")),
            ("session.rs", include_str!("session.rs")),
        ] {
            for shell in [
                "/bin/sh",
                "/bin/bash",
                "/bin/zsh",
                "\"sh\"",
                "\"bash\"",
                "\"zsh\"",
                "\"cmd\"",
                "cmd.exe",
                "powershell",
                "\"env\"",
                "/usr/bin/env",
                "sh -c",
                "-c\"",
            ] {
                assert!(
                    !shipped(source).contains(shell),
                    "{name} references {shell}: a runtime must be spawned directly"
                );
            }
        }
    }

    /// `agents.rs` is the one module that may *name* a shell, because Standard
    /// Terminal is a shell — the user's own, opened in the project folder.
    /// What it may never do is use one as an interpreter: no `-c`, no command
    /// string, no `env`. The shell is spawned as an interactive program exactly
    /// as a terminal application spawns it, with an argument list and nothing
    /// assembled.
    #[test]
    fn the_standard_terminal_is_a_shell_and_never_an_interpreter() {
        let body = shipped(include_str!("agents.rs"));

        for interpreter in [
            "sh -c",
            "-c\"",
            "\"-c\"",
            "/usr/bin/env",
            "\"env\"",
            "cmd.exe",
            "powershell",
        ] {
            assert!(
                !body.contains(interpreter),
                "agents.rs builds a command string with {interpreter}"
            );
        }
        // The shells it does name are named as whole paths to real programs.
        for shell in ["/bin/zsh", "/bin/bash", "/bin/sh"] {
            assert!(body.contains(shell), "the shell fallback lost {shell}");
        }
    }

    /// Base launches and user-configured arguments cannot silently enable full
    /// autonomy. Only the separate, explicit Auto preference may do that.
    #[test]
    fn manual_launch_arguments_cannot_bypass_permissions() {
        for (name, source) in [
            ("runtime.rs", include_str!("runtime.rs")),
            ("session.rs", include_str!("session.rs")),
            ("lib.rs", include_str!("lib.rs")),
        ] {
            let body = shipped(source);
            for flag in crate::runtime::DENIED_LAUNCH_FLAGS {
                // `runtime.rs` names them once, in the deny list itself.
                let allowed = name == "runtime.rs";
                assert!(
                    allowed || !body.contains(flag),
                    "{name} passes {flag}: FlagForge AI must not bypass CLI permissions"
                );
            }
        }
        // No manifest ships a base launch argument at all, except the login
        // flag the Standard Terminal needs to be the user's own shell. Auto
        // arguments are stored separately and require the saved preference.
        for manifest in crate::agents::manifests() {
            let expected: &[&str] = if manifest.id == crate::agents::AGENT_TERMINAL {
                &["-l"]
            } else {
                &[]
            };
            assert_eq!(
                manifest.launch_args, expected,
                "{} does not launch as its own bare interface",
                manifest.id
            );
        }
        // And a user's own arguments are refused if they would remove an
        // agent's approvals, so the rule holds for a configured agent too.
        for flag in crate::runtime::DENIED_LAUNCH_FLAGS {
            assert!(
                crate::agents::validate_override(&crate::agents::AgentOverride {
                    agent_id: crate::agents::AGENT_CUSTOM.to_string(),
                    args: vec![(*flag).to_string()],
                    ..Default::default()
                })
                .is_err(),
                "a user could configure {flag}"
            );
        }
    }

    /// **No launch command lets the renderer name what runs.** A session is
    /// started from ids and a terminal size; the executable, the arguments and
    /// the working directory are resolved in Rust from the manifest table and
    /// the stored workspace.
    ///
    /// Three commands sit outside that rule, and none of them is a launch:
    /// `configure_agent` is the screen where a user tells FlagForge AI what their
    /// own agent is called. It carries an executable and an argument list
    /// because that is the feature. What makes it safe is not secrecy but
    /// validation — see the assertions at the end of this test, and
    /// `agents::validate_override`, which refuses anything that is not a real
    /// runnable file, refuses any flag that removes an agent's own approvals,
    /// refuses a variable *value*, and refuses a path outside the project. What
    /// it stores goes to the workspace; a launch still sends only an id.
    /// `connect_custom_plugin` stores a validated MCP definition, and
    /// `execute_agent_tool` sends a tool name and its JSON input to an
    /// already-connected provider — neither lets the renderer pick a process.
    #[test]
    fn no_launch_command_lets_the_renderer_choose_what_runs() {
        let body = shipped(include_str!("lib.rs"));
        // Every `#[tauri::command]` signature in the crate, minus the three
        // non-launch commands audited separately below.
        // `connect_custom_plugin` stores a user-defined MCP *definition* —
        // Rust validates every part; `execute_agent_tool` invokes one tool on
        // an already-connected provider, and its `arguments` is the tool's
        // JSON input, never a process to run — the server a stdio call spawns
        // comes from the validated definition, not from the renderer.
        let signatures: String = body
            .split("#[tauri::command]")
            .skip(1)
            .map(|block| block.split('{').next().unwrap_or_default().to_string())
            .filter(|signature| {
                !signature.contains("fn configure_agent")
                    && !signature.contains("fn connect_custom_plugin")
                    && !signature.contains("fn execute_agent_tool")
            })
            .collect::<Vec<_>>()
            .join("\n");

        for forbidden in [
            "executable",
            "executable_path",
            "args",
            "argv",
            "arguments",
            "command:",
            "program",
            "shell",
            "working_directory",
            "cwd",
            "env",
        ] {
            assert!(
                !signatures.contains(forbidden),
                "a Tauri command accepts `{forbidden}`: the renderer must only send ids"
            );
        }
        // The one path a launch command still takes is a project folder, which
        // `validate_project_path` canonicalizes before anything else sees it.
        assert!(signatures.contains("path: String"));
        assert!(body.contains("fn validate_project_path"));

        // The configuration command exists, takes one validated value, and is
        // the only door: nothing else may write an override.
        assert!(body.contains("fn configure_agent"));
        assert!(body.contains("agents::validate_override(&configuration)?"));
        assert_eq!(
            body.matches("validate_override(").count(),
            1,
            "an override reaches the workspace without being validated"
        );

        // The custom-plugin door is audited the same way: the definition is
        // validated in one place before anything is stored, and a stdio
        // command with no parts or oversized parts is refused there.
        assert!(body.contains("fn connect_custom_plugin"));
        assert!(body.contains("plugins::connect_custom(crate::plugins::CustomPluginInput"));

        // The tool-execution door is just as narrow: the renderer names a
        // runtime, a provider, a tool, and the tool's JSON input — nothing
        // else. The executor re-checks authorization at call time, so a
        // provider disconnected between listing and calling is refused, and
        // the input is only ever handed to the provider's MCP server.
        assert!(body.contains("fn execute_agent_tool"));
        assert!(body.contains(
            "tools::execute_agent_tool(&runtime_id, &provider_id, &tool_name, arguments)"
        ));

        // And what it validates, it really refuses.
        let refused = |candidate: crate::agents::AgentOverride| {
            assert!(
                crate::agents::validate_override(&candidate).is_err(),
                "a configuration FlagForge AI must refuse was accepted"
            );
        };
        let custom = |mutate: fn(&mut crate::agents::AgentOverride)| {
            let mut candidate = crate::agents::AgentOverride {
                agent_id: crate::agents::AGENT_CUSTOM.to_string(),
                ..Default::default()
            };
            mutate(&mut candidate);
            candidate
        };
        // Not a real file.
        refused(custom(|entry| {
            entry.executable_path = Some("/nowhere/at/all".to_string());
        }));
        // Not an absolute path, so not resolvable to one known file.
        refused(custom(|entry| {
            entry.executable_path = Some("claude".to_string());
        }));
        // A value rather than a name.
        refused(custom(|entry| {
            entry.environment_names = vec!["TOKEN=secret".to_string()];
        }));
        // Outside the project.
        refused(custom(|entry| {
            entry.working_directory =
                crate::agents::WorkingDirectoryMode::Subdirectory("../..".to_string());
        }));
        // A built-in CLI's sign-in is never rewired through an environment.
        refused(crate::agents::AgentOverride {
            agent_id: crate::agents::AGENT_CLAUDE_CODE.to_string(),
            environment_names: vec!["ANTHROPIC_API_KEY".to_string()],
            ..Default::default()
        });
    }

    /// Terminal bytes are streamed and dropped. Nothing writes them into the
    /// workspace, and no agent event carries them.
    #[test]
    fn no_terminal_output_or_input_is_ever_persisted() {
        let session = shipped(include_str!("session.rs"));
        let lib = shipped(include_str!("lib.rs"));

        // The session module never touches the workspace file at all.
        for writer in ["records::save", "records::append_event", "workspace_file"] {
            assert!(
                !session.contains(writer),
                "session.rs writes to the workspace: terminal data must stay in memory"
            );
        }
        // The events lib.rs records are operational only.
        for event_type in [
            "session_requested",
            "session_confirmed",
            "process_starting",
            "process_started",
            "process_stopping",
            "process_exited",
            "process_failed",
        ] {
            assert!(lib.contains(event_type), "missing the {event_type} event");
        }
        for leak in [
            "output_event",
            "event.data",
            "terminal_output",
            "transcript",
        ] {
            assert!(
                !lib.contains(&format!("append_event(workspace, &run, \"{leak}\"")),
                "an agent event carries terminal output"
            );
        }
    }

    /// Guards the "never edit project files" rule for project inspection.
    /// Credential persistence is separate and writes to the app-data vault.
    #[test]
    fn read_only_modules_never_write_to_disk() {
        for (name, source) in [
            ("context.rs", include_str!("context.rs")),
            ("classify.rs", include_str!("classify.rs")),
            ("plan.rs", include_str!("plan.rs")),
            ("detect.rs", include_str!("detect.rs")),
            ("git.rs", include_str!("git.rs")),
            ("excerpt.rs", include_str!("excerpt.rs")),
            ("limits.rs", include_str!("limits.rs")),
            ("catalog.rs", include_str!("catalog.rs")),
            ("providers.rs", include_str!("providers.rs")),
        ] {
            let body = shipped(source);
            for forbidden in [
                "fs::write",
                "fs::remove",
                "fs::create_dir",
                "fs::rename",
                "fs::copy",
                "OpenOptions",
            ] {
                assert!(
                    !body.contains(forbidden),
                    "{name} calls {forbidden}: project inspection must stay read-only"
                );
            }
        }
    }

    fn snapshot(root: &Path) -> Vec<(String, u64)> {
        fn collect(dir: &Path, root: &Path, out: &mut Vec<(String, u64)>) {
            let Ok(read) = fs::read_dir(dir) else { return };
            for entry in read.flatten() {
                let path = entry.path();
                let meta = entry.metadata().unwrap();
                out.push((
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    if meta.is_file() { meta.len() } else { 0 },
                ));
                if meta.is_dir() {
                    collect(&path, root, out);
                }
            }
        }
        let mut out = Vec::new();
        collect(root, root, &mut out);
        out.sort();
        out
    }
}
