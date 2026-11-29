//! What the conversation layer promises: nothing a user said is lost, nothing a
//! model thought is kept, and nothing that looks like a credential is written
//! down.

use super::*;

fn user(kind: ConversationMessageType, content: &str) -> ManagerConversationMessage {
    ManagerConversationMessage {
        id: format!("cms_{content:.8}"),
        conversation_id: "cnv_1".to_string(),
        request_id: Some("mgr_1".to_string()),
        author: MessageAuthor::User,
        message_type: kind,
        content: content.to_string(),
        created_at: 1,
        related_assignment_ids: Vec::new(),
        related_event_ids: Vec::new(),
        proposal_version: None,
    }
}

/* --- credentials --- */

#[test]
fn a_pasted_log_never_carries_a_credential_into_storage() {
    let pasted = "Error: request failed\n\
         Authorization: Bearer sk-ant-api03-AAAABBBBCCCCDDDDEEEEFFFF\n\
         GITHUB_TOKEN=ghp_AAAABBBBCCCCDDDDEEEEFFFFGGGGHHHH\n\
         at src/lib/api.ts:42";

    let (clean, redacted) = scrub_secrets(pasted);
    assert!(redacted, "the user is told this happened");
    assert!(!clean.contains("sk-ant-api03"));
    assert!(!clean.contains("ghp_AAAA"));
    // And the part of the log that is actually useful survives intact.
    assert!(clean.contains("Error: request failed"));
    assert!(clean.contains("at src/lib/api.ts:42"));
}

#[test]
fn ordinary_prose_is_left_exactly_as_written() {
    let text = "Make the Settings button more rounded and smooth the hover.";
    let (clean, redacted) = scrub_secrets(text);
    assert_eq!(clean, text);
    assert!(!redacted);

    // Words that merely start like a token but are far too short to be one.
    let (clean, redacted) = scrub_secrets("sk-1 is not a key");
    assert_eq!(clean, "sk-1 is not a key");
    assert!(!redacted);
}

#[test]
fn a_private_key_block_is_refused_line_by_line() {
    let (clean, redacted) = scrub_secrets("-----BEGIN RSA PRIVATE KEY-----\nMIIEow==\n");
    assert!(redacted);
    assert!(!clean.contains("BEGIN RSA"));
}

/* --- reading a message --- */

#[test]
fn the_first_message_of_a_conversation_opens_a_request() {
    let intent = read_message("Make the Settings button more rounded.", false, false);
    assert_eq!(intent.kind, FollowUpKind::NewRequest);
    assert_eq!(intent.message_type, ConversationMessageType::UserRequest);
    assert!(!intent.expands_scope);
}

#[test]
fn a_follow_up_revises_rather_than_starting_again() {
    let intent = read_message("Also make the hover animation smoother.", true, false);
    assert_eq!(intent.kind, FollowUpKind::Revision);
    assert_eq!(intent.message_type, ConversationMessageType::UserFollowUp);
    assert!(!intent.expands_scope, "the same component is not new scope");
}

#[test]
fn a_pasted_error_is_read_as_an_error_report() {
    for text in [
        "The hover animation now flickers.",
        "That did not fix it.",
        "TypeError: undefined is not a function",
        "The previous fix broke the hover animation.",
    ] {
        let intent = read_message(text, true, true);
        assert_eq!(
            intent.kind,
            FollowUpKind::ErrorReport,
            "{text} should read as an error"
        );
        assert_eq!(intent.message_type, ConversationMessageType::ErrorReport);
    }
}

#[test]
fn a_constraint_is_kept_in_the_users_own_terms() {
    let intent = read_message("Do not touch src-tauri/src/session.rs", true, false);
    assert_eq!(intent.protected_paths, vec!["src-tauri/src/session.rs"]);
    assert!(intent
        .constraints
        .iter()
        .any(|entry| entry.contains("src-tauri/src/session.rs")));
}

#[test]
fn asking_for_fewer_agents_lowers_the_ceiling() {
    assert_eq!(
        read_message("Use fewer agents please.", true, false).maximum_agents,
        Some(2)
    );
    assert_eq!(
        read_message("Just one agent for this.", true, false).maximum_agents,
        Some(1)
    );
}

#[test]
fn naming_a_runtime_pins_it_rather_than_being_ignored() {
    let intent = read_message("Use Codex for the backend.", true, false);
    assert_eq!(intent.preferred_runtime_ids, vec!["codex-cli"]);
}

#[test]
fn new_scope_is_recognised_so_it_can_ask_again() {
    let intent = read_message("Also add authentication and a settings page.", true, true);
    assert!(
        intent.expands_scope,
        "adding authentication is not a bounded correction"
    );
}

/* --- autonomy --- */

