//! The planner run lifecycle: one agent run per Create Plan press, an
//! append-only event trail, and a provider chosen per run rather than globally.

use crate::catalog::ModelCatalog;
use crate::classify;
use crate::context;
use crate::limits::ContextLimits;
use crate::providers::{PlanningEventSink, PlanningRequest, ProviderRegistry};
use crate::records::{
    self, AgentEventRecord, AgentRole, AgentRunRecord, ProjectRecord, RunStatus, Workspace,
};
use crate::task::{PlanResult, TaskRequest};
use serde::Serialize;
use std::path::Path;

/// The outcome the command layer returns, whether the run succeeded or not.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanningOutcome {
    pub result: Option<PlanResult>,
    pub run: AgentRunRecord,
    pub events: Vec<AgentEventRecord>,
    pub error: Option<String>,
}

/// Appends every emitted event straight into the workspace.
struct WorkspaceSink<'a> {
    workspace: &'a mut Workspace,
    run: AgentRunRecord,
}

impl PlanningEventSink for WorkspaceSink<'_> {
    fn emit(&mut self, event_type: &str, message: &str, metadata: serde_json::Value) {
        records::append_event(self.workspace, &self.run, event_type, message, metadata);
    }
}

fn emit(
    workspace: &mut Workspace,
    run: &AgentRunRecord,
    event_type: &str,
    message: &str,
    metadata: serde_json::Value,
) {
    records::append_event(workspace, run, event_type, message, metadata);
}

/// Runs one planning attempt end to end. A failure marks the run failed, records
/// a `run_failed` event and leaves any previously saved plan untouched.
pub fn run_planning(
    workspace: &mut Workspace,
    root: &Path,
    project: ProjectRecord,
    task: TaskRequest,
    limits: &ContextLimits,
    catalog: &ModelCatalog,
    registry: &ProviderRegistry,
) -> PlanningOutcome {
    // A provisional run so a failure before routing is still recorded.
    let mut run = records::start_run(
        workspace,
        &project.id,
        &task.id,
        AgentRole::Planner,
        Some(crate::classify::ModelTier::Balanced),
        "",
        "",
        None,
        records::RunOwnership::default(),
    );

    emit(
        workspace,
        &run,
        "run_created",
        "Planner run created",
        serde_json::json!({ "role": "planner", "taskId": task.id }),
    );
    records::set_run_status(workspace, &run.id, RunStatus::Running);
    run.status = RunStatus::Running;

    if let Err(problems) = catalog.validate() {
        return fail(
            workspace,
            run,
            &format!("The model catalog is invalid: {}", problems.join(" ")),
        );
    }

    emit(
        workspace,
        &run,
        "context_started",
        "Reading read-only project context",
        serde_json::json!({ "projectId": project.id }),
    );

    let project_context = context::build(root, &task.prompt, limits);
    emit(
        workspace,
        &run,
        "context_completed",
        "Project context prepared",
        serde_json::json!({
            "entriesScanned": project_context.total_entries_scanned,
            "candidateFiles": project_context.relevant_files.len(),
            "excerptCharacters": project_context.total_context_chars,
            "limitReached": project_context.context_limit_reached,
        }),
    );

    let classification = classify::classify(&task.prompt, &project_context);
    emit(
        workspace,
        &run,
        "classification_completed",
        &format!("Task classified as {:?}", classification.complexity),
        serde_json::json!({
            "confidence": classification.confidence,
            "estimatedAffectedFiles": classification.estimated_affected_files,
            "sensitive": classification.touches_sensitive_area,
        }),
    );

    let decision = classify::route(&classification, &task.prompt, &project_context, catalog);
    if decision.selected_model_id.is_empty() {
        let reason = decision
            .reasons
            .last()
            .cloned()
            .unwrap_or_else(|| "No routable model was available.".to_string());
        return fail(workspace, run, &reason);
    }

    // Routing chose the model, so record it on the run before the provider call.
    if let Some(index) = workspace
        .agent_runs
        .iter()
        .position(|candidate| candidate.id == run.id)
    {
        let stored = &mut workspace.agent_runs[index];
        stored.selected_model_tier = Some(decision.selected_tier);
        stored.provider_id = decision.selected_provider_id.clone();
        stored.model_id = decision.selected_model_id.clone();
        run = stored.clone();
    }

    emit(
        workspace,
        &run,
        "model_selected",
        &format!("Model selected: {}", decision.selected_model_id),
        serde_json::json!({
            "tier": decision.selected_tier,
            "providerId": decision.selected_provider_id,
            "modelId": decision.selected_model_id,
            "fallbackModelId": decision.fallback_model_id,
        }),
    );

    // Belt and braces: the decision could have been built against a different
    // catalog, so the provider and model are re-checked before anything runs.
    if let Err(error) =
        catalog.ensure_routable(&decision.selected_provider_id, &decision.selected_model_id)
    {
        return fail(workspace, run, &error.message());
    }

    let request = PlanningRequest {
        task: task.clone(),
        project: project.clone(),
        project_context: project_context.clone(),
        classification: classification.clone(),
        model_decision: decision.clone(),
        context_limits: limits.clone(),
        requested_provider_id: decision.selected_provider_id.clone(),
        requested_model_id: decision.selected_model_id.clone(),
        correlation_id: run.id.clone(),
    };

    let provider = match registry.resolve(&decision.selected_provider_id) {
        Ok(provider) => provider,
        Err(error) => return fail(workspace, run, &error.message()),
    };

    let response = {
        let mut sink = WorkspaceSink {
            workspace,
            run: run.clone(),
        };
        provider.create_plan(&request, &mut sink)
    };

    let response = match response {
        Ok(response) => response,
        Err(error) => return fail(workspace, run, &error.message()),
    };

    emit(
        workspace,
        &run,
        "provider_completed",
        "Planning provider completed",
        serde_json::json!({
            "providerId": response.provider_id,
            "modelId": response.model_id,
            "finishReason": response.finish_reason,
            "inputTokenEstimate": response.input_token_estimate,
            "outputTokenEstimate": response.output_token_estimate,
            "estimatedCostUsd": response.estimated_cost_usd,
        }),
    );

    records::record_plan(
        workspace,
        &task.id,
        Some(run.id.clone()),
        project_context.clone(),
        classification.clone(),
        decision.clone(),
        response.plan.clone(),
    );
    emit(
        workspace,
        &run,
        "plan_saved",
        "Plan saved to the local workspace",
        serde_json::json!({ "planId": response.plan.id }),
    );

    records::complete_run(workspace, &run.id, response.estimated_cost_usd);
    emit(
        workspace,
        &run,
        "run_completed",
        "Planning completed",
        serde_json::json!({ "status": "completed" }),
    );

    let run = current_run(workspace, &run.id);
    let events = records::events_for_run(workspace, &run.id);

    PlanningOutcome {
        result: Some(PlanResult {
            task_request: task,
            context: project_context,
            classification,
            decision,
            plan: response.plan,
        }),
        run,
        events,
        error: None,
    }
}

