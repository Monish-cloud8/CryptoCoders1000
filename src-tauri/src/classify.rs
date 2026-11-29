//! Deterministic task classification and model routing. Pure functions over the
//! request text and the read-only project context — no model is called.

use crate::catalog::{mock_model_id, ModelCatalog, PROVIDER_MOCK};
use crate::context::ProjectContext;
use serde::{Deserialize, Serialize};

/// Below this, routing takes the safer higher tier.
const CONFIDENCE_THRESHOLD: f32 = 0.55;

const ECONOMY_CONTEXT_LIMIT: usize = 60_000;
const BALANCED_CONTEXT_LIMIT: usize = 200_000;
const ADVANCED_CONTEXT_LIMIT: usize = 600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskComplexity {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelTier {
    Economy,
    Balanced,
    Advanced,
}

impl ModelTier {
    pub fn upgraded(self) -> Self {
        match self {
            ModelTier::Economy => ModelTier::Balanced,
            ModelTier::Balanced | ModelTier::Advanced => ModelTier::Advanced,
        }
    }

    fn context_limit(self) -> usize {
        match self {
            ModelTier::Economy => ECONOMY_CONTEXT_LIMIT,
            ModelTier::Balanced => BALANCED_CONTEXT_LIMIT,
            ModelTier::Advanced => ADVANCED_CONTEXT_LIMIT,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ModelTier::Economy => "Economy",
            ModelTier::Balanced => "Balanced",
            ModelTier::Advanced => "Advanced",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskClassification {
    pub complexity: TaskComplexity,
    pub confidence: f32,
    pub reasons: Vec<String>,
    pub estimated_affected_files: usize,
    pub sensitive_areas: Vec<String>,
    pub touches_sensitive_area: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", from = "StoredModelDecision")]
pub struct ModelDecision {
    pub selected_tier: ModelTier,
    pub selected_provider_id: String,
    pub selected_model_id: String,
    pub complexity: TaskComplexity,
    pub reasons: Vec<String>,
    pub confidence: f32,
    /// Characters of file excerpt actually included in the context.
    pub source_excerpt_characters: usize,
    /// Everything a provider would receive: prompt, tree and excerpts.
    pub estimated_complete_context_characters: usize,
    pub fallback_tier: ModelTier,
    pub fallback_provider_id: Option<String>,
    pub fallback_model_id: Option<String>,
    pub upgrade_conditions: Vec<String>,
}

/// A model decision as found on disk, including workspaces written before
/// routing recorded a provider and a model. Every field added since is
/// optional here and derived in [`From`] rather than defaulted to an empty id.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredModelDecision {
    selected_tier: ModelTier,
    #[serde(default)]
    selected_provider_id: Option<String>,
    #[serde(default)]
    selected_model_id: Option<String>,
    complexity: TaskComplexity,
    #[serde(default)]
    reasons: Vec<String>,
    confidence: f32,
    #[serde(default)]
    source_excerpt_characters: Option<usize>,
    /// `estimatedContextSize` was the pre-provider name for the same number.
    #[serde(default, alias = "estimatedContextSize")]
    estimated_complete_context_characters: Option<usize>,
    fallback_tier: ModelTier,
    #[serde(default)]
    fallback_provider_id: Option<String>,
    #[serde(default)]
    fallback_model_id: Option<String>,
    #[serde(default)]
    upgrade_conditions: Vec<String>,
}

fn or_derived(stored: Option<String>, derive: impl FnOnce() -> String) -> String {
    stored
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(derive)
}

impl From<StoredModelDecision> for ModelDecision {
    fn from(stored: StoredModelDecision) -> Self {
        let selected_tier = stored.selected_tier;
        let fallback_tier = stored.fallback_tier;

        ModelDecision {
            selected_tier,
            selected_provider_id: or_derived(stored.selected_provider_id, || {
                PROVIDER_MOCK.to_string()
            }),
            selected_model_id: or_derived(stored.selected_model_id, || {
                mock_model_id(selected_tier).to_string()
            }),
            complexity: stored.complexity,
            reasons: stored.reasons,
            confidence: stored.confidence,
            // Older decisions never recorded how much excerpt they used.
            source_excerpt_characters: stored.source_excerpt_characters.unwrap_or(0),
            estimated_complete_context_characters: stored
                .estimated_complete_context_characters
                .unwrap_or(0),
            fallback_tier,
            fallback_provider_id: Some(or_derived(stored.fallback_provider_id, || {
                PROVIDER_MOCK.to_string()
            })),
            fallback_model_id: Some(or_derived(stored.fallback_model_id, || {
                mock_model_id(fallback_tier).to_string()
            })),
            upgrade_conditions: stored.upgrade_conditions,
        }
    }
}

/// Keywords that force high complexity, with the area they belong to.
const SENSITIVE_SIGNALS: &[(&str, &str)] = &[
    ("auth", "authentication"),
    ("login", "authentication"),
    ("signup", "authentication"),
    ("sign in", "authentication"),
    ("oauth", "authentication"),
    ("jwt", "authentication"),
    ("session", "authentication"),
    ("password", "authentication"),
    ("credential", "authentication"),
    ("permission", "security"),
    ("rbac", "security"),
    ("encrypt", "security"),
    ("decrypt", "security"),
    ("security", "security"),
    ("vulnerab", "security"),
    ("sanitiz", "security"),
    ("xss", "security"),
    ("csrf", "security"),
    ("secret", "security"),
    ("api key", "security"),
    ("payment", "payments"),
    ("stripe", "payments"),
    ("billing", "payments"),
    ("checkout", "payments"),
    ("invoice", "payments"),
    ("refund", "payments"),
    ("subscription", "payments"),
    ("migration", "data and migrations"),
    ("migrate", "data and migrations"),
    ("schema", "data and migrations"),
    ("database", "data and migrations"),
    ("postgres", "data and migrations"),
    ("sqlite", "data and migrations"),
    ("architecture", "architecture"),
    ("rearchitect", "architecture"),
    ("refactor", "architecture"),
    ("rewrite", "architecture"),
    ("restructure", "architecture"),
    ("monorepo", "architecture"),
    ("concurren", "concurrency"),
    ("thread", "concurrency"),
    ("race condition", "concurrency"),
    ("deadlock", "concurrency"),
    ("mutex", "concurrency"),
    ("delete all", "destructive operations"),
    ("drop table", "destructive operations"),
    ("truncate", "destructive operations"),
    ("wipe", "destructive operations"),
    ("purge", "destructive operations"),
];

const MEDIUM_SIGNALS: &[&str] = &[
    "component",
    "screen",
    "page",
    "feature",
    "endpoint",
    "api",
    "integrate",
    "integration",
    "persist",
    "storage",
    "cache",
    "hook",
    "form",
    "modal",
    "dialog",
    "route",
    "router",
    "state",
    "bug",
    "fix",
    "validation",
    "upload",
    "search",
    "filter",
    "sort",
    "pagination",
    "settings",
    "toggle",
    "notification",
    "export",
    "import",
];

pub(crate) const LOW_SIGNALS: &[&str] = &[
    "rename",
    "typo",
    "wording",
    "copy",
    "label",
    "text",
    "color",
    "colour",
    "padding",
    "margin",
    "spacing",
    "font",
    "comment",
    "docs",
    "documentation",
    "readme",
    "explain",
    "describe",
    "tooltip",
    "placeholder",
    "icon",
    "title",
    // Appearance words. A request that names one of these is describing how
    // something looks, which is one agent's work whatever else the sentence
    // mentions — "make the Settings button more rounded" read as a feature on
    // the word "settings" alone, and put two agents on a border radius.
    "rounded",
    "radius",
    "corner",
    "hover",
    "shadow",
    "opacity",
    "gradient",
    "border",
    "animation",
    "transition",
    "smooth",
];

const BREADTH_SIGNALS: &[&str] = &[
    "every",
    "all of",
    "across",
    "whole",
    "entire",
    "everywhere",
    "throughout",
    "codebase",
];

fn count_matches(haystack: &str, needles: &[&str]) -> Vec<String> {
    needles
        .iter()
        .filter(|needle| haystack.contains(**needle))
        .map(|needle| (*needle).to_string())
        .collect()
}

/// Classifies a request from its wording plus the shape of the project.
pub fn classify(prompt: &str, context: &ProjectContext) -> TaskClassification {
    let text = prompt.to_lowercase();
    let mut reasons = Vec::new();

    let mut sensitive_areas: Vec<String> = SENSITIVE_SIGNALS
        .iter()
        .filter(|(keyword, _)| text.contains(keyword))
        .map(|(_, area)| (*area).to_string())
        .collect();
    sensitive_areas.sort();
    sensitive_areas.dedup();
    let touches_sensitive_area = !sensitive_areas.is_empty();

    let medium_hits = count_matches(&text, MEDIUM_SIGNALS);
    let low_hits = count_matches(&text, LOW_SIGNALS);
    let breadth_hits = count_matches(&text, BREADTH_SIGNALS);

    let complexity = if touches_sensitive_area {
        reasons.push(format!(
            "The request touches {}, which FlagForge AI always treats as high complexity.",
            sensitive_areas.join(", ")
        ));
        TaskComplexity::High
    } else if !breadth_hits.is_empty() {
        reasons.push("The request is worded as a project-wide change.".to_string());
        TaskComplexity::High
    } else if low_hits.len() > medium_hits.len() {
        // A tie goes to the safer tier: "fix a typo" reads low, "fix the api" does not.
        reasons.push(format!(
            "The request looks like a small, local edit ({}).",
            low_hits.join(", ")
        ));
        TaskComplexity::Low
    } else if !medium_hits.is_empty() {
        reasons.push(format!(
            "The request describes contained feature work ({}).",
            medium_hits.join(", ")
        ));
        TaskComplexity::Medium
    } else {
        reasons.push(
            "No strong complexity signal was found, so FlagForge AI assumes a medium task."
                .to_string(),
        );
        TaskComplexity::Medium
    };

    let base_files = match complexity {
        TaskComplexity::Low => 1,
        TaskComplexity::Medium => 4,
        TaskComplexity::High => 10,
    };
    let mut estimated_affected_files = if breadth_hits.is_empty() {
        base_files
    } else {
        base_files * 2
    };
    if context.total_entries_scanned > 0 {
        estimated_affected_files = estimated_affected_files.min(context.total_entries_scanned);
    }
    reasons.push(format!(
        "Estimated {estimated_affected_files} affected file(s) in a project of {} scanned entries.",
        context.total_entries_scanned
    ));

    let mut confidence: f32 = 0.5;
    if touches_sensitive_area || !medium_hits.is_empty() || !low_hits.is_empty() {
        confidence += 0.2;
    }
    if !context.frameworks.is_empty() {
        confidence += 0.1;
        reasons.push(format!(
            "The project framework is recognized ({}).",
            context.frameworks.join(", ")
        ));
    } else {
        reasons.push("No framework was confidently detected.".to_string());
    }
    if !context.relevance_confidence_low {
        confidence += 0.1;
    } else {
        reasons.push("Relevant-file matching returned low-confidence results.".to_string());
    }
    if prompt.trim().chars().count() < 20 {
        confidence -= 0.2;
        reasons.push("The request is very short, which limits confidence.".to_string());
    }
    if !touches_sensitive_area {
        reasons.push("No security-sensitive area was detected.".to_string());
    }

    TaskClassification {
        complexity,
        confidence: confidence.clamp(0.0, 1.0),
        reasons,
        estimated_affected_files,
        sensitive_areas,
        touches_sensitive_area,
    }
}

/// Rough character budget the request would need: the excerpts already gathered
/// plus the on-disk size of relevant files that were not opened.
pub fn estimate_context_size(prompt: &str, context: &ProjectContext) -> usize {
    let unread: u64 = context
        .relevant_files
        .iter()
        .filter(|file| file.content_preview.is_none())
        .map(|file| file.size_bytes)
        .sum();

    prompt.len()
        + (context.limited_file_tree.len() * 48)
        + context.total_context_chars
        + unread as usize
}

/// Picks a tier from the classification, then applies the safety escalations.
/// Tier selection only: complexity, sensitivity, confidence and context size.
/// Kept separate from catalog resolution so tier rules stay testable on their own.
pub fn route_tier(
    classification: &TaskClassification,
    estimated_context_size: usize,
) -> (ModelTier, Vec<String>) {
    let mut reasons = Vec::new();

    let mut tier = match classification.complexity {
        TaskComplexity::Low => {
            reasons.push("The request looks low complexity, so Economy is enough.".to_string());
            ModelTier::Economy
        }
        TaskComplexity::Medium => {
            reasons.push("The request likely affects multiple related files.".to_string());
            ModelTier::Balanced
        }
        TaskComplexity::High => {
            reasons.push("The request is high complexity.".to_string());
            ModelTier::Advanced
        }
    };

    if classification.touches_sensitive_area {
        if tier != ModelTier::Advanced {
            reasons.push(format!(
                "Security-sensitive work ({}) always routes to Advanced.",
                classification.sensitive_areas.join(", ")
            ));
        } else {
            reasons.push(format!(
                "The request touches {}.",
                classification.sensitive_areas.join(", ")
            ));
        }
        tier = ModelTier::Advanced;
    }

    if classification.confidence < CONFIDENCE_THRESHOLD && tier != ModelTier::Advanced {
        tier = tier.upgraded();
        reasons.push(format!(
            "Classification confidence is {:.0}%, below the {:.0}% threshold, so the safer tier was chosen.",
            classification.confidence * 100.0,
            CONFIDENCE_THRESHOLD * 100.0
        ));
    }

    while estimated_context_size > tier.context_limit() && tier != ModelTier::Advanced {
        let previous = tier;
        tier = tier.upgraded();
        reasons.push(format!(
            "Estimated complete planning context of {estimated_context_size} characters exceeds the {} limit of {}, so FlagForge AI upgraded to {}.",
            previous.label(),
            previous.context_limit(),
            tier.label()
        ));
    }
    if estimated_context_size > ModelTier::Advanced.context_limit() {
        reasons.push(
            "Estimated complete planning context exceeds even the Advanced limit — the request may need to be split."
                .to_string(),
        );
    }

    (tier, reasons)
}

fn upgrade_conditions(classification: &TaskClassification, tier: ModelTier) -> Vec<String> {
    vec![
        format!(
            "Use {} if the affected area turns out larger than the estimated {} file(s).",
            tier.upgraded().label(),
            classification.estimated_affected_files
        ),
        format!(
            "Use {} if planning confidence falls below {:.0}%.",
            tier.upgraded().label(),
            CONFIDENCE_THRESHOLD * 100.0
        ),
        format!(
            "Use {} if a first attempt fails verification twice.",
            tier.upgraded().label()
        ),
    ]
}

/// Full routing: picks a tier, then resolves it to a concrete provider and model
/// through the catalog. No provider or model id is written down here.
pub fn route(
    classification: &TaskClassification,
    prompt: &str,
    context: &ProjectContext,
    catalog: &ModelCatalog,
) -> ModelDecision {
    let source_excerpt_characters = context.total_context_chars;
    let estimated_context_size = estimate_context_size(prompt, context);
    let (tier, mut reasons) = route_tier(classification, estimated_context_size);
    let upgrade_conditions = upgrade_conditions(classification, tier);

    let selected = match catalog.select(tier, estimated_context_size) {
        Ok(model) => model,
        Err(error) => {
            reasons.push(error.message());
            return ModelDecision {
                selected_tier: tier,
                selected_provider_id: String::new(),
                selected_model_id: String::new(),
                complexity: classification.complexity,
                reasons,
                confidence: classification.confidence,
                source_excerpt_characters,
                estimated_complete_context_characters: estimated_context_size,
                fallback_tier: tier.upgraded(),
                fallback_provider_id: None,
                fallback_model_id: None,
                upgrade_conditions,
            };
        }
    };

    if selected.tier != tier {
        reasons.push(format!(
            "No enabled {} model could hold the context, so FlagForge AI routed to the {} tier.",
            tier.label(),
            selected.tier.label()
        ));
    }
    reasons.push(format!(
        "Selected {} from the {} provider ({} token window).",
        selected.display_name, selected.provider_id, selected.maximum_context_tokens
    ));

    let fallback = catalog.fallback(selected, estimated_context_size);

    ModelDecision {
        selected_tier: selected.tier,
        selected_provider_id: selected.provider_id.clone(),
        selected_model_id: selected.model_id.clone(),
        complexity: classification.complexity,
        reasons,
        confidence: classification.confidence,
        source_excerpt_characters,
        estimated_complete_context_characters: estimated_context_size,
        fallback_tier: fallback.map(|model| model.tier).unwrap_or(tier.upgraded()),
        fallback_provider_id: fallback.map(|model| model.provider_id.clone()),
        fallback_model_id: fallback.map(|model| model.model_id.clone()),
        upgrade_conditions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::build;
    use crate::limits::ContextLimits;
    use crate::testutil::TempDir;

    fn context_for(files: &[(&str, &str)], prompt: &str) -> ProjectContext {
        let tmp = TempDir::new("classify");
        for (relative, contents) in files {
            let path = tmp.path().join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        }
        build(tmp.path(), prompt, &ContextLimits::default())
    }

    fn classify_prompt(prompt: &str) -> TaskClassification {
        let context = context_for(
            &[
                ("package.json", r#"{"dependencies":{"react":"19"}}"#),
                ("src/components/Settings.tsx", "x"),
            ],
            prompt,
        );
        classify(prompt, &context)
    }

    #[test]
    fn small_edits_classify_as_low() {
        for prompt in [
            "rename the submit label to Save",
            "fix a typo in the readme",
            "change the padding on the sidebar",
        ] {
            assert_eq!(
                classify_prompt(prompt).complexity,
                TaskComplexity::Low,
                "expected low for: {prompt}"
            );
        }
    }

    #[test]
    fn contained_feature_work_classifies_as_medium() {
        for prompt in [
            "add a settings component with a toggle",
            "integrate the existing weather api endpoint",
            "persist the sidebar state in local storage",
        ] {
            assert_eq!(
                classify_prompt(prompt).complexity,
                TaskComplexity::Medium,
                "expected medium for: {prompt}"
            );
        }
    }

    #[test]
    fn sensitive_work_classifies_as_high_with_areas() {
        let classification = classify_prompt("add oauth login and store the session token");

        assert_eq!(classification.complexity, TaskComplexity::High);
        assert!(classification.touches_sensitive_area);
        assert!(classification
            .sensitive_areas
            .contains(&"authentication".to_string()));
    }

    #[test]
    fn project_wide_wording_classifies_as_high() {
        assert_eq!(
            classify_prompt("rename this helper across the entire codebase").complexity,
            TaskComplexity::High
        );
    }

    #[test]
    fn unknown_requests_default_to_medium() {
        assert_eq!(
            classify_prompt("do the thing we discussed yesterday").complexity,
            TaskComplexity::Medium
        );
    }

    #[test]
    fn estimated_files_never_exceed_project_size() {
        let context = context_for(&[("only.ts", "x")], "refactor the whole architecture");
        let classification = classify("refactor the whole architecture", &context);

        assert!(classification.estimated_affected_files <= context.total_entries_scanned);
    }

    #[test]
    fn low_complexity_routes_to_economy() {
        let classification = TaskClassification {
            complexity: TaskComplexity::Low,
            confidence: 0.8,
            reasons: vec![],
            estimated_affected_files: 1,
            sensitive_areas: vec![],
            touches_sensitive_area: false,
        };

        assert_eq!(route_tier(&classification, 1_000).0, ModelTier::Economy);
    }

    #[test]
    fn medium_complexity_routes_to_balanced() {
        let classification = TaskClassification {
            complexity: TaskComplexity::Medium,
            confidence: 0.8,
            reasons: vec![],
            estimated_affected_files: 4,
            sensitive_areas: vec![],
            touches_sensitive_area: false,
        };

        assert_eq!(route_tier(&classification, 1_000).0, ModelTier::Balanced);
    }

    #[test]
    fn sensitive_low_complexity_still_routes_to_advanced() {
        let classification = TaskClassification {
            complexity: TaskComplexity::Low,
            confidence: 0.95,
            reasons: vec![],
            estimated_affected_files: 1,
            sensitive_areas: vec!["payments".to_string()],
            touches_sensitive_area: true,
        };

        let decision = route_tier(&classification, 100);

        assert_eq!(decision.0, ModelTier::Advanced);
        assert!(decision.1.iter().any(|reason| reason.contains("payments")));
    }

    #[test]
    fn low_confidence_upgrades_to_the_safer_tier() {
        let classification = TaskClassification {
            complexity: TaskComplexity::Low,
            confidence: 0.3,
            reasons: vec![],
            estimated_affected_files: 1,
            sensitive_areas: vec![],
            touches_sensitive_area: false,
        };

        let decision = route_tier(&classification, 100);

        assert_eq!(decision.0, ModelTier::Balanced);
        assert!(decision
            .1
            .iter()
            .any(|reason| reason.contains("confidence")));
    }

    #[test]
    fn oversized_context_upgrades_the_tier() {
        let classification = TaskClassification {
            complexity: TaskComplexity::Low,
            confidence: 0.9,
            reasons: vec![],
            estimated_affected_files: 1,
            sensitive_areas: vec![],
            touches_sensitive_area: false,
        };

        let decision = route_tier(&classification, ECONOMY_CONTEXT_LIMIT + 1);

        assert_eq!(decision.0, ModelTier::Balanced);

        let huge = route_tier(&classification, BALANCED_CONTEXT_LIMIT + 1);
        assert_eq!(huge.0, ModelTier::Advanced);
    }

    #[test]
    fn decision_always_offers_an_upgrade_path() {
        let classification = classify_prompt("add a settings toggle");
        let decision = route(
            &classification,
            "add a settings toggle",
            &context_for(&[("package.json", "{}")], "add a settings toggle"),
            &ModelCatalog::builtin(),
        );

        assert_eq!(decision.fallback_tier, ModelTier::Advanced);
        assert_eq!(decision.upgrade_conditions.len(), 3);
        assert!(decision
            .upgrade_conditions
            .iter()
            .any(|condition| condition.contains("verification twice")));
    }
}