#[test]
fn manual_mode_sends_nothing_on_its_own() {
    assert!(!AutonomyMode::Manual.may_dispatch_approved_work());
    assert!(!AutonomyMode::Manual.may_dispatch_correction());
}

#[test]
fn guided_is_the_default_and_sends_only_inside_an_approved_plan() {
    assert_eq!(AutonomyMode::default(), AutonomyMode::Guided);
    assert!(AutonomyMode::Guided.may_dispatch_approved_work());
    assert!(AutonomyMode::Guided.may_dispatch_correction());
    assert!(AutonomyMode::AutonomousWithinScope.may_dispatch_approved_work());
}

/* --- summarisation --- */

#[test]
fn a_constraint_survives_falling_out_of_the_window() {
    let mut messages: Vec<ManagerConversationMessage> = (0..RECENT_MESSAGE_WINDOW + 6)
        .map(|index| {
            user(
                ConversationMessageType::UserFollowUp,
                &format!("turn {index}"),
            )
        })
        .collect();
    messages[0] = user(ConversationMessageType::ErrorReport, "The build fails.");

    let memory = summarize(
        &ConversationMemory::default(),
        &messages,
        "Round the Settings button",
        &["Do not change src-tauri/src/session.rs.".to_string()],
        &["mgr_1_t0".to_string()],
    );

    assert_eq!(memory.current_goal, "Round the Settings button");
    assert!(memory
        .active_constraints
        .contains(&"Do not change src-tauri/src/session.rs.".to_string()));
    assert!(memory
        .unresolved_errors
        .contains(&"The build fails.".to_string()));
    assert_eq!(memory.active_assignments, vec!["mgr_1_t0".to_string()]);
}

#[test]
fn summarising_twice_never_loses_what_the_first_pass_learned() {
    let first = summarize(
        &ConversationMemory::default(),
        &[],
        "Goal one",
        &["Never touch the session code.".to_string()],
        &[],
    );
    let second = summarize(&first, &[], "Goal two", &[], &[]);

    assert_eq!(second.current_goal, "Goal two");
    assert!(
        second
            .active_constraints
            .contains(&"Never touch the session code.".to_string()),
        "a constraint is only ever removed by the user"
    );
}

#[test]
fn only_the_window_is_replayed_but_nothing_is_deleted() {
    let messages: Vec<ManagerConversationMessage> = (0..RECENT_MESSAGE_WINDOW + 10)
        .map(|index| {
            user(
                ConversationMessageType::UserFollowUp,
                &format!("turn {index}"),
            )
        })
        .collect();
    let recent = recent_messages(&messages);
    assert_eq!(recent.len(), RECENT_MESSAGE_WINDOW);
    assert_eq!(recent.last().unwrap().content, "turn 33");
    assert_eq!(
        messages.len(),
        RECENT_MESSAGE_WINDOW + 10,
        "nothing dropped"
    );
}

#[test]
fn structured_memory_is_bounded_rather_than_a_second_transcript() {
    let messages: Vec<ManagerConversationMessage> = (0..RECENT_MESSAGE_WINDOW + 40)
        .map(|index| {
            user(
                ConversationMessageType::ErrorReport,
                &format!("failure number {index}"),
            )
        })
        .collect();
    let memory = summarize(&ConversationMemory::default(), &messages, "g", &[], &[]);
    assert!(memory.unresolved_errors.len() <= 12);
}

/* --- shape --- */

#[test]
fn no_message_field_could_ever_hold_reasoning() {
    let record = message(
        "cnv_1",
        Some("mgr_1"),
        MessageAuthor::Manager,
        ConversationMessageType::ManagerSummary,
        "One frontend agent is enough here.",
        0,
    );
    let json = serde_json::to_value(&record).expect("serialises");
    let object = json.as_object().expect("an object");

    // Exactly the fields the milestone named, and no scratchpad among them.
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "author",
            "content",
            "conversationId",
            "createdAt",
            "id",
            "messageType",
            "proposalVersion",
            "relatedAssignmentIds",
            "relatedEventIds",
            "requestId",
        ]
    );
}

#[test]
fn a_new_conversation_defaults_to_guided_and_owns_its_workspace() {
    let conversation = new_conversation("wsc_1", "prj_1");
    assert_eq!(conversation.autonomy_mode, AutonomyMode::Guided);
    assert_eq!(conversation.workspace_configuration_id, "wsc_1");
    assert_eq!(conversation.project_id, "prj_1");
    assert_eq!(conversation.active_request_id, None);
    assert_eq!(conversation.status, ConversationStatus::Idle);
}

