//! Provider-independent planning.
//!
//! Core planning knows about the trait, never about a specific provider. The
//! mock provider is the only one that can produce a plan in this build; the
//! others exist so the boundary is real and adding a third changes nothing here.

use crate::catalog::{PROVIDER_ANTHROPIC, PROVIDER_MOCK, PROVIDER_OPENAI};
use crate::classify::{ModelDecision, TaskClassification};
use crate::context::ProjectContext;
use crate::credentials::redact;
use crate::limits::ContextLimits;
use crate::plan::{self, TaskPlan};
use crate::records::ProjectRecord;
use crate::task::TaskRequest;
use serde::{Deserialize, Serialize};

/// Everything a provider needs. Owned, so the caller can keep mutating the
/// workspace (to append events) while a provider runs.
#[derive(Debug, Clone)]
pub struct PlanningRequest {
    pub task: TaskRequest,
    pub project: ProjectRecord,
    pub project_context: ProjectContext,
    pub classification: TaskClassification,
    pub model_decision: ModelDecision,
    pub context_limits: ContextLimits,
    pub requested_provider_id: String,
    pub requested_model_id: String,
    pub correlation_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderPlanResponse {
    pub provider_id: String,
    pub model_id: String,
    pub plan: TaskPlan,
    pub input_token_estimate: usize,
    pub output_token_estimate: usize,
    pub estimated_cost_usd: f64,
    pub finish_reason: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanningProviderError {
    UnknownProvider(String),
    Disabled { provider_id: String, reason: String },
    NotConfigured { provider_id: String, reason: String },
    Unsupported { provider_id: String, reason: String },
    Failed { provider_id: String, reason: String },
}

impl PlanningProviderError {
    /// Always redacted: a provider error is the classic place a key leaks.
    pub fn message(&self) -> String {
        let raw = match self {
            PlanningProviderError::UnknownProvider(id) => {
                format!("`{id}` is not a known planning provider.")
            }
            PlanningProviderError::Disabled {
                provider_id,
                reason,
            }
            | PlanningProviderError::NotConfigured {
                provider_id,
                reason,
            }
            | PlanningProviderError::Unsupported {
                provider_id,
                reason,
            }
            | PlanningProviderError::Failed {
                provider_id,
                reason,
            } => {
                format!("{provider_id}: {reason}")
            }
        };
        redact(&raw)
    }
}

/// Operational events only. Callers must never push reasoning or scratch work
/// through this — see the `no_chain_of_thought_fields_exist` test.
pub trait PlanningEventSink {
    fn emit(&mut self, event_type: &str, message: &str, metadata: serde_json::Value);
}

pub trait PlanningProvider: Send + Sync {
    fn provider_id(&self) -> &'static str;
    fn enabled(&self) -> bool;
    fn supports(&self, request: &PlanningRequest) -> bool;
    fn create_plan(
        &self,
        request: &PlanningRequest,
        events: &mut dyn PlanningEventSink,
    ) -> Result<ProviderPlanResponse, PlanningProviderError>;
}

fn token_estimate(chars: usize) -> usize {
    crate::catalog::chars_to_tokens(chars)
}

/// Wraps the deterministic local planner. No network, no cost.
pub struct MockPlanningProvider;

impl PlanningProvider for MockPlanningProvider {
    fn provider_id(&self) -> &'static str {
        PROVIDER_MOCK
    }

    fn enabled(&self) -> bool {
        true
    }

    fn supports(&self, request: &PlanningRequest) -> bool {
        request.requested_provider_id == PROVIDER_MOCK
    }

    fn create_plan(
        &self,
        request: &PlanningRequest,
        events: &mut dyn PlanningEventSink,
    ) -> Result<ProviderPlanResponse, PlanningProviderError> {
        if !self.supports(request) {
            return Err(PlanningProviderError::Unsupported {
                provider_id: PROVIDER_MOCK.to_string(),
                reason: format!(
                    "asked to serve provider `{}`",
                    request.requested_provider_id
                ),
            });
        }

        events.emit(
            "provider_started",
            "Mock planning provider started",
            serde_json::json!({
                "providerId": PROVIDER_MOCK,
                "modelId": request.requested_model_id,
                "projectId": request.project.id,
                "correlationId": request.correlation_id,
                "contextCharacterLimit": request.context_limits.max_total_context_chars,
                "network": false,
            }),
        );

        let plan = plan::generate(
            &request.task,
            &request.project_context,
            &request.classification,
            &request.model_decision,
        );

        let input_chars = request.task.prompt.len() + request.project_context.total_context_chars;
        let output_chars = serde_json::to_string(&plan)
            .map(|serialized| serialized.len())
            .map_err(|error| PlanningProviderError::Failed {
                provider_id: PROVIDER_MOCK.to_string(),
                reason: format!("the generated plan could not be serialized: {error}"),
            })?;

        Ok(ProviderPlanResponse {
            provider_id: PROVIDER_MOCK.to_string(),
            model_id: request.requested_model_id.clone(),
            plan,
            input_token_estimate: token_estimate(input_chars),
            output_token_estimate: token_estimate(output_chars),
            estimated_cost_usd: 0.0,
            finish_reason: "complete".to_string(),
            warnings: vec![
                "No external AI model was called: this plan was produced locally by deterministic rules."
                    .to_string(),
            ],
        })
    }
}

/// Adapter boundary only. Deliberately holds no HTTP client.
pub struct UnavailableProvider {
    provider_id: &'static str,
    display_name: &'static str,
}

impl PlanningProvider for UnavailableProvider {
    fn provider_id(&self) -> &'static str {
        self.provider_id
    }

