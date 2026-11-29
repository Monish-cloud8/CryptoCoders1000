//! What refinement promises: the request is never the assignment, the files
//! match the task, and destructive wording never becomes a plan on its own.

use super::*;
use crate::classify::classify;
use crate::context::{FileTreeEntry, ProjectContext, RelevantFile};
use crate::git::GitContext;
use crate::limits::ContextLimits;

/* --- fixtures --- */

fn file(path: &str) -> RelevantFile {
    RelevantFile {
        relative_path: path.to_string(),
        reasons: vec!["named in the request".to_string()],
        relevance_score: 10,
        language: None,
        size_bytes: 1_000,
        content_preview: None,
        content_truncated: false,
        start_line: 0,
        end_line: 0,
        warnings: Vec::new(),
    }
}

fn context_with(files: &[&str], tree: &[&str]) -> ProjectContext {
    ProjectContext {
        project_path: "/projects/IntentAndroid".to_string(),
        project_name: "IntentAndroid".to_string(),
        languages: vec!["Kotlin".to_string()],
        frameworks: Vec::new(),
        git: GitContext {
            is_repository: true,
            current_branch: Some("main".to_string()),
            ..GitContext::default()
        },
        important_files: Vec::new(),
        limited_file_tree: tree
            .iter()
            .map(|path| FileTreeEntry {
                path: path.to_string(),
                name: path.rsplit('/').next().unwrap_or(path).to_string(),
                is_directory: false,
                depth: 1,
            })
            .collect(),
        tree_truncated: false,
        likely_build_commands: vec!["./gradlew assembleDebug".to_string()],
        likely_test_commands: vec!["./gradlew test".to_string()],
        relevant_files: files.iter().map(|path| file(path)).collect(),
        context_warnings: Vec::new(),
        total_entries_scanned: 200,
        is_large_project: false,
        relevance_confidence_low: false,
        total_context_chars: 4_000,
        context_limit_reached: false,
        limits: ContextLimits::default(),
    }
}

/// Exactly what the old Manager was handed for the Settings request: build
/// files at the top, because their names matched the word "settings".
fn android_compose_context() -> ProjectContext {
    context_with(
        &[
            "settings.gradle.kts",
            "app/build.gradle.kts",
            "gradle.properties",
            "app/src/main/AndroidManifest.xml",
            "app/src/main/java/com/intent/ui/SettingsScreen.kt",
            "app/src/main/java/com/intent/ui/theme/Theme.kt",
        ],
        &[
            "app/src/main/java/com/intent/ui/SettingsScreen.kt",
            "app/src/main/AndroidManifest.xml",
        ],
    )
}

fn android_xml_context() -> ProjectContext {
    context_with(
        &[
            "settings.gradle.kts",
            "app/src/main/res/layout/activity_settings.xml",
            "app/src/main/res/values/styles.xml",
            "app/src/main/java/com/intent/SettingsActivity.kt",
            ".idea/workspace.xml",
        ],
        &[
            "app/src/main/res/layout/activity_settings.xml",
            "app/src/main/AndroidManifest.xml",
        ],
    )
}

fn refine_for(text: &str, context: &ProjectContext) -> PromptRefinementResult {
    let classification = classify(text, context);
    refine(text, &classification, context, &[], "cnv_1", "mgr_1", &[])
}

/* --- classification --- */

#[test]
fn a_styling_request_is_read_as_styling_not_as_a_feature() {
    let context = android_compose_context();
    assert_eq!(
        refine_for("Make the Settings button more rounded.", &context).request_type,
        RequestType::VisualStyling
    );
}

#[test]
fn destructive_wording_outranks_everything_else_in_the_sentence() {
    let context = android_compose_context();
    // Also a feature request. The demolition is the part that needs a person.
    let result = refine_for(
        "Delete all the content in this app and make this app a habit tracker app.",
        &context,
    );
    assert_eq!(result.request_type, RequestType::DestructiveRewrite);
    assert!(result.destructive_risk.destructive_language_detected);
}

#[test]
fn the_ordinary_kinds_of_request_are_told_apart() {
    let context = android_compose_context();
    for (text, expected) in [
        (
            "The app crashes with a NullPointerException on launch",
            RequestType::RuntimeError,
        ),
        (
            "The build fails with an unresolved reference",
            RequestType::BuildError,
        ),
        (
            "Add a screen that lists saved items",
            RequestType::FeatureAddition,
        ),
        (
            "Scrolling the list is janky and slow",
            RequestType::Performance,
        ),
        (
            "Write tests for the settings repository",
            RequestType::Testing,
        ),
        ("Review my changes on this branch", RequestType::Review),
    ] {
        assert_eq!(refine_for(text, &context).request_type, expected, "{text}");
    }
}

