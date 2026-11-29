//! The model catalog: which providers and models exist, what they can do, and
//! which one a tier resolves to. Stable ids live here and nowhere else, so no
//! other module hardcodes a provider or model name.

use crate::classify::ModelTier;
use serde::{Deserialize, Serialize};

pub const PROVIDER_MOCK: &str = "mock";
pub const PROVIDER_OPENAI: &str = "openai";
pub const PROVIDER_ANTHROPIC: &str = "anthropic";

/// Rough characters-per-token used to compare a character budget against a
/// model's token window. Deliberately conservative.
pub const CHARS_PER_TOKEN: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CostClass {
    None,
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpeedClass {
    Instant,
    Fast,
    Standard,
    Deliberate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeprecationStatus {
    Current,
    Deprecated,
    Retired,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelEntry {
    pub provider_id: String,
    /// Stable identifier. Never shown as a label.
    pub model_id: String,
    pub display_name: String,
    pub tier: ModelTier,
    pub enabled: bool,
    pub supports_planning: bool,
    pub supports_tool_use: bool,
    pub supports_vision: bool,
    pub maximum_context_tokens: usize,
    pub relative_cost_class: CostClass,
    pub speed_class: SpeedClass,
    pub deprecation_status: DeprecationStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderEntry {
    pub provider_id: String,
    pub display_name: String,
    pub enabled: bool,
    /// True only when the provider can actually produce a plan today.
    pub available_for_planning: bool,
    pub requires_credentials: bool,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalog {
    pub providers: Vec<ProviderEntry>,
    pub models: Vec<ModelEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    UnknownProvider(String),
    UnknownModel(String),
    ProviderDisabled(String),
    ModelDisabled(String),
    ModelCannotPlan(String),
    ContextTooLarge {
        needed_tokens: usize,
        largest_window: usize,
    },
    NoModelForTier(ModelTier),
}

impl CatalogError {
    pub fn message(&self) -> String {
        match self {
            CatalogError::UnknownProvider(id) => format!("Unknown provider `{id}`."),
            CatalogError::UnknownModel(id) => format!("Unknown model `{id}`."),
            CatalogError::ProviderDisabled(id) => {
                format!("Provider `{id}` is not enabled in this build.")
            }
            CatalogError::ModelDisabled(id) => format!("Model `{id}` is disabled."),
            CatalogError::ModelCannotPlan(id) => {
                format!("Model `{id}` does not support planning.")
            }
            CatalogError::ContextTooLarge {
                needed_tokens,
                largest_window,
            } => format!(
                "The request needs about {needed_tokens} tokens of context but the largest available model window is {largest_window}. Narrow the request."
            ),
            CatalogError::NoModelForTier(tier) => {
                format!("No enabled planning model is available for the {} tier.", tier.label())
            }
        }
    }
}

/// The model a tier resolves to for the local provider. Used when migrating a
/// workspace written before decisions recorded a provider and model.
pub fn mock_model_id(tier: ModelTier) -> &'static str {
    match tier {
        ModelTier::Economy => "mock-economy",
        ModelTier::Balanced => "mock-balanced",
        ModelTier::Advanced => "mock-advanced",
    }
}

pub fn chars_to_tokens(chars: usize) -> usize {
    chars.div_ceil(CHARS_PER_TOKEN)
}

impl Default for ModelCatalog {
    fn default() -> Self {
        Self::builtin()
    }
}

impl ModelCatalog {
    /// The catalog shipped with this build. Only the mock provider is enabled;
    /// the others exist so the boundary is real, not so work routes to them.
    pub fn builtin() -> Self {
        let mock = |model_id: &str, display: &str, tier, window, speed| ModelEntry {
            provider_id: PROVIDER_MOCK.to_string(),
            model_id: model_id.to_string(),
            display_name: display.to_string(),
            tier,
            enabled: true,
            supports_planning: true,
            supports_tool_use: false,
            supports_vision: false,
            maximum_context_tokens: window,
            relative_cost_class: CostClass::None,
            speed_class: speed,
            deprecation_status: DeprecationStatus::Current,
        };

        // Placeholders only: no real model names are guessed, and nothing here
        // is enabled or routable until a later milestone wires the adapters up.
        let placeholder =
            |provider: &str, model_id: &str, display: &str, tier, window| ModelEntry {
                provider_id: provider.to_string(),
                model_id: model_id.to_string(),
                display_name: display.to_string(),
                tier,
                enabled: false,
                supports_planning: true,
                supports_tool_use: true,
                supports_vision: false,
                maximum_context_tokens: window,
                relative_cost_class: CostClass::Medium,
                speed_class: SpeedClass::Standard,
                deprecation_status: DeprecationStatus::Current,
            };

        Self {
            providers: vec![
                ProviderEntry {
                    provider_id: PROVIDER_MOCK.to_string(),
                    display_name: "Mock (local)".to_string(),
                    enabled: true,
                    available_for_planning: true,
                    requires_credentials: false,
                    summary: "Deterministic local planning. No network, no cost, no API key."
                        .to_string(),
                },
                ProviderEntry {
                    provider_id: PROVIDER_OPENAI.to_string(),
                    display_name: "OpenAI".to_string(),
                    enabled: false,
                    available_for_planning: false,
                    requires_credentials: true,
                    summary: "Adapter boundary only. No requests are sent in this build."
                        .to_string(),
                },
                ProviderEntry {
                    provider_id: PROVIDER_ANTHROPIC.to_string(),
                    display_name: "Anthropic".to_string(),
                    enabled: false,
                    available_for_planning: false,
                    requires_credentials: true,
                    summary: "Adapter boundary only. No requests are sent in this build."
                        .to_string(),
                },
            ],
            models: vec![
                mock(
                    "mock-economy",
                    "Mock Economy",
                    ModelTier::Economy,
                    32_000,
                    SpeedClass::Instant,
                ),
                mock(
                    "mock-balanced",
                    "Mock Balanced",
                    ModelTier::Balanced,
                    128_000,
                    SpeedClass::Instant,
                ),
                mock(
                    "mock-advanced",
                    "Mock Advanced",
                    ModelTier::Advanced,
                    400_000,
                    SpeedClass::Instant,
                ),
                placeholder(
                    PROVIDER_OPENAI,
                    "openai-placeholder-economy",
                    "OpenAI economy (placeholder)",
                    ModelTier::Economy,
                    64_000,
                ),
                placeholder(
                    PROVIDER_OPENAI,
                    "openai-placeholder-advanced",
                    "OpenAI advanced (placeholder)",
                    ModelTier::Advanced,
                    200_000,
                ),
                placeholder(
                    PROVIDER_ANTHROPIC,
                    "anthropic-placeholder-balanced",
                    "Anthropic balanced (placeholder)",
                    ModelTier::Balanced,
                    200_000,
                ),
                placeholder(
                    PROVIDER_ANTHROPIC,
                    "anthropic-placeholder-advanced",
                    "Anthropic advanced (placeholder)",
                    ModelTier::Advanced,
                    400_000,
                ),
            ],
        }
    }

    pub fn provider(&self, provider_id: &str) -> Option<&ProviderEntry> {
        self.providers
            .iter()
            .find(|provider| provider.provider_id == provider_id)
    }

    pub fn model(&self, provider_id: &str, model_id: &str) -> Option<&ModelEntry> {
        self.models
            .iter()
            .find(|model| model.provider_id == provider_id && model.model_id == model_id)
    }

    /// Structural problems that would make routing unsafe.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut problems = Vec::new();

        for (index, model) in self.models.iter().enumerate() {
            if model.model_id.trim().is_empty() {
                problems.push(format!("Model {index} has an empty id."));
            }
            if model.display_name.trim().is_empty() {
                problems.push(format!("Model `{}` has no display name.", model.model_id));
            }
            if model.maximum_context_tokens == 0 {
                problems.push(format!(
                    "Model `{}` declares a zero context window.",
                    model.model_id
                ));
            }
            if self.provider(&model.provider_id).is_none() {
                problems.push(format!(
                    "Model `{}` names unknown provider `{}`.",
                    model.model_id, model.provider_id
                ));
            }
            if self
                .models
                .iter()
                .filter(|other| other.model_id == model.model_id)
                .count()
                > 1
            {
                problems.push(format!("Model id `{}` is duplicated.", model.model_id));
            }
            if model.enabled && model.deprecation_status == DeprecationStatus::Retired {
                problems.push(format!(
                    "Model `{}` is retired but still enabled.",
                    model.model_id
                ));
            }
        }

        for provider in &self.providers {
            if provider.provider_id.trim().is_empty() {
                problems.push("A provider has an empty id.".to_string());
            }
            if provider.available_for_planning && !provider.enabled {
                problems.push(format!(
                    "Provider `{}` claims planning availability while disabled.",
                    provider.provider_id
                ));
            }
        }

        problems.sort();
        problems.dedup();
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }

    fn is_routable(&self, model: &ModelEntry) -> bool {
        model.enabled
            && model.supports_planning
            && model.deprecation_status != DeprecationStatus::Retired
            && self
                .provider(&model.provider_id)
                .is_some_and(|provider| provider.enabled && provider.available_for_planning)
    }

    fn largest_routable_window(&self) -> usize {
        self.models
            .iter()
            .filter(|model| self.is_routable(model))
            .map(|model| model.maximum_context_tokens)
            .max()
            .unwrap_or(0)
    }

    /// First routable model at the tier that fits the context. Catalog order is
    /// the tie-break, so mock selection is deterministic.
    fn at_tier(&self, tier: ModelTier, needed_tokens: usize) -> Option<&ModelEntry> {
        self.models.iter().find(|model| {
            model.tier == tier
                && self.is_routable(model)
                && model.maximum_context_tokens >= needed_tokens
        })
    }

    /// Resolves a tier to a concrete model, climbing tiers when the context does
    /// not fit. Never returns a disabled model or one that cannot plan.
    pub fn select(
        &self,
        tier: ModelTier,
        needed_context_chars: usize,
    ) -> Result<&ModelEntry, CatalogError> {
        let needed_tokens = chars_to_tokens(needed_context_chars);

        let mut candidate = tier;
        loop {
            if let Some(model) = self.at_tier(candidate, needed_tokens) {
                return Ok(model);
            }
            let next = candidate.upgraded();
            if next == candidate {
                break;
            }
            candidate = next;
        }

        let largest = self.largest_routable_window();
        if largest == 0 {
            return Err(CatalogError::NoModelForTier(tier));
        }
        if needed_tokens > largest {
            return Err(CatalogError::ContextTooLarge {
                needed_tokens,
                largest_window: largest,
            });
        }
        Err(CatalogError::NoModelForTier(tier))
    }

    /// The model an escalation would move to, if a different one exists.
    pub fn fallback(
        &self,
        selected: &ModelEntry,
        needed_context_chars: usize,
    ) -> Option<&ModelEntry> {
        let needed_tokens = chars_to_tokens(needed_context_chars);
        let upgraded = selected.tier.upgraded();
        self.at_tier(upgraded, needed_tokens)
            .filter(|model| model.model_id != selected.model_id)
            .or_else(|| {
                self.models
                    .iter()
                    .filter(|model| {
                        self.is_routable(model)
                            && model.model_id != selected.model_id
                            && model.maximum_context_tokens >= needed_tokens
                    })
                    .max_by_key(|model| model.maximum_context_tokens)
            })
    }

    /// Checks an explicitly requested provider and model before routing to it.
    pub fn ensure_routable(
        &self,
        provider_id: &str,
        model_id: &str,
    ) -> Result<&ModelEntry, CatalogError> {
        let provider = self
            .provider(provider_id)
            .ok_or_else(|| CatalogError::UnknownProvider(provider_id.to_string()))?;
        if !provider.enabled {
            return Err(CatalogError::ProviderDisabled(provider_id.to_string()));
        }

        let model = self
            .model(provider_id, model_id)
            .ok_or_else(|| CatalogError::UnknownModel(model_id.to_string()))?;
        if !model.enabled {
            return Err(CatalogError::ModelDisabled(model_id.to_string()));
        }
        if !model.supports_planning {
            return Err(CatalogError::ModelCannotPlan(model_id.to_string()));
        }
        Ok(model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_catalog_validates() {
        assert_eq!(ModelCatalog::builtin().validate(), Ok(()));
    }

    #[test]
    fn invalid_entries_fail_validation() {
        let mut catalog = ModelCatalog::builtin();
        catalog.models.push(ModelEntry {
            provider_id: "nope".to_string(),
            model_id: String::new(),
            display_name: String::new(),
            tier: ModelTier::Economy,
            enabled: true,
            supports_planning: true,
            supports_tool_use: false,
            supports_vision: false,
            maximum_context_tokens: 0,
            relative_cost_class: CostClass::Low,
            speed_class: SpeedClass::Fast,
            deprecation_status: DeprecationStatus::Current,
        });

        let problems = catalog.validate().unwrap_err();

        assert!(problems.iter().any(|p| p.contains("empty id")));
        assert!(problems.iter().any(|p| p.contains("zero context window")));
        assert!(problems.iter().any(|p| p.contains("unknown provider")));
    }

    #[test]
    fn duplicate_model_ids_fail_validation() {
        let mut catalog = ModelCatalog::builtin();
        let clone = catalog.models[0].clone();
        catalog.models.push(clone);

        assert!(catalog
            .validate()
            .unwrap_err()
            .iter()
            .any(|problem| problem.contains("duplicated")));
    }

    #[test]
    fn each_tier_resolves_to_its_mock_model() {
        let catalog = ModelCatalog::builtin();

        assert_eq!(
            catalog.select(ModelTier::Economy, 100).unwrap().model_id,
            "mock-economy"
        );
        assert_eq!(
            catalog.select(ModelTier::Balanced, 100).unwrap().model_id,
            "mock-balanced"
        );
        assert_eq!(
            catalog.select(ModelTier::Advanced, 100).unwrap().model_id,
            "mock-advanced"
        );
    }

    #[test]
    fn selection_is_deterministic() {
        let catalog = ModelCatalog::builtin();
        let first = catalog.select(ModelTier::Balanced, 5_000).unwrap().clone();

        for _ in 0..5 {
            assert_eq!(catalog.select(ModelTier::Balanced, 5_000).unwrap(), &first);
        }
    }

    #[test]
    fn a_disabled_model_is_never_selected() {
        let catalog = ModelCatalog::builtin();

        for _ in 0..3 {
            let chosen = catalog.select(ModelTier::Advanced, 1_000).unwrap();
            assert_eq!(chosen.provider_id, PROVIDER_MOCK);
            assert!(chosen.enabled);
        }
        assert!(catalog
            .models
            .iter()
            .any(|model| !model.enabled && model.provider_id == PROVIDER_OPENAI));
    }

    #[test]
    fn a_model_that_cannot_plan_is_never_selected() {
        let mut catalog = ModelCatalog::builtin();
        for model in &mut catalog.models {
            if model.model_id == "mock-economy" {
                model.supports_planning = false;
            }
        }

        // Economy can no longer plan, so routing climbs to the next tier.
        assert_eq!(
            catalog.select(ModelTier::Economy, 100).unwrap().model_id,
            "mock-balanced"
        );
    }

    #[test]
    fn a_context_larger_than_the_tier_window_upgrades() {
        let catalog = ModelCatalog::builtin();
        // 32k tokens is the economy window; ask for more.
        let chars = 33_000 * CHARS_PER_TOKEN;

        assert_eq!(
            catalog.select(ModelTier::Economy, chars).unwrap().model_id,
            "mock-balanced"
        );
    }

    #[test]
    fn a_context_larger_than_every_window_is_an_error() {
        let catalog = ModelCatalog::builtin();
        let chars = 500_000 * CHARS_PER_TOKEN;

        match catalog.select(ModelTier::Economy, chars) {
            Err(CatalogError::ContextTooLarge { largest_window, .. }) => {
                assert_eq!(largest_window, 400_000);
            }
            other => panic!("expected ContextTooLarge, got {other:?}"),
        }
    }

    #[test]
    fn a_fallback_model_is_offered() {
        let catalog = ModelCatalog::builtin();
        let selected = catalog.select(ModelTier::Economy, 100).unwrap();

        let fallback = catalog.fallback(selected, 100).expect("a fallback");

        assert_ne!(fallback.model_id, selected.model_id);
        assert!(fallback.enabled);
    }

    #[test]
    fn requested_providers_and_models_are_checked() {
        let catalog = ModelCatalog::builtin();

        assert!(catalog
            .ensure_routable(PROVIDER_MOCK, "mock-balanced")
            .is_ok());
        assert_eq!(
            catalog.ensure_routable("nope", "mock-balanced"),
            Err(CatalogError::UnknownProvider("nope".to_string()))
        );
        assert_eq!(
            catalog.ensure_routable(PROVIDER_OPENAI, "openai-placeholder-economy"),
            Err(CatalogError::ProviderDisabled(PROVIDER_OPENAI.to_string()))
        );
        assert_eq!(
            catalog.ensure_routable(PROVIDER_MOCK, "nope"),
            Err(CatalogError::UnknownModel("nope".to_string()))
        );
    }

    #[test]
    fn model_ids_are_stable_and_separate_from_labels() {
        let catalog = ModelCatalog::builtin();

        for model in &catalog.models {
            assert!(!model.model_id.contains(' '));
            assert_ne!(model.model_id, model.display_name);
        }
    }
}