    fn enabled(&self) -> bool {
        false
    }

    fn supports(&self, _request: &PlanningRequest) -> bool {
        false
    }

    fn create_plan(
        &self,
        _request: &PlanningRequest,
        _events: &mut dyn PlanningEventSink,
    ) -> Result<ProviderPlanResponse, PlanningProviderError> {
        Err(PlanningProviderError::NotConfigured {
            provider_id: self.provider_id.to_string(),
            reason: format!(
                "the {} adapter is a boundary only in this build — no request is sent and no credential is stored",
                self.display_name
            ),
        })
    }
}

pub struct ProviderRegistry {
    providers: Vec<Box<dyn PlanningProvider>>,
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self::builtin()
    }
}

impl ProviderRegistry {
    pub fn builtin() -> Self {
        Self {
            providers: vec![
                Box::new(MockPlanningProvider),
                Box::new(UnavailableProvider {
                    provider_id: PROVIDER_OPENAI,
                    display_name: "OpenAI",
                }),
                Box::new(UnavailableProvider {
                    provider_id: PROVIDER_ANTHROPIC,
                    display_name: "Anthropic",
                }),
            ],
        }
    }

    /// Resolves by stable id, rejecting unknown and disabled providers.
    pub fn resolve(
        &self,
        provider_id: &str,
    ) -> Result<&dyn PlanningProvider, PlanningProviderError> {
        let provider = self
            .providers
            .iter()
            .find(|provider| provider.provider_id() == provider_id)
            .ok_or_else(|| PlanningProviderError::UnknownProvider(provider_id.to_string()))?;

        if !provider.enabled() {
            return Err(PlanningProviderError::Disabled {
                provider_id: provider_id.to_string(),
                reason: "this provider is not enabled in this build".to_string(),
            });
        }

        Ok(provider.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::ModelCatalog;
    use crate::classify::{classify, route, ModelTier};
    use crate::context::build;
    use crate::testutil::TempDir;
    use std::fs;
    use std::path::Path;

    #[derive(Default)]
    struct RecordingSink {
        events: Vec<(String, String, serde_json::Value)>,
    }

    impl PlanningEventSink for RecordingSink {
        fn emit(&mut self, event_type: &str, message: &str, metadata: serde_json::Value) {
            self.events
                .push((event_type.to_string(), message.to_string(), metadata));
        }
    }

    fn sample_request(root: &Path, prompt: &str, provider_id: &str) -> PlanningRequest {
        let limits = ContextLimits::default();
        let context = build(root, prompt, &limits);
        let classification = classify(prompt, &context);
        let catalog = ModelCatalog::builtin();
        let decision = route(&classification, prompt, &context, &catalog);
        let task = crate::testutil::task_request(
            &context.project_path,
            prompt,
            crate::task::TaskStatus::Planned,
        );

        PlanningRequest {
            requested_provider_id: provider_id.to_string(),
            requested_model_id: decision.selected_model_id.clone(),
            correlation_id: "corr-1".to_string(),
            project: ProjectRecord {
                id: "prj_1".to_string(),
                canonical_path: context.project_path.clone(),
                name: context.project_name.clone(),
                created_at: 1,
                last_opened_at: 2,
                languages: context.languages.clone(),
                frameworks: context.frameworks.clone(),
                is_git_repository: context.git.is_repository,
                last_detection_at: 2,
                detection_warnings: Vec::new(),
                folder_accessible: true,
            },
            task,
            project_context: context,
            classification,
            model_decision: decision,
            context_limits: limits,
        }
    }

    fn project() -> TempDir {
        let tmp = TempDir::new("providers");
        fs::create_dir_all(tmp.path().join("src")).unwrap();
        fs::write(
            tmp.path().join("src").join("Settings.tsx"),
            "export function SettingsPanel() {}\n",
        )
        .unwrap();
        tmp
    }

    #[test]
    fn the_registry_resolves_the_mock_provider() {
        let registry = ProviderRegistry::builtin();

        let provider = registry.resolve(PROVIDER_MOCK).expect("mock provider");

        assert_eq!(provider.provider_id(), PROVIDER_MOCK);
        assert!(provider.enabled());
    }

    #[test]
    fn the_registry_rejects_unknown_providers() {
        let registry = ProviderRegistry::builtin();

        assert_eq!(
            registry.resolve("does-not-exist").err(),
            Some(PlanningProviderError::UnknownProvider(
                "does-not-exist".to_string()
            ))
        );
    }

    #[test]
    fn the_registry_rejects_disabled_providers() {
        let registry = ProviderRegistry::builtin();

        for provider_id in [PROVIDER_OPENAI, PROVIDER_ANTHROPIC] {
            match registry.resolve(provider_id).err() {
                Some(PlanningProviderError::Disabled {
                    provider_id: id, ..
                }) => {
                    assert_eq!(id, provider_id);
                }
                other => panic!("expected {provider_id} to be disabled, got {other:?}"),
            }
        }
    }

    #[test]
    fn the_mock_provider_produces_a_plan_at_zero_cost() {
        let tmp = project();
        let request = sample_request(tmp.path(), "add a settings panel", PROVIDER_MOCK);
        let mut sink = RecordingSink::default();

        let response = MockPlanningProvider
            .create_plan(&request, &mut sink)
            .expect("a plan");

        assert_eq!(response.provider_id, PROVIDER_MOCK);
        assert_eq!(response.estimated_cost_usd, 0.0);
        assert_eq!(response.finish_reason, "complete");
        assert!(response.input_token_estimate > 0);
        assert!(response.plan.changed_files.is_empty());
        assert!(response
            .warnings
            .iter()
            .any(|warning| warning.contains("No external AI model was called")));
        assert!(sink
            .events
            .iter()
            .any(|(event_type, _, _)| event_type == "provider_started"));
    }

    #[test]
    fn the_disabled_adapters_report_that_they_are_not_configured() {
        let tmp = project();

        for (provider_id, display) in [
            (PROVIDER_OPENAI, "OpenAI"),
            (PROVIDER_ANTHROPIC, "Anthropic"),
        ] {
            let adapter = UnavailableProvider {
                provider_id,
                display_name: display,
            };
            let request = sample_request(tmp.path(), "add a settings panel", provider_id);
            let mut sink = RecordingSink::default();

            let error = adapter.create_plan(&request, &mut sink).unwrap_err();

            assert!(matches!(error, PlanningProviderError::NotConfigured { .. }));
            assert!(error.message().contains("boundary only"));
            assert!(!adapter.supports(&request));
            assert!(sink.events.is_empty(), "a disabled adapter emitted events");
        }
    }

    #[test]
    fn a_provider_asked_to_serve_another_provider_fails_cleanly() {
        let tmp = project();
        let request = sample_request(tmp.path(), "add a settings panel", PROVIDER_OPENAI);
        let mut sink = RecordingSink::default();

        let error = MockPlanningProvider
            .create_plan(&request, &mut sink)
            .unwrap_err();

        assert!(matches!(error, PlanningProviderError::Unsupported { .. }));
    }

    #[test]
    fn provider_errors_are_redacted() {
        let error = PlanningProviderError::Failed {
            provider_id: PROVIDER_OPENAI.to_string(),
            reason: "rejected key sk-proj-abcd1234efgh5678ijkl".to_string(),
        };

        assert!(!error.message().contains("sk-proj-abcd1234"));
        assert!(error.message().contains("[redacted]"));
    }

    #[test]
    fn the_mock_model_matches_the_routed_tier() {
        let tmp = project();
        let request = sample_request(tmp.path(), "add a settings panel", PROVIDER_MOCK);

        assert_eq!(request.model_decision.selected_provider_id, PROVIDER_MOCK);
        assert!(request
            .model_decision
            .selected_model_id
            .starts_with("mock-"));
        assert!(matches!(
            request.model_decision.selected_tier,
            ModelTier::Economy | ModelTier::Balanced | ModelTier::Advanced
        ));
    }
}