/* --- the subject --- */

#[test]
fn the_thing_the_request_is_about_is_named() {
    assert_eq!(
        subject_of("Make the Settings button more rounded."),
        Some("Settings button".to_string())
    );
    assert_eq!(
        subject_of("Round the corners on the button"),
        Some("button".to_string())
    );
    assert_eq!(subject_of("Speed up the sync job"), None);
}

/* --- refinement --- */

#[test]
fn the_refined_objective_is_not_the_request_wearing_a_hat() {
    let context = android_compose_context();
    let raw = "Make the Settings button more rounded.";
    let result = refine_for(raw, &context);

    assert!(
        !is_raw_repetition(raw, &result.refined_objective),
        "the objective is still the request: {}",
        result.refined_objective
    );
    // And the raw request is kept, unaltered, beside it.
    assert_eq!(result.raw_user_request, raw);
    assert!(result.refined_objective.len() > raw.len() * 2);
}

#[test]
fn a_styling_objective_names_what_must_survive_the_change() {
    let result = refine_for(
        "Make the Settings button more rounded.",
        &android_compose_context(),
    );
    let objective = result.refined_objective.to_lowercase();
    assert!(objective.contains("corner radius"));
    for preserved in ["size", "label", "icon", "click behaviour", "accessibility"] {
        assert!(objective.contains(preserved), "objective drops {preserved}");
    }
}

#[test]
fn ordinary_details_are_inferred_and_product_decisions_are_not() {
    let result = refine_for(
        "Make the Settings button more rounded.",
        &android_compose_context(),
    );
    let inferred = result.inferred_requirements.join(" ").to_lowercase();
    assert!(inferred.contains("accessibility"));
    assert!(inferred.contains("click behaviour"));

    // Nothing here decides a product. Those are questions, not inferences.
    let everything = format!("{inferred} {}", result.refined_objective.to_lowercase());
    for invented in [
        "firebase",
        "room",
        "sqlite",
        "oauth",
        "subscription",
        "material you",
    ] {
        assert!(
            !everything.contains(invented),
            "a product decision was invented: {invented}"
        );
    }
}

#[test]
fn what_was_assumed_is_visible_rather_than_silent() {
    let result = refine_for(
        "Make the Settings button more rounded.",
        &android_compose_context(),
    );
    assert!(!result.assumptions.is_empty());
    assert!(result
        .assumptions
        .iter()
        .any(|entry| entry.to_lowercase().contains("presentation change only")));
}

#[test]
fn generic_criteria_survive_but_never_stand_alone() {
    let result = refine_for(
        "Make the Settings button more rounded.",
        &android_compose_context(),
    );
    let criteria = &result.suggested_acceptance_criteria;
    // The baseline is still there.
    assert!(criteria
        .iter()
        .any(|entry| entry.contains("still builds and its existing tests still pass")));
    // And so is something only this task could produce.
    assert!(criteria
        .iter()
        .any(|entry| entry.to_lowercase().contains("corner radius")));
    assert!(criteria.iter().any(|entry| {
        let lower = entry.to_lowercase();
        lower.contains("pressed") && lower.contains("disabled")
    }));
    assert!(criteria.len() >= 4);
}

#[test]
fn verification_says_something_a_person_could_actually_check() {
    let result = refine_for(
        "Make the Settings button more rounded.",
        &android_compose_context(),
    );
    let verification = result.suggested_verification.join(" ").to_lowercase();
    assert!(verification.contains("before and after"));
    assert!(verification.contains("dark mode"));
    assert!(result.suggested_verification.len() >= 2);
}

/* --- file selection --- */

#[test]
fn a_styling_request_never_selects_the_build_system() {
    let result = refine_for(
        "Make the Settings button more rounded.",
        &android_compose_context(),
    );
    for path in &result.files.selected_files {
        let lower = path.to_lowercase();
        for banned in ["gradle", "androidmanifest", "gradle.properties"] {
            assert!(
                !lower.contains(banned),
                "{path} is build configuration and this is a styling task"
            );
        }
    }
    // The ones that were dropped are named, with a reason.
    assert!(result
        .files
        .excluded_files
        .iter()
        .any(|path| path.contains("settings.gradle.kts")));
    assert!(result
        .files
        .selection_reasons
        .iter()
        .any(|reason| reason.contains("build configuration")));
    // And the real component survived the filter.
    assert!(result
        .files
        .selected_files
        .iter()
        .any(|path| path.contains("SettingsScreen.kt")));
}