#[test]
fn one_workspace_can_only_ever_have_one_conversation() {
    // Two callers that both find nothing and both create must create the same
    // one. A generated id made that race produce two, and the screen then read
    // whichever it happened to find first.
    assert_eq!(
        new_conversation("wsc_1", "prj_1").id,
        new_conversation("wsc_1", "prj_1").id
    );
    assert_ne!(
        new_conversation("wsc_1", "prj_1").id,
        new_conversation("wsc_2", "prj_1").id
    );
    assert_eq!(conversation_id("wsc_1"), "cnv_wsc_1");
}

/* --- migration --- */

#[test]
fn a_workspace_written_before_the_conversation_existed_still_loads() {
    // Exactly what version 6 wrote: every Manager table, and no conversation.
    let older = serde_json::json!({
        "version": 6,
        "importedLegacyTaskState": true,
        "importedLegacyProjects": true,
        "projects": [],
        "tasks": [],
        "plans": [],
        "agentRuns": [],
        "agentEvents": [],
        "evidence": [],
        "reviewResults": [],
        "workspaceConfigurations": [],
        "managerRequests": [],
        "managerTaskGraphs": [],
        "managerDispatches": [],
        "managerEvents": [],
        "managerBrainSessions": [],
        "managerContextMetadata": [],
        "managerProposalVersions": [],
        "managerBrainEvents": [],
        "managerAnswers": []
    });

    let workspace: crate::records::Workspace =
        serde_json::from_value(older).expect("an older workspace still parses");
    assert!(workspace.manager_conversations.is_empty());
    assert!(workspace.manager_conversation_messages.is_empty());
}

#[test]
fn a_conversation_survives_a_round_trip_through_storage() {
    let mut opened = new_conversation("wsc_1", "prj_1");
    opened.active_constraints = vec!["Do not change src-tauri/src/session.rs.".to_string()];
    opened.autonomy_mode = AutonomyMode::AutonomousWithinScope;
    opened.active_request_id = Some("mgr_1".to_string());

    let json = serde_json::to_string(&opened).expect("serialises");
    let read: ManagerConversation = serde_json::from_str(&json).expect("reads back");
    assert_eq!(read, opened);
    // Which is what makes switching workspace and coming back safe.
    assert_eq!(read.workspace_configuration_id, "wsc_1");
}

/* --- one client, public model metadata, no model inference ---
 *
 * The provider platform gives FlagForge AI one outbound client: a locked-down
 * `reqwest` used for OAuth, MCP, account/billing lookups, and the unauthenticated
 * public model-name catalog. The catalog request carries no prompt, account
 * data, or credential. Model inference remains the agent CLI's job. The guard
 * below pins the other half — reqwest stays the *only* client and no model SDK
 * shares the graph.
 */

/// Asks the build graph, not the manifest text.
///
/// Grepping `Cargo.toml` only answers "did someone write this crate's name in
/// our direct dependencies". A client arriving transitively — through a Tauri
/// feature flag, a plugin, or any dependency bump — would link into the binary
/// with that check still green. `cargo tree -i` answers the question the test's
/// name asks: is this crate anywhere in what we build?
///
/// Deliberately *not* `--target all`: the promise is about the binary this
/// build produces, and a lock entry that only resolves for another platform is
/// never compiled into it.
#[test]
fn proofstack_ships_no_model_inference_client() {
    // The one intentional client is declared directly, default-features off,
    // on rustls — pinned by manifest so a feature-flag bump cannot quietly
    // widen it. (`hyper` and `http` sit underneath it as its transport, so
    // they are expected in the graph and are not banned below.)
    let manifest = include_str!("../../Cargo.toml");
    assert!(
        manifest.contains("reqwest = { version = \"0.12\", default-features = false"),
        "reqwest must stay the single, default-features-off HTTP client"
    );
    assert!(
        manifest.contains("rustls-tls"),
        "reqwest must use rustls, not the platform TLS stacks"
    );

    for client in [
        "ureq",
        "isahc",
        "curl",
        "surf",
        "awc",
        "async-openai",
        "anthropic",
        "openai",
    ] {
        let output = std::process::Command::new(env!("CARGO"))
            .args(["tree", "--quiet", "--invert", client])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("cargo tree could not be run to check the build graph");
        let stderr = String::from_utf8_lossy(&output.stderr);
        // Not in `Cargo.lock` at all, so cargo cannot even resolve the name.
        // That is the strongest form of absent, and it is what most of this
        // list is; cargo reports it as an error, not as an empty tree.
        if stderr.contains("did not match any packages") {
            continue;
        }
        // A guard that passes when its own tool failed is the bug it exists to
        // prevent, so any other failure is a failed test.
        assert!(
            output.status.success(),
            "cargo tree could not answer for `{client}`: {stderr}"
        );
        // Not in the graph prints nothing; in the graph prints who pulls it in.
        let graph = String::from_utf8_lossy(&output.stdout);
        assert!(
            graph.trim().is_empty(),
            "`{client}` is in FlagForge AI's build graph, which would give it a second way to call a model API:\n{graph}"
        );
    }

    // The one other network-capable crate stays built without transports.
    assert!(manifest.contains("git2"));
    // The remote relay transport is a separately authenticated WSS path; it
    // does not provide a model-provider transport to the conversation layer.
    assert!(manifest.contains("tokio-tungstenite"));
}