fn current_run(workspace: &Workspace, run_id: &str) -> AgentRunRecord {
    workspace
        .agent_runs
        .iter()
        .find(|run| run.id == run_id)
        .cloned()
        .expect("the run was just written")
}

fn fail(workspace: &mut Workspace, run: AgentRunRecord, reason: &str) -> PlanningOutcome {
    records::fail_run(workspace, &run.id, reason);
    emit(
        workspace,
        &run,
        "run_failed",
        reason,
        serde_json::json!({ "status": "failed" }),
    );

    let run = current_run(workspace, &run.id);
    let events = records::events_for_run(workspace, &run.id);

    PlanningOutcome {
        result: None,
        run,
        events,
        error: Some(reason.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::PROVIDER_MOCK;
    use crate::records::Workspace;
    use crate::task::TaskStatus;
    use crate::testutil::TempDir;
    use std::fs;

    fn project_dir() -> TempDir {
        let tmp = TempDir::new("planner");
        fs::create_dir_all(tmp.path().join("src")).unwrap();
        fs::write(
            tmp.path().join("src").join("Settings.tsx"),
            "export function SettingsPanel() {}\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join("package.json"),
            r#"{"scripts":{"build":"vite build"}}"#,
        )
        .unwrap();
        tmp
    }

    fn seed(workspace: &mut Workspace, path: &str) -> (ProjectRecord, TaskRequest) {
        let project_id = records::touch_project(
            workspace,
            path,
            "planner-project",
            Some(records::ProjectDetection {
                languages: Vec::new(),
                frameworks: Vec::new(),
                is_git_repository: false,
                detection_warnings: Vec::new(),
                folder_accessible: true,
            }),
        );
        let task = records::upsert_task(
            workspace,
            path,
            "planner-project",
            "add a settings panel".to_string(),
            TaskStatus::Planned,
        );
        let project = workspace
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .cloned()
            .unwrap();
        (project, task)
    }

    fn plan_once(workspace: &mut Workspace, root: &Path) -> PlanningOutcome {
        let path = root.to_string_lossy().into_owned();
        let (project, task) = seed(workspace, &path);
        run_planning(
            workspace,
            root,
            project,
            task,
            &ContextLimits::default(),
            &ModelCatalog::builtin(),
            &ProviderRegistry::builtin(),
        )
    }

    #[test]
    fn a_planner_run_completes_and_is_recorded() {
        let tmp = project_dir();
        let mut workspace = Workspace::default();

        let outcome = plan_once(&mut workspace, tmp.path());

        assert!(outcome.error.is_none());
        assert!(outcome.result.is_some());
        assert_eq!(outcome.run.status, RunStatus::Completed);
        assert_eq!(outcome.run.role, AgentRole::Planner);
        assert_eq!(outcome.run.parent_run_id, None);
        assert_eq!(outcome.run.provider_id, PROVIDER_MOCK);
        assert_eq!(outcome.run.estimated_cost_usd, 0.0);
        assert!(outcome.run.duration_ms.is_some());
        assert_eq!(workspace.agent_runs.len(), 1);
    }

    #[test]
    fn events_are_ordered_and_cover_the_lifecycle() {
        let tmp = project_dir();
        let mut workspace = Workspace::default();

        let outcome = plan_once(&mut workspace, tmp.path());
        let types: Vec<&str> = outcome
            .events
            .iter()
            .map(|event| event.event_type.as_str())
            .collect();

        for expected in [
            "run_created",
            "context_started",
            "context_completed",
            "classification_completed",
            "model_selected",
            "provider_started",
            "provider_completed",
            "plan_saved",
            "run_completed",
        ] {
            assert!(
                types.contains(&expected),
                "missing event {expected}: {types:?}"
            );
        }

        let sequences: Vec<u32> = outcome.events.iter().map(|event| event.sequence).collect();
        assert_eq!(sequences, (1..=sequences.len() as u32).collect::<Vec<_>>());
        assert!(outcome.events.iter().all(|event| event.created_at > 0));
        assert!(outcome
            .events
            .iter()
            .all(|event| event.project_id == outcome.run.project_id));
    }

    #[test]
    fn many_runs_are_allowed_for_one_task() {
        let tmp = project_dir();
        let mut workspace = Workspace::default();

        let first = plan_once(&mut workspace, tmp.path());
        let second = plan_once(&mut workspace, tmp.path());

        assert_ne!(first.run.id, second.run.id);
        assert_eq!(first.run.task_id, second.run.task_id);
        assert_eq!(workspace.agent_runs.len(), 2);
        assert_eq!(
            workspace
                .agent_runs
                .iter()
                .filter(|run| run.task_id == first.run.task_id)
                .count(),
            2
        );
        // Sequences restart inside each run.
        assert_eq!(second.events.first().unwrap().sequence, 1);
    }

    #[test]
    fn a_failed_run_stays_in_history_and_keeps_the_previous_plan() {
        let tmp = project_dir();
        let mut workspace = Workspace::default();
        let good = plan_once(&mut workspace, tmp.path());
        let saved_plan_id = good.result.unwrap().plan.id;

        // An empty registry cannot resolve the routed provider.
        let path = tmp.path().to_string_lossy().into_owned();
        let (project, task) = seed(&mut workspace, &path);
        let empty_catalog = ModelCatalog {
            providers: Vec::new(),
            models: Vec::new(),
        };
        let outcome = run_planning(
            &mut workspace,
            tmp.path(),
            project,
            task,
            &ContextLimits::default(),
            &empty_catalog,
            &ProviderRegistry::builtin(),
        );

        assert!(outcome.error.is_some());
        assert_eq!(outcome.run.status, RunStatus::Failed);
        assert!(outcome.run.error_summary.is_some());
        assert!(outcome
            .events
            .iter()
            .any(|event| event.event_type == "run_failed"));
        assert_eq!(workspace.agent_runs.len(), 2);
        assert_eq!(workspace.plans.len(), 1);
        assert_eq!(workspace.plans[0].plan.id, saved_plan_id);
    }

    #[test]
    fn events_hold_no_reasoning_or_scratch_work() {
        let tmp = project_dir();
        let mut workspace = Workspace::default();

        let outcome = plan_once(&mut workspace, tmp.path());

        for event in &outcome.events {
            let serialized = serde_json::to_string(event).unwrap().to_lowercase();
            for forbidden in [
                "chainofthought",
                "chain_of_thought",
                "reasoning",
                "scratchpad",
                "thinking",
                "hidden",
            ] {
                assert!(
                    !serialized.contains(forbidden),
                    "event {} leaked `{forbidden}`",
                    event.event_type
                );
            }
        }
    }

    #[test]
    fn event_metadata_stays_bounded() {
        let tmp = project_dir();
        let mut workspace = Workspace::default();

        let outcome = plan_once(&mut workspace, tmp.path());

        for event in &outcome.events {
            let metadata = serde_json::to_string(&event.metadata).unwrap();
            assert!(
                metadata.len() <= 2_000,
                "event {} carried {} characters of metadata",
                event.event_type,
                metadata.len()
            );
        }
    }

    #[test]
    fn secrets_are_redacted_before_an_event_is_stored() {
        let tmp = project_dir();
        let mut workspace = Workspace::default();
        let path = tmp.path().to_string_lossy().into_owned();
        let (project, _) = seed(&mut workspace, &path);
        let run = records::start_run(
            &mut workspace,
            &project.id,
            "task-1",
            AgentRole::Planner,
            Some(crate::classify::ModelTier::Balanced),
            "mock",
            "mock-balanced",
            None,
            records::RunOwnership::default(),
        );

        records::append_event(
            &mut workspace,
            &run,
            "provider_completed",
            "provider replied with sk-proj-abcd1234efgh5678ijkl",
            serde_json::json!({ "authorization": "Bearer sk-abcd1234efgh5678ijklmn" }),
        );

        let stored = serde_json::to_string(&workspace.agent_events).unwrap();
        assert!(!stored.contains("sk-proj-abcd1234"));
        assert!(!stored.contains("sk-abcd1234efgh"));
        assert!(stored.contains("[redacted]"));
    }

    #[test]
    fn a_secret_never_reaches_workspace_storage() {
        let tmp = project_dir();
        let mut workspace = Workspace::default();
        let path = tmp.path().to_string_lossy().into_owned();
        let (project, _) = seed(&mut workspace, &path);

        // A key pushed through every string surface a run touches.
        let secret = "sk-proj-abcd1234efgh5678ijklmnop";
        let run = records::start_run(
            &mut workspace,
            &project.id,
            "task-secret",
            AgentRole::Planner,
            Some(crate::classify::ModelTier::Balanced),
            "mock",
            "mock-balanced",
            None,
            records::RunOwnership::default(),
        );
        records::append_event(
            &mut workspace,
            &run,
            "provider_completed",
            &format!("call used {secret}"),
            serde_json::json!({ "apiKey": secret, "note": format!("header Authorization: Bearer {secret}") }),
        );
        records::fail_run(&mut workspace, &run.id, &format!("rejected {secret}"));

        let serialized = serde_json::to_string(&workspace).unwrap();

        assert!(
            !serialized.contains(secret),
            "a secret reached workspace storage"
        );
        assert!(!serialized.contains("sk-proj-abcd"));
        assert!(serialized.contains("[redacted]"));
    }

    #[test]
    fn a_completed_run_and_its_events_survive_a_save_and_reload() {
        let tmp = project_dir();
        let store = TempDir::new("planner-store");
        let file = store.path().join("workspace.json");
        let mut workspace = Workspace::default();

        let outcome = plan_once(&mut workspace, tmp.path());
        records::save(&file, &workspace).unwrap();

        let reloaded = records::load(
            &file,
            records::LegacyFiles {
                task_state: Path::new("/does/not/exist.json"),
                recent_projects: Path::new("/does/not/exist.json"),
            },
        );

        assert_eq!(reloaded.agent_runs.len(), 1);
        assert_eq!(reloaded.agent_runs[0].id, outcome.run.id);
        assert_eq!(reloaded.agent_runs[0].status, RunStatus::Completed);
        assert_eq!(
            records::events_for_run(&reloaded, &outcome.run.id).len(),
            outcome.events.len()
        );
    }

    #[test]
    fn planning_never_writes_to_the_project() {
        let tmp = project_dir();
        let before = snapshot(tmp.path());
        let mut workspace = Workspace::default();

        let outcome = plan_once(&mut workspace, tmp.path());

        assert!(outcome.result.is_some());
        assert_eq!(before, snapshot(tmp.path()));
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