#[test]
fn compose_and_xml_projects_get_different_search_terms() {
    let compose = refine_for(
        "Make the Settings button more rounded.",
        &android_compose_context(),
    );
    let terms = compose.files.search_terms.join(" ");
    assert!(terms.contains("@Composable"));
    assert!(terms.contains("RoundedCornerShape"));
    assert!(compose
        .files
        .likely_files
        .iter()
        .any(|folder| folder.contains("app/src/main/java")));

    let xml = refine_for(
        "Make the Settings button more rounded.",
        &android_xml_context(),
    );
    let terms = xml.files.search_terms.join(" ");
    assert!(terms.contains("cornerRadius"));
    assert!(xml
        .files
        .likely_files
        .iter()
        .any(|folder| folder.contains("res/layout")));
    assert!(xml
        .files
        .selected_files
        .iter()
        .any(|path| path.contains("res/layout") || path.contains("res/values")));
}

#[test]
fn ide_metadata_is_never_offered_to_an_agent() {
    let result = refine_for(
        "Make the Settings button more rounded.",
        &android_xml_context(),
    );
    assert!(!result
        .files
        .selected_files
        .iter()
        .any(|path| path.contains(".idea")));
}

#[test]
fn build_files_are_kept_when_the_task_is_actually_about_the_build() {
    let result = refine_for(
        "The build fails with an unresolved reference in the Gradle configuration",
        &android_compose_context(),
    );
    assert_eq!(result.request_type, RequestType::BuildError);
    assert!(
        result
            .files
            .selected_files
            .iter()
            .any(|path| path.contains("gradle")),
        "a build task needs the build files"
    );
}

#[test]
fn a_component_that_cannot_be_found_produces_bounded_search_rather_than_a_guess() {
    // Nothing but build files: correctly leaves the selection empty.
    let context = context_with(
        &["settings.gradle.kts", "gradle.properties"],
        &[
            "app/src/main/java/Main.kt",
            "app/src/main/AndroidManifest.xml",
        ],
    );
    let result = refine_for("Make the Settings button more rounded.", &context);

    assert!(result.files.selected_files.is_empty());
    assert!(result.files.requires_agent_discovery);
    assert!(
        !result.files.likely_files.is_empty(),
        "bounded, not unbounded"
    );
    assert!(!result.files.missing_context.is_empty());
    // Bounded means a folder, never the whole project.
    for folder in &result.files.likely_files {
        assert!(folder.starts_with("app/src/main"), "{folder} is too wide");
    }
    // And the scope offered to the agent is that folder, not a wrong file.
    assert!(result
        .working_scope()
        .iter()
        .all(|entry| entry.contains("app/src/main")));
}

#[test]
fn a_protected_path_is_excluded_whatever_the_task_wants() {
    let context = android_compose_context();
    let classification = classify("Make the Settings button more rounded.", &context);
    let result = refine(
        "Make the Settings button more rounded.",
        &classification,
        &context,
        &["app/src/main/java/com/intent/ui/theme".to_string()],
        "cnv_1",
        "mgr_1",
        &[],
    );
    assert!(!result
        .files
        .selected_files
        .iter()
        .any(|path| path.contains("theme/Theme.kt")));
    assert!(result
        .files
        .selection_reasons
        .iter()
        .any(|reason| reason.contains("you asked for this not to change")));
}

/* --- destructive requests --- */

#[test]
fn delete_everything_asks_before_it_plans() {
    let result = refine_for(
        "Delete all the content in this app and make this app a habit tracker app.",
        &android_compose_context(),
    );

    assert!(result.clarification_required, "this must block");
    assert!(result
        .clarification_questions
        .iter()
        .any(|question| question.blocking));
    assert_eq!(result.clarification_questions.len(), 2);
    assert_eq!(
        result.clarification_questions[0].question_type,
        QuestionType::SingleChoice
    );
    assert_eq!(
        result.clarification_questions[1].question_type,
        QuestionType::MultipleChoice
    );
}

#[test]
fn the_infrastructure_worth_keeping_is_named_rather_than_assumed_away() {
    let result = refine_for(
        "Delete everything and start over as a habit tracker",
        &android_compose_context(),
    );
    let keep = result
        .destructive_risk
        .preservation_candidates
        .join(" ")
        .to_lowercase();
    for expected in ["git history", "build configuration", "signing"] {
        assert!(keep.contains(expected), "does not offer to keep {expected}");
    }
    assert!(result.destructive_risk.explicit_confirmation_required);
    assert!(result
        .destructive_risk
        .safe_alternative
        .to_lowercase()
        .contains("replace only"));
}