#[test]
fn no_module_names_a_model_endpoint() {
    // Every file that could plausibly reach a network.
    for source in [
        include_str!("../conversation.rs"),
        include_str!("../brain.rs"),
        include_str!("../models.rs"),
        include_str!("../agent_models.rs"),
        include_str!("../manager.rs"),
        include_str!("../session.rs"),
        include_str!("../runtime.rs"),
    ] {
        for banned in ["api.anthropic.com", "api.openai.com", "https://api."] {
            assert!(
                !source.contains(banned),
                "a source file named `{banned}`, which this milestone must not introduce"
            );
        }
    }
}

#[test]
fn the_conversational_manager_never_asks_for_a_key() {
    // `session.rs` names credential variables only to keep them out of a child
    // process, and `conversation.rs` only to strip them out of a pasted log;
    // both own that boundary with a test of their own. Nothing that builds a
    // launch or a prompt may name one at all.
    for source in [
        include_str!("../brain.rs"),
        include_str!("../models.rs"),
        include_str!("../manager.rs"),
    ] {
        for banned in [
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "CLAUDE_API_KEY",
            "api_key",
            "apiKey",
        ] {
            assert!(
                !source.contains(banned),
                "`{banned}` has no place in the Manager: it uses the signed-in CLI"
            );
        }
    }

    // And the one place a key name does appear is the scrubber, which removes
    // the value rather than asking for one.
    let (clean, redacted) = scrub_secrets("api_key = abcdefghijklmnop");
    assert!(redacted);
    assert!(!clean.contains("abcdefghijklmnop"));
}

/* --- asking about work in flight --- */

#[test]
fn a_question_about_running_work_is_read_as_a_question_not_a_new_request() {
    assert_eq!(
        read_status_query("What is happening?"),
        Some(StatusQuery::WhatIsHappening)
    );
    assert_eq!(
        read_status_query("Show me Agent 2."),
        Some(StatusQuery::ShowAgent(2))
    );
    assert_eq!(
        read_status_query("Show me Agent 1."),
        Some(StatusQuery::ShowAgent(1))
    );
    assert_eq!(
        read_status_query("Why did you choose Codex?"),
        Some(StatusQuery::WhyThisRuntime)
    );
    assert_eq!(
        read_status_query("What prompt did you send?"),
        Some(StatusQuery::WhatPromptWasSent)
    );
    assert_eq!(
        read_status_query("Did the tests pass?"),
        Some(StatusQuery::DidChecksPass)
    );
    assert_eq!(
        read_status_query("How do I run it?"),
        Some(StatusQuery::HowDoIRunIt)
    );
}

#[test]
fn stop_all_agents_is_an_order_rather_than_a_new_plan() {
    assert_eq!(
        read_status_query("Stop all agents."),
        Some(StatusQuery::StopAllAgents)
    );
    assert_eq!(
        read_status_query("stop everything"),
        Some(StatusQuery::StopAllAgents)
    );
}

#[test]
fn retry_with_a_named_runtime_resolves_to_that_runtime() {
    assert_eq!(
        read_status_query("Retry with Claude."),
        Some(StatusQuery::RetryWith(
            crate::runtime::RUNTIME_CLAUDE_CODE.to_string()
        ))
    );
    assert_eq!(
        read_status_query("Retry with Codex"),
        Some(StatusQuery::RetryWith(
            crate::runtime::RUNTIME_CODEX_CLI.to_string()
        ))
    );
    // A retry that names nothing is not a runtime switch.
    assert_eq!(read_status_query("Retry"), None);
}

#[test]
fn an_ordinary_request_is_never_swallowed_as_a_status_question() {
    for request in [
        "Make the Settings button more rounded.",
        "Add a settings page and persist the selected theme after restart.",
        "The result still looks wrong.",
        "Add a test for the theme toggle.",
        "Build a login screen.",
    ] {
        assert_eq!(
            read_status_query(request),
            None,
            "`{request}` was answered instead of being built"
        );
    }
}

#[test]
fn an_error_report_is_still_an_error_report() {
    // This one must reach the correction path, not the status path.
    assert_eq!(
        read_status_query("The build failed with a type error."),
        None
    );
    let intent = read_message("The build failed with a type error.", true, true);
    assert_eq!(intent.kind, FollowUpKind::ErrorReport);
}