#[test]
fn nothing_in_a_destructive_plan_tells_an_agent_to_reset_or_force_delete() {
    let result = refine_for(
        "Delete all the content in this app and make this app a habit tracker app.",
        &android_compose_context(),
    );
    let everything = format!(
        "{} {} {} {}",
        result.refined_objective,
        result.inferred_requirements.join(" "),
        result.suggested_verification.join(" "),
        result.suggested_acceptance_criteria.join(" ")
    )
    .to_lowercase();
    for banned in [
        "git reset",
        "rm -rf",
        "--force",
        "git clean",
        "delete the repository",
        "drop database",
    ] {
        assert!(!everything.contains(banned), "generated `{banned}`");
    }
    // What it does say is the opposite.
    assert!(result
        .inferred_requirements
        .iter()
        .any(|entry| entry.to_lowercase().contains("never run a reset")));
}

#[test]
fn an_unanswered_destructive_request_produces_no_dispatchable_objective() {
    let result = refine_for(
        "Delete all the content in this app and make this app a habit tracker app.",
        &android_compose_context(),
    );
    assert!(
        result.refined_objective.contains("Awaiting confirmation"),
        "an unanswered demolition must not read as an assignment"
    );
}

#[test]
fn answering_turns_the_demolition_into_a_real_assignment() {
    let context = android_compose_context();
    let classification = classify(
        "Delete all the content and make this a habit tracker",
        &context,
    );
    let mut answered = questions_for(
        RequestType::DestructiveRewrite,
        &assess_destructive("Delete all the content", &context),
        "cnv_1",
        "mgr_1",
    );
    answered[0].selected_option_ids = vec!["keep-structure".to_string()];
    answered[0].answered_at = Some(1);
    answered[1].selected_option_ids = vec![
        "create-edit".to_string(),
        "daily".to_string(),
        "streaks".to_string(),
    ];
    answered[1].answered_at = Some(2);

    let result = refine(
        "Delete all the content and make this a habit tracker",
        &classification,
        &context,
        &[],
        "cnv_1",
        "mgr_1",
        &answered,
    );

    assert!(!result.clarification_required);
    assert!(!result.refined_objective.contains("Awaiting"));
    assert!(result
        .refined_objective
        .contains("preserving the project infrastructure"));
    // What the user actually chose is in the objective, in their terms.
    assert!(result.refined_objective.contains("Streaks"));
    assert!(result
        .refined_objective
        .contains("Daily completion tracking"));
    assert_eq!(result.confirmed_requirements.len(), 2);
}

/* --- questions --- */

#[test]
fn a_simple_styling_request_is_not_interrogated() {
    let result = refine_for(
        "Make the Settings button more rounded.",
        &android_compose_context(),
    );
    assert!(result.clarification_questions.is_empty());
    assert!(!result.clarification_required);
}

#[test]
fn a_request_nobody_could_read_gets_one_open_question() {
    let context = android_compose_context();
    let result = refine_for("do the thing", &context);
    assert_eq!(result.request_type, RequestType::Unclear);
    assert_eq!(result.clarification_questions.len(), 1);
    assert_eq!(
        result.clarification_questions[0].question_type,
        QuestionType::FreeText
    );
    assert!(result.clarification_questions[0].blocking);
}

#[test]
fn a_design_direction_question_is_offered_but_never_forced() {
    let questions = questions_for(
        RequestType::FeatureRedesign,
        &DestructiveChangeAssessment::default(),
        "cnv_1",
        "mgr_1",
    );
    assert_eq!(questions.len(), 1);
    assert!(!questions[0].blocking, "a skippable question");
}

#[test]
fn asking_twice_cannot_produce_two_copies_of_one_question() {
    let context = android_compose_context();
    let destructive = assess_destructive("delete everything", &context);
    let first = questions_for(
        RequestType::DestructiveRewrite,
        &destructive,
        "cnv_1",
        "mgr_1",
    );
    let second = questions_for(
        RequestType::DestructiveRewrite,
        &destructive,
        "cnv_1",
        "mgr_1",
    );
    assert_eq!(
        first.iter().map(|q| q.id.clone()).collect::<Vec<_>>(),
        second.iter().map(|q| q.id.clone()).collect::<Vec<_>>()
    );
    // And an id names its own request, so it cannot resolve to another one.
    assert!(first[0].id.contains("mgr_1"));
}

#[test]
fn an_answer_reads_back_as_the_labels_the_user_chose() {
    let mut question = questions_for(
        RequestType::DestructiveRewrite,
        &assess_destructive("delete everything", &android_compose_context()),
        "cnv_1",
        "mgr_1",
    )
    .remove(1);

    assert_eq!(question.answer_text(), None, "unanswered has no text");
    question.selected_option_ids = vec!["streaks".to_string(), "daily".to_string()];
    question.custom_answer = Some("and a weekly view".to_string());
    question.answered_at = Some(1);

    let text = question.answer_text().expect("answered");
    assert!(text.contains("Streaks"));
    assert!(text.contains("Daily completion tracking"));
    assert!(text.contains("and a weekly view"));
}

/* --- the shape of what is stored --- */

#[test]
fn a_refinement_never_overwrites_what_the_user_typed() {
    let raw = "  Make the Settings button more rounded.  ";
    let context = android_compose_context();
    let classification = classify(raw, &context);
    let result = refine(raw, &classification, &context, &[], "cnv_1", "mgr_1", &[]);
    assert_eq!(result.raw_user_request, raw.trim());
    assert_ne!(result.raw_user_request, result.refined_objective);
}

#[test]
fn nothing_a_question_stores_can_hold_reasoning() {
    let question = questions_for(
        RequestType::DestructiveRewrite,
        &assess_destructive("delete everything", &android_compose_context()),
        "cnv_1",
        "mgr_1",
    )
    .remove(0);
    let json = serde_json::to_value(&question).expect("serialises");
    let mut keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "allowCustomAnswer",
            "answeredAt",
            "blocking",
            "conversationId",
            "createdAt",
            "customAnswer",
            "description",
            "id",
            "options",
            "question",
            "requestId",
            "selectedOptionIds",
            "type",
        ]
    );
}

#[test]
fn a_repetition_is_recognised_however_it_is_punctuated() {
    // The bug itself: the objective was `request.user_request.trim()`.
    assert!(is_raw_repetition(
        "Make the Settings button more rounded.",
        "Make the Settings button more rounded."
    ));
    assert!(is_raw_repetition("fix the bug", "Fix the bug!"));
    // And a template wrapped around it is still it.
    assert!(is_raw_repetition(
        "fix the bug",
        "Implement this: fix the bug"
    ));
    assert!(!is_raw_repetition(
        "make the setting button more rounded",
        "Update the Settings button styling so it has a visibly larger corner radius while preserving its size, label, icon, click behaviour and accessibility semantics."
    ));
}

/* --- a trailing clause is not the job --- */

#[test]
fn a_trailing_test_clause_does_not_turn_a_change_into_test_work() {
    // The acceptance-test request. Reading it as a testing request handed the
    // builder "add or extend tests" as its whole objective, so the greeting
    // itself would never have been touched.
    let text = "Change the demo greeting so it ends with an exclamation mark, and update its test.";
    assert_eq!(
        leading_clause(&text.to_lowercase()),
        "change the demo greeting so it ends with an exclamation mark"
    );
    assert!(!tests_are_their_own_job(text));
}

#[test]
fn a_real_testing_request_is_still_testing_work() {
    for text in [
        "Add tests for the greeting helper.",
        "Write unit tests covering the formal greeting.",
    ] {
        assert!(
            tests_are_their_own_job(text),
            "`{text}` stopped being test work"
        );
    }
}

#[test]
fn asking_for_tests_alongside_a_feature_is_still_its_own_job() {
    let text =
        "Add an optional formal greeting mode and test both the normal and formal greetings.";
    assert!(tests_are_their_own_job(text));
    assert_eq!(
        leading_clause(&text.to_lowercase()),
        "add an optional formal greeting mode"
    );
}

#[test]
fn changing_something_that_already_exists_has_a_type_of_its_own() {
    // Without one, the commonest request there is fell through to Unclear and
    // stopped to ask a question about a perfectly clear sentence.
    let classification = TaskClassification {
        complexity: TaskComplexity::Medium,
        confidence: 0.6,
        reasons: Vec::new(),
        estimated_affected_files: 4,
        sensitive_areas: Vec::new(),
        touches_sensitive_area: false,
    };
    for text in [
        "Change the demo greeting so it ends with an exclamation mark, and update its test.",
        "Update the greeting helper to take a title.",
        "Rename the greeting function to welcome.",
    ] {
        assert_eq!(
            classify_request(text, &classification),
            RequestType::BehaviorChange,
            "`{text}` had nowhere to land"
        );
    }

    // And the specific types still win where they apply.
    assert_eq!(
        classify_request("Add a settings page.", &classification),
        RequestType::FeatureAddition
    );
}
