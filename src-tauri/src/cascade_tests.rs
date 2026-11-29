//! The squad cascade, driven end to end against the real parser and the real
//! message bus.
//!
//! A genuinely live squad needs the operator's own signed-in CLIs, a GUI window
//! and their API quota, so it cannot run here. What *can* run here is
//! everything between the CLI and the pane: this module replaces only the five
//! processes, feeding [`crate::swarm::parse_envelopes`] the kind of output a
//! real CLI produces — ANSI colour around the envelope, envelopes split across
//! poll boundaries the way a PTY delivers them, surrounding prose, the
//! occasional malformed block — and then running the same
//! [`crate::swarm::make_message`] and the same per-recipient delivery rules
//! `advance_swarm_blocking` runs.
//!
//! Nothing in [`Squad`] re-implements a rule. The parse half mirrors
//! `lib.rs`'s poll loop (cursor advanced by `parsed.consumed`, sender is the
//! agent whose pane produced the text) and the delivery half mirrors its
//! delivery loop (`undelivered_recipients` → `ready_for_delivery` → settled →
//! type the block → record the recipient). What is *simulated* is the pane:
//! `captured` stands in for the session capture buffer and `settled` for
//! `output_settled`. Everything a test asserts about routing, priority,
//! duplication or loss is therefore a statement about shipped code.
//!
//! The briefings are the real ones too — `preamble::render` against the real
//! records — so a test here is also a test of the wording in
//! `templates/preambles/`.

use crate::manager::ManagerRole;
use crate::preamble::{self, PreambleContext};
use crate::store::now_millis;
use crate::swarm::{
    assign_handles, board_slug, make_message, parse_envelopes, read_outbox, ready_for_delivery,
    undelivered_recipients, AgentMessage, AgentMessageType, MessageEnvelope, MessagePriority,
    SwarmAgentRecord, SwarmAgentStatus, SwarmContextItem, SwarmTaskRecord, OUTBOX_DIR,
};
use crate::testutil::TempDir;
use std::collections::BTreeMap;
use std::fs;

/// The mission the harness runs every squad against. Concrete enough that a
/// coordinator has something to decompose and a reviewer something to check.
const MISSION: &str = "Build a one-page marketing site in ./site: an index.html, a styles.css, and a README saying how to open it.";

/// The shipped squad, on the two CLIs FlagForge AI actually detects. Two runtimes
/// rather than one because delivery formats the block per runtime, and a squad
/// the operator mixed is the normal case rather than the exotic one.
const ROSTER: [(ManagerRole, &str); 5] = [
    (ManagerRole::Coordinator, "claude-code"),
    (ManagerRole::GeneralBuilder, "claude-code"),
    (ManagerRole::GeneralBuilder, "codex-cli"),
    (ManagerRole::Scout, "codex-cli"),
    (ManagerRole::Reviewer, "claude-code"),
];

/// What [`assign_handles`] produces from [`ROSTER`], spelled out so a test can
/// say what it expects rather than deriving it from the thing under test.
/// `handles_are_assigned_from_the_roster` is what keeps the two in step.
const HANDLES: [&str; 5] = [
    "coordinator-1",
    "builder-1",
    "builder-2",
    "scout-1",
    "reviewer-1",
];

/// One agent's pane, as far as the cascade can tell.
struct Pane {
    /// Everything the CLI has printed, exactly what `captured_output` returns.
    captured: String,
    /// Whether the pane has been quiet long enough for ProofSwarm to type into
    /// it — `output_settled(session, 900)` in the real loop. `false` is a pane
    /// mid-generation, and typing into one is the injection this must prevent.
    settled: bool,
    /// Every block ProofSwarm has typed into this pane, in order. The briefing
    /// is the first entry; every message after it is a delivery.
    typed: Vec<String>,
}

/// Five panes, the bus between them, and nothing else.
struct Squad {
    swarm_id: String,
    /// Held for the life of the squad: the boards are real directories and the
    /// board files tests write are real files.
    cwd: TempDir,
    boards_root: String,
    agents: Vec<SwarmAgentRecord>,
    panes: BTreeMap<String, Pane>,
    messages: Vec<AgentMessage>,
    /// Empty, always: a squad has no task graph. Passed to `make_message`
    /// anyway because that is what the run does.
    tasks: Vec<SwarmTaskRecord>,
    /// Every refusal, by sender handle. A refused message is silent in the
    /// product, so a test that does not look here cannot tell a delivered
    /// message from a lost one.
    refused: Vec<(String, String)>,
    malformed: usize,
    /// Names outbox files in the order they were written, which is the order
    /// `read_outbox` reads them in.
    outbox_seq: u32,
}

impl Squad {
    /// A launched squad: boards on disk, five panes up, every agent briefed.
    ///
    /// The briefing step is `advance_swarm_blocking`'s dispatch loop — a Ready
    /// agent with no `prompt_dispatched_at` whose pane has settled is typed its
    /// preamble once and moves to Working.
    fn launch(label: &str) -> Self {
        let cwd = TempDir::new(label);
        let root = cwd.path().to_string_lossy().to_string();
        let swarm_id = format!("swr_{}_squad", now_millis());
        let boards_root = format!(
            "{root}/.proofstack/swarm/{}/boards",
            board_slug("Demo Squad", &swarm_id)
        );
        let roles: Vec<ManagerRole> = ROSTER.iter().map(|(role, _)| *role).collect();
        let handles = assign_handles(&roles);

        let mut agents = Vec::new();
        let mut panes = BTreeMap::new();
        for (index, ((role, runtime_id), handle)) in ROSTER.iter().zip(&handles).enumerate() {
            let board_dir = format!("{boards_root}/{handle}");
            fs::create_dir_all(&board_dir).expect("a board directory could not be created");
            let id = format!("agt_{swarm_id}_{index}");
            panes.insert(
                id.clone(),
                Pane {
                    captured: String::new(),
                    settled: true,
                    typed: Vec::new(),
                },
            );
            agents.push(SwarmAgentRecord {
                id,
                swarm_id: swarm_id.clone(),
                task_id: String::new(),
                role: *role,
                handle: handle.clone(),
                board_dir,
                runtime_id: (*runtime_id).to_string(),
                model_id: None,
                terminal_configuration_id: format!("swt_{index}"),
                runtime_session_id: Some(format!("ses_{index}")),
                worktree_id: None,
                branch: None,
                prompt_version: preamble::PREAMBLE_VERSION,
                prompt_hash: String::new(),
                prompt_dispatched_at: None,
                status: SwarmAgentStatus::Ready,
                blocked_since: None,
                accumulated_blocked_ms: 0,
                last_activity_at: now_millis(),
                output_cursor: 0,
                pinned: false,
            });
        }

        let mut squad = Self {
            swarm_id,
            cwd,
            boards_root,
            agents,
            outbox_seq: 0,
            panes,
            messages: Vec::new(),
            tasks: Vec::new(),
            refused: Vec::new(),
            malformed: 0,
        };
        squad.brief();
        squad
    }

    /// `advance_swarm_blocking`'s preamble dispatch, verbatim in shape: build
    /// the briefing from the stored records alone and type it once.
    fn brief(&mut self) {
        for index in 0..self.agents.len() {
            let agent = self.agents[index].clone();
            if agent.status != SwarmAgentStatus::Ready || agent.prompt_dispatched_at.is_some() {
                continue;
            }
            if !self.panes[&agent.id].settled {
                continue;
            }
            let briefing = self.briefing_for(&agent);
            self.panes
                .get_mut(&agent.id)
                .expect("a briefed agent has no pane")
                .typed
                .push(briefing);
            self.agents[index].prompt_dispatched_at = Some(now_millis());
            self.agents[index].status = SwarmAgentStatus::Working;
        }
    }

    /// The real preamble for one agent, from the real records.
    fn briefing_for(&self, agent: &SwarmAgentRecord) -> String {
        preamble::render(
            agent,
            &PreambleContext {
                mission: MISSION,
                cwd: &self.cwd.path().to_string_lossy(),
                boards_root: &self.boards_root,
                context_items: &[SwarmContextItem {
                    kind: "url".into(),
                    value: "https://example.test/brand".into(),
                }],
                roster: &self.agents,
            },
        )
    }

    fn agent(&self, handle: &str) -> &SwarmAgentRecord {
        self.agents
            .iter()
            .find(|agent| agent.handle == handle)
            .unwrap_or_else(|| panic!("{handle} is not on the roster"))
    }

    fn id_of(&self, handle: &str) -> String {
        self.agent(handle).id.clone()
    }

    fn handle_of(&self, id: &str) -> String {
        self.agents
            .iter()
            .find(|agent| agent.id == id)
            .map(|agent| agent.handle.clone())
            .unwrap_or_else(|| format!("<unknown {id}>"))
    }

    /// The briefing that was typed into a pane at launch.
    fn briefing(&self, handle: &str) -> &str {
        &self.panes[&self.id_of(handle)].typed[0]
    }

    /// Every block typed into a pane after its briefing.
    fn inbox(&self, handle: &str) -> &[String] {
        &self.panes[&self.id_of(handle)].typed[1..]
    }

    /// The CLI in this pane prints something. Raw: colour, prose, half a
    /// marker, whatever a real one would put on screen.
    fn prints(&mut self, handle: &str, output: &str) {
        let id = self.id_of(handle);
        self.panes
            .get_mut(&id)
            .expect("no such pane")
            .captured
            .push_str(output);
    }

    /// Whether ProofSwarm will type into a pane. `false` is mid-generation.
    fn set_settled(&mut self, handle: &str, settled: bool) {
        let id = self.id_of(handle);
        self.panes.get_mut(&id).expect("no such pane").settled = settled;
    }

    fn set_status(&mut self, handle: &str, status: SwarmAgentStatus) {
        let id = self.id_of(handle);
        for agent in self.agents.iter_mut().filter(|agent| agent.id == id) {
            agent.status = status;
        }
    }

    /// The parse half of `advance_swarm_blocking`: read what is new in every
    /// pane, hand each envelope to the bus attributed to that pane's agent, and
    /// advance the cursor by exactly what parsed.
    fn poll(&mut self) {
        for index in 0..self.agents.len() {
            let sender = self.agents[index].clone();
            // The pane is still read, because a completion report still comes
            // out of it and because the cursor accounting is real. Its parsed
            // *messages* are dropped exactly as `advance_swarm_blocking` drops
            // them: a screen is not a channel, and treating it as one is what
            // filled a real run's conversation with terminal chrome and
            // delivered not one envelope.
            let fresh: String = self.panes[&sender.id]
                .captured
                .chars()
                .skip(sender.output_cursor)
                .collect();
            if !fresh.is_empty() {
                let parsed = parse_envelopes(&fresh);
                self.agents[index].output_cursor += parsed.consumed;
                self.malformed += parsed.malformed;
            }

            let (envelopes, rejected) = read_outbox(&sender.board_dir);
            for reason in rejected {
                self.refused.push((sender.handle.clone(), reason));
            }
            for envelope in envelopes {
                let agents = self.agents.clone();
                let existing = self.messages.clone();
                match make_message(
                    &self.swarm_id,
                    Some(&sender),
                    false,
                    envelope,
                    &agents,
                    &self.tasks,
                    &existing,
                ) {
                    Ok(message) => self.messages.push(message),
                    Err(error) => self.refused.push((sender.handle.clone(), error)),
                }
            }
        }
    }

    /// Backdates everything in this agent's outbox past the settle window, so
    /// a file that does not parse is judged a mistake rather than a message
    /// still being written. A test cannot wait two real seconds for that.
    fn age_outbox(&self, handle: &str) {
        let dir = std::path::Path::new(&self.agent(handle).board_dir).join(OUTBOX_DIR);
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        for entry in fs::read_dir(&dir).expect("no outbox").flatten() {
            let file = fs::File::options()
                .write(true)
                .open(entry.path())
                .expect("an outbox file could not be reopened");
            file.set_modified(long_ago).expect("mtime could not be set");
        }
    }

    /// This agent sends a message: one JSON object, one file in its outbox.
    /// Exactly what the protocol tells it to do and what `read_outbox` reads.
    fn writes(&mut self, handle: &str, json: &str) {
        self.outbox_seq += 1;
        let dir = std::path::Path::new(&self.agent(handle).board_dir).join(OUTBOX_DIR);
        fs::create_dir_all(&dir).expect("an outbox could not be created");
        fs::write(dir.join(format!("{:04}.json", self.outbox_seq)), json)
            .expect("an outbox file could not be written");
    }

    /// The delivery half: every queued message, every recipient that has not
    /// taken it yet, skipping any pane that cannot take it right now.
    ///
    /// Returns what was actually typed this pass, which is the thing that must
    /// never repeat and never fire into a busy pane.
    fn deliver(&mut self) -> Vec<(String, String)> {
        let queued: Vec<String> = self
            .messages
            .iter()
            .filter(|message| message.delivery_state == "queued")
            .map(|message| message.id.clone())
            .collect();
        let mut typed_into = Vec::new();
        for message_id in queued {
            let message = self
                .messages
                .iter()
                .find(|message| message.id == message_id)
                .cloned()
                .expect("a queued message disappeared");
            let pending: Vec<String> = undelivered_recipients(&message)
                .into_iter()
                .map(str::to_string)
                .collect();
            let mut newly_delivered = Vec::new();
            for recipient_id in pending {
                let Some(recipient) = self
                    .agents
                    .iter()
                    .find(|agent| agent.id == recipient_id)
                    .cloned()
                else {
                    continue;
                };
                if !ready_for_delivery(recipient.status) || !self.panes[&recipient_id].settled {
                    continue;
                }
                // The handle, so the recipient can reply to whoever sent this.
                let sender = message
                    .sender_agent_id
                    .as_deref()
                    .map(|id| self.handle_of(id))
                    .unwrap_or_else(|| "User".to_string());
                let block = format!(
                    "PROOFSWARM MESSAGE\nFrom: {sender}\nType: {:?}\nSubject: {}\n{}",
                    message.message_type, message.subject, message.content
                );
                self.panes
                    .get_mut(&recipient_id)
                    .expect("a recipient has no pane")
                    .typed
                    .push(block);
                typed_into.push((recipient.handle.clone(), message.subject.clone()));
                newly_delivered.push(recipient_id);
            }
            if let Some(stored) = self
                .messages
                .iter_mut()
                .find(|message| message.id == message_id)
            {
                stored.delivered_recipient_ids.extend(newly_delivered);
                if undelivered_recipients(stored).is_empty() {
                    stored.delivery_state = "delivered".to_string();
                }
            }
        }
        typed_into
    }

    /// One `advance_swarm`: read the panes, then type into them.
    fn tick(&mut self) -> Vec<(String, String)> {
        self.poll();
        self.deliver()
    }

    /// `send_swarm_message`, field for field.
    fn operator_says(&mut self, recipients: &[&str], content: &str) {
        let envelope = MessageEnvelope {
            recipient_agent_ids: recipients
                .iter()
                .map(|handle| (*handle).to_string())
                .collect(),
            message_type: AgentMessageType::CoordinatorDirective,
            subject: "Message from the user".to_string(),
            content: content.to_string(),
            related_task_ids: Vec::new(),
            related_criterion_ids: Vec::new(),
            priority: Some(MessagePriority::Normal),
            urgent: false,
            hop_count: 0,
        };
        let agents = self.agents.clone();
        let existing = self.messages.clone();
        match make_message(
            &self.swarm_id,
            None,
            true,
            envelope,
            &agents,
            &self.tasks,
            &existing,
        ) {
            Ok(message) => self.messages.push(message),
            Err(error) => self.refused.push(("user".to_string(), error)),
        }
    }

    /// Every message the bus accepted, as sender/recipients/type/priority.
    fn ledger(&self) -> Vec<(String, Vec<String>, AgentMessageType, MessagePriority)> {
        self.messages
            .iter()
            .map(|message| {
                let sender = message
                    .sender_agent_id
                    .as_deref()
                    .map(|id| self.handle_of(id))
                    .unwrap_or_else(|| "user".to_string());
                let recipients = message
                    .recipient_agent_ids
                    .iter()
                    .map(|id| self.handle_of(id))
                    .collect();
                (sender, recipients, message.message_type, message.priority)
            })
            .collect()
    }

    /// The ledger as something a person can read, for the evidence in
    /// `SWARM_BEHAVIOR.md`. Printed by the full-cascade test under
    /// `--nocapture`; nothing asserts against it.
    fn transcript(&self) -> String {
        let mut out = String::from(
            "  # from           to                        type                 pri     delivery   subject\n",
        );
        for (index, message) in self.messages.iter().enumerate() {
            let sender = message
                .sender_agent_id
                .as_deref()
                .map(|id| self.handle_of(id))
                .unwrap_or_else(|| "user".to_string());
            let to = message
                .recipient_agent_ids
                .iter()
                .map(|id| self.handle_of(id))
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&format!(
                "{:3} {sender:<14} {to:<25} {:<20} {:<7} {:<10} {}\n",
                index + 1,
                format!("{:?}", message.message_type),
                format!("{:?}", message.priority),
                message.delivery_state,
                message.subject,
            ));
        }
        out.push_str(&format!(
            "\n  {} accepted, {} refused, {} malformed envelopes seen\n",
            self.messages.len(),
            self.refused.len(),
            self.malformed
        ));
        for agent in &self.agents {
            out.push_str(&format!(
                "  {:<14} briefed once, {} message(s) delivered into its pane\n",
                agent.handle,
                self.panes[&agent.id].typed.len() - 1
            ));
        }
        out
    }
}

// --- What a CLI actually puts on screen ------------------------------------

/// The JSON line an agent prints between the markers, with exactly the fields
/// the briefing documents and no others.
fn envelope(
    recipients: &[&str],
    message_type: &str,
    subject: &str,
    content: &str,
    urgent: bool,
) -> String {
    let list = recipients
        .iter()
        .map(|handle| format!("\"{handle}\""))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"recipientAgentIds\":[{list}],\"messageType\":\"{message_type}\",\"subject\":\"{subject}\",\"content\":\"{content}\",\"urgent\":{urgent}}}"
    )
}

// --- The behaviours -------------------------------------------------------

#[test]
fn handles_are_assigned_from_the_roster_and_are_the_only_name_an_agent_has() {
    // Everything else in this module addresses panes by handle, so if these
    // ever stop matching the roster the rest of the file is testing fiction.
    let roles: Vec<ManagerRole> = ROSTER.iter().map(|(role, _)| *role).collect();
    assert_eq!(assign_handles(&roles), HANDLES);

    let squad = Squad::launch("handles");
    for handle in HANDLES {
        let agent = squad.agent(handle);
        // The internal id is generated at launch and told to nobody, which is
        // why the handle has to carry every address in the system.
        assert!(agent.id.starts_with("agt_"));
        assert!(!agent.id.contains(handle));
        assert!(agent.board_dir.ends_with(&format!("/{handle}")));
    }
}

#[test]
fn a_launched_squad_briefs_every_pane_with_something_it_can_act_on() {
    let squad = Squad::launch("brief");
    for handle in HANDLES {
        let briefing = squad.briefing(handle);
        assert_eq!(
            squad.panes[&squad.id_of(handle)].typed.len(),
            1,
            "{handle} was briefed more than once"
        );
        // Its own identity, the mission verbatim, and the protocol.
        assert!(briefing.contains(&format!("**{handle}**")), "{handle}");
        assert!(
            briefing.contains(MISSION),
            "{handle} was not told the mission"
        );
        // The protocol, and specifically the channel: an agent that is not told
        // where to write a message has no way to send one.
        assert!(
            briefing.contains(&format!("{}/outbox/", squad.agent(handle).board_dir)),
            "{handle} was not told where its outbox is"
        );
        assert!(
            briefing.contains("recipientAgentIds"),
            "{handle} has no protocol"
        );
        // Every teammate, by the handle that is the only name that addresses
        // them. A teammate missing from here cannot be reached at all.
        for teammate in HANDLES {
            assert!(
                briefing.contains(&format!("`{teammate}`")),
                "{handle} cannot name {teammate}"
            );
        }
        // Its own board, and the shared root it can read the others from.
        assert!(
            briefing.contains(&squad.agent(handle).board_dir),
            "{handle}"
        );
        assert!(briefing.contains(&squad.boards_root), "{handle}");
        // And the supporting context, said out loud as something to fetch,
        // because FlagForge AI's binary never fetches one.
        assert!(briefing.contains("https://example.test/brand"), "{handle}");
        assert!(briefing.contains("Fetch it yourself."), "{handle}");
    }

    // Role duties, not just role labels: the coordinator is told to hand work
    // out, the builders to wait for it, the scout to start without it, and the
    // reviewer that a builder's report is not addressed to it.
    assert!(squad
        .briefing("coordinator-1")
        .contains("One `assignment` message"));
    assert!(squad
        .briefing("builder-1")
        .contains("do not create or\n   edit a single file"));
    assert!(squad
        .briefing("scout-1")
        .contains("You do not need an assignment to begin"));
    assert!(squad
        .briefing("reviewer-1")
        .contains("You will not see a builder's completion report"));
}

/// Every JSON object inside a briefing's fenced code blocks — which is where
/// the worked examples live, and the only thing in a briefing a reader is meant
/// to copy.
fn fenced_examples(briefing: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = briefing;
    while let Some(at) = rest.find("```json") {
        rest = &rest[at + "```json".len()..];
        let Some(end) = rest.find("```") else { break };
        found.push(rest[..end].trim().to_string());
        rest = &rest[end..];
    }
    found
}

#[test]
fn every_worked_example_in_a_briefing_is_a_message_that_agent_may_send() {
    // A briefing that shows an agent a message the bus refuses teaches it to
    // fail, silently, in the one place nothing reports back. So the examples
    // are pulled out of the shipped templates and put through the real bus.
    //
    // The examples name a real teammate now. While the pane was the channel
    // they could not: the briefing is typed into the reader's own pane, the
    // pane echoes it, and an example naming `builder-1` was read straight back
    // as a message that agent had sent. Messages are files, so an example is
    // just text — and text a reader can copy without editing is a better
    // example than a placeholder.
    let squad = Squad::launch("examples");
    for handle in HANDLES {
        let sender = squad.agent(handle).clone();
        let examples = fenced_examples(squad.briefing(handle));
        assert!(!examples.is_empty(), "{handle} was shown no example");
        for example in examples {
            let envelope: MessageEnvelope =
                serde_json::from_str(&example).unwrap_or_else(|error| {
                    panic!("{handle} is shown unparseable JSON: {error}\n{example}")
                });
            let message = make_message(
                &squad.swarm_id,
                Some(&sender),
                false,
                envelope,
                &squad.agents,
                &squad.tasks,
                &[],
            )
            .unwrap_or_else(|error| {
                panic!("{handle} is shown an example the bus refuses: {error}\n{example}")
            });
            assert!(
                !message.recipient_agent_ids.contains(&sender.id),
                "{handle}'s example addresses itself"
            );
        }
    }

    // The coordinator is the only one shown an `assignment`, because it is the
    // only one allowed to send one.
    let assignments = |handle: &str| {
        fenced_examples(squad.briefing(handle))
            .iter()
            .filter_map(|example| serde_json::from_str::<MessageEnvelope>(example).ok())
            .filter(|example| example.message_type == AgentMessageType::Assignment)
            .count()
    };
    assert_eq!(assignments("coordinator-1"), 1);
    for handle in ["builder-1", "builder-2", "scout-1", "reviewer-1"] {
        assert_eq!(assignments(handle), 0, "{handle} is shown how to delegate");
    }
}

#[test]
fn every_handle_a_briefing_names_in_prose_is_one_that_resolves() {
    // The templates tell agents who to talk to by name — "report to
    // `coordinator-1`", "ask `reviewer-1`". A handle that is a typo, or that
    // belongs to a roster shape the squad does not have, is an instruction to
    // send a message the bus refuses whole and never explains. It has to fail
    // here rather than in a live run.
    let squad = Squad::launch("prose");
    for handle in HANDLES {
        let named = backticked_handles(squad.briefing(handle));
        // The roster alone puts five in every briefing, so an empty result
        // means the scan stopped working rather than that the prose is clean.
        assert!(named.len() >= HANDLES.len(), "{handle}: {named:?}");
        for name in named {
            assert!(
                HANDLES.contains(&name.as_str()),
                "{handle}'s briefing tells it to address `{name}`, which is not on the roster"
            );
        }
    }
}

/// Every `` `word-1` `` in a briefing: the shape a handle has, wherever the
/// templates use one.
fn backticked_handles(text: &str) -> Vec<String> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .filter(|token| {
            token.split_once('-').is_some_and(|(role, index)| {
                !role.is_empty()
                    && role.chars().all(|c| c.is_ascii_lowercase())
                    && !index.is_empty()
                    && index.chars().all(|c| c.is_ascii_digit())
            })
        })
        .map(str::to_string)
        .collect()
}

#[test]
fn a_task_id_the_coordinator_invented_never_costs_it_the_assignment() {
    // A squad has no task graph, so there is no id for a coordinator to
    // reference — but a model shown a JSON schema fills in every field it can
    // imagine. This used to refuse the whole assignment, silently, and only for
    // the one message the cascade depends on. The templates now list the fields
    // and say there are no others; this is what happens when an agent adds one
    // anyway.
    let mut squad = Squad::launch("invented-task");
    squad.writes(
        "coordinator-1",
        "{\"recipientAgentIds\":[\"builder-1\"],\"messageType\":\"assignment\",\"subject\":\"Task 1 - index.html\",\"content\":\"Create site/index.html.\",\"urgent\":false,\"relatedTaskIds\":[\"task-1\"],\"relatedCriterionIds\":[],\"hopCount\":0}",
    );
    squad.tick();

    assert!(squad.refused.is_empty(), "{:?}", squad.refused);
    assert_eq!(squad.messages.len(), 1);
    // Dropped rather than believed: nothing in a squad resolves one.
    assert!(squad.messages[0].related_task_ids.is_empty());
    assert_eq!(squad.inbox("builder-1").len(), 1);

    // And the briefing does not invite it in the first place.
    for handle in HANDLES {
        assert!(
            !squad.briefing(handle).contains("relatedTaskIds"),
            "{handle}"
        );
        assert!(squad
            .briefing(handle)
            .contains("Send these fields and no others"));
    }
}

#[test]
fn the_coordinator_assigns_by_handle_and_each_task_reaches_exactly_that_pane() {
    let mut squad = Squad::launch("assign");

    // One numbered assignment per teammate, each written to the outbox the way
    // the protocol tells the coordinator to write them.
    let plan = [
        ("builder-1", "Task 1 - the page skeleton", "Create ./site/index.html with a header, a features section and a footer."),
        ("builder-2", "Task 2 - the stylesheet", "Create ./site/styles.css and link it from index.html. Do not edit the markup beyond the link tag."),
        ("scout-1", "Task 3 - the brand facts", "Read the brand URL in the supporting context and write down the palette and the product name."),
        ("reviewer-1", "Task 4 - the review", "Stand by. I will hand you each task with the paths as it lands."),
    ];
    for (handle, subject, content) in plan {
        squad.writes(
            "coordinator-1",
            &envelope(&[handle], "assignment", subject, content, false),
        );
    }

    let typed = squad.tick();
    assert!(squad.refused.is_empty(), "{:?}", squad.refused);
    assert_eq!(squad.messages.len(), 4, "an assignment was lost");

    // Each one resolved to one internal id, and it is the right one.
    for (handle, subject, _) in plan {
        let message = squad
            .messages
            .iter()
            .find(|message| message.subject == subject)
            .unwrap_or_else(|| panic!("{subject} never reached the bus"));
        assert_eq!(message.message_type, AgentMessageType::Assignment);
        assert_eq!(
            message.recipient_agent_ids,
            vec![squad.id_of(handle)],
            "{subject} went to the wrong pane"
        );
        assert_eq!(
            message.sender_agent_id.as_deref(),
            Some(squad.id_of("coordinator-1").as_str())
        );
        // A squad has no task graph, so an id the coordinator might have
        // invented is dropped rather than costing it the assignment.
        assert!(message.related_task_ids.is_empty());
    }

    // Exactly one block into each teammate's pane, and none into its own.
    assert_eq!(typed.len(), 4);
    for (handle, subject, _) in plan {
        assert_eq!(squad.inbox(handle).len(), 1, "{handle}");
        assert!(squad.inbox(handle)[0].contains(subject));
        // Headed by the sender's handle, which is what makes a reply possible:
        // "From: Coordinator" names nothing the bus accepts as a recipient.
        assert!(squad.inbox(handle)[0].contains("From: coordinator-1"));
    }
    assert!(
        squad.inbox("coordinator-1").is_empty(),
        "the coordinator assigned itself"
    );
}

#[test]
fn a_scout_names_a_real_board_file_and_a_plan_changing_finding_arrives_urgent() {
    let mut squad = Squad::launch("scout");
    let board = format!("{}/findings.md", squad.agent("scout-1").board_dir);
    fs::write(&board, "# Brand facts\n\n- Palette: ink, bone, amber.\n").expect("board write");

    // The completion note, naming the board the way the briefing asks: short,
    // under the boards root, rather than the absolute path. See
    // `a_long_path_with_a_digit_in_it_is_redacted_out_of_a_squad_message` for
    // what happens to the absolute one.
    let named = "scout-1/findings.md";
    squad.writes(
        "scout-1",
        &envelope(
            &["coordinator-1"],
            "status_update",
            "Brand facts are on the board",
            &format!("Palette and product name confirmed. Full notes: {named}"),
            false,
        ),
    );
    squad.tick();

    // And the one that changes the plan.
    squad.writes(
        "scout-1",
        &envelope(
                &["coordinator-1"],
                "status_update",
                "Stop - ./site already exists and is generated",
                "./site is written by a build step. Editing it by hand will be overwritten on the next build; the source is ./src/pages.",
                true,
            ),
    );
    squad.tick();

    assert!(squad.refused.is_empty(), "{:?}", squad.refused);
    assert_eq!(squad.messages.len(), 2);

    // The completion note is ordinary traffic, and the name survived into the
    // coordinator's copy — which is what a click-through in the chat needs.
    let completion = &squad.messages[0];
    assert_eq!(completion.priority, MessagePriority::Normal);
    assert!(
        completion.content.contains(named),
        "the board file was not named"
    );
    // And it names something real: the boards ProofSwarm created at launch,
    // under the shared root, inside the scout's own directory and nobody
    // else's.
    assert_eq!(
        format!("{}/{named}", squad.boards_root),
        board,
        "the short name does not resolve to the scout's board"
    );
    assert!(std::path::Path::new(&board).is_file());
    assert!(board.starts_with(&format!("{}/", squad.agent("scout-1").board_dir)));

    // `urgent` is the one urgency control the briefing documents, and it is
    // what raises the priority the chat paints red.
    assert_eq!(squad.messages[1].priority, MessagePriority::High);
    assert_eq!(squad.inbox("coordinator-1").len(), 2);
    assert!(squad.inbox("coordinator-1")[1].contains("already exists and is generated"));
}

#[test]
fn builders_report_completion_and_the_reviewer_reports_to_the_coordinator() {
    let mut squad = Squad::launch("report");

    squad.writes(
        "builder-1",
        &envelope(
                &["coordinator-1"],
                "status_update",
                "Task 1 done - index.html",
                "Created ./site/index.html (header, features, footer). Nothing else touched. The stylesheet link points at ./site/styles.css, which is task 2.",
                false,
            ),
    );
    squad.writes(
        "builder-2",
        &envelope(
                &["coordinator-1"],
                "status_update",
                "Task 2 done - styles.css",
                "Created ./site/styles.css and added the link tag in ./site/index.html. No other markup changed.",
                false,
            ),
    );
    squad.tick();

    // The coordinator hands the paths on, because the reviewer is not a
    // recipient of a builder's report and would otherwise wait forever.
    squad.writes(
        "coordinator-1",
        &envelope(
            &["reviewer-1"],
            "assignment",
            "Task 4 - review tasks 1 and 2",
            "Check ./site/index.html and ./site/styles.css against the mission.",
            false,
        ),
    );
    squad.tick();

    squad.writes(
        "reviewer-1",
        &envelope(
                &["coordinator-1"],
                "review_finding",
                "Review of tasks 1 and 2 - one issue",
                "index.html and styles.css both exist and the link resolves. Not met: the README the mission asks for does not exist. Full review: board file.",
                false,
            ),
    );
    squad.tick();

    assert!(squad.refused.is_empty(), "{:?}", squad.refused);
    assert_eq!(
        squad.ledger(),
        vec![
            (
                "builder-1".to_string(),
                vec!["coordinator-1".to_string()],
                AgentMessageType::StatusUpdate,
                MessagePriority::Normal
            ),
            (
                "builder-2".to_string(),
                vec!["coordinator-1".to_string()],
                AgentMessageType::StatusUpdate,
                MessagePriority::Normal
            ),
            (
                "coordinator-1".to_string(),
                vec!["reviewer-1".to_string()],
                AgentMessageType::Assignment,
                MessagePriority::Normal
            ),
            (
                "reviewer-1".to_string(),
                vec!["coordinator-1".to_string()],
                AgentMessageType::ReviewFinding,
                MessagePriority::Normal
            ),
        ]
    );
    // Both reports and the review landed in the coordinator's pane; the review
    // handoff landed in the reviewer's.
    assert_eq!(squad.inbox("coordinator-1").len(), 3);
    assert_eq!(squad.inbox("reviewer-1").len(), 1);
    assert!(squad.inbox("coordinator-1")[2].contains("From: reviewer-1"));
}

#[test]
fn an_operator_follow_up_re_delegates_with_no_app_side_special_casing() {
    let mut squad = Squad::launch("followup");

    // Round one, so there is something to change.
    squad.writes(
        "coordinator-1",
        &envelope(
            &["builder-1"],
            "assignment",
            "Task 1 - the page skeleton",
            "Create ./site/index.html with a header, a features section and a footer.",
            false,
        ),
    );
    squad.tick();
    assert_eq!(squad.inbox("builder-1").len(), 1);

    // The operator types into the chat. `send_swarm_message`'s envelope,
    // addressed by handle like everything else.
    squad.operator_says(
        &["coordinator-1"],
        "Drop the features section. Add a pricing table instead, three tiers.",
    );
    let typed = squad.tick();
    assert_eq!(
        typed,
        vec![(
            "coordinator-1".to_string(),
            "Message from the user".to_string()
        )]
    );
    // The operator is not an agent, so the block is headed by the one name a
    // squad has for them.
    assert!(squad.inbox("coordinator-1")[0].contains("From: User"));
    assert!(squad.inbox("coordinator-1")[0].contains("pricing table"));

    // And the coordinator re-delegates: a fresh assignment, saying what
    // changed. Nothing in the app knows this is a second round.
    squad.writes(
        "coordinator-1",
        &envelope(
                &["builder-1"],
                "assignment",
                "Task 1 revised - pricing table replaces features",
                "Change of plan from the operator: remove the features section from ./site/index.html and put a three-tier pricing table in its place. The header and footer stand.",
                false,
            ),
    );
    squad.tick();

    assert!(squad.refused.is_empty(), "{:?}", squad.refused);
    assert_eq!(squad.messages.len(), 3);
    let fresh = squad.messages.last().expect("no re-assignment");
    assert_eq!(fresh.message_type, AgentMessageType::Assignment);
    assert_eq!(fresh.recipient_agent_ids, vec![squad.id_of("builder-1")]);
    assert_ne!(fresh.id, squad.messages[0].id);
    assert_eq!(
        squad.inbox("builder-1").len(),
        2,
        "the re-assignment never arrived"
    );
    assert!(squad.inbox("builder-1")[1].contains("pricing table"));
}

#[test]
fn a_pane_mid_generation_is_skipped_and_no_poll_ever_delivers_twice() {
    let mut squad = Squad::launch("injection");

    // One message for both builders. builder-1 is mid-generation and must not
    // be typed into; builder-2 is idle and takes it now.
    squad.set_settled("builder-1", false);
    squad.writes(
        "coordinator-1",
        &envelope(
            &["builder-1", "builder-2"],
            "coordinator_directive",
            "Conventions for this run",
            "Two-space indent, no framework, no build step. Applies to both of you.",
            false,
        ),
    );

    assert_eq!(
        squad.tick(),
        vec![(
            "builder-2".to_string(),
            "Conventions for this run".to_string()
        )]
    );
    assert!(
        squad.inbox("builder-1").is_empty(),
        "a busy pane was typed into"
    );
    assert_eq!(squad.messages[0].delivery_state, "queued");

    // Four more polls while it stays busy: nothing typed anywhere, least of
    // all into builder-2 again.
    for _ in 0..4 {
        assert!(
            squad.tick().is_empty(),
            "a settled pane took the message twice"
        );
    }
    assert_eq!(squad.inbox("builder-2").len(), 1);

    // It settles and takes it exactly once, and the message is done.
    squad.set_settled("builder-1", true);
    assert_eq!(
        squad.tick(),
        vec![(
            "builder-1".to_string(),
            "Conventions for this run".to_string()
        )]
    );
    assert_eq!(squad.messages[0].delivery_state, "delivered");
    for _ in 0..4 {
        assert!(squad.tick().is_empty());
    }
    assert_eq!(squad.inbox("builder-1").len(), 1);
    assert_eq!(squad.inbox("builder-2").len(), 1);

    // A pane that can never take delivery again does not hold the queue: the
    // message stays undelivered for it and nothing else is affected.
    squad.set_status("scout-1", SwarmAgentStatus::Exited);
    squad.writes(
        "coordinator-1",
        &envelope(
            &["all"],
            "coordinator_directive",
            "Wrap up",
            "Post your status and stop.",
            false,
        ),
    );
    let typed = squad.tick();
    assert_eq!(typed.len(), 3, "the exited pane was counted as reachable");
    assert!(!typed.iter().any(|(handle, _)| handle == "scout-1"));
    for _ in 0..3 {
        assert!(
            squad.tick().is_empty(),
            "an exited recipient made it re-deliver"
        );
    }
}

#[test]
fn a_message_still_being_written_is_read_whole_rather_than_rejected() {
    // An agent's file-writing tool is not atomic and a poll lands every 1.5
    // seconds, so ProofSwarm will read a half-written envelope. Calling that
    // malformed would throw away exactly the long, carefully written
    // assignments the cascade depends on — and tell the sender it made a
    // mistake it did not make.
    let mut squad = Squad::launch("partial");
    let whole = envelope(
        &["builder-1"],
        "assignment",
        "Task 1 - the page skeleton",
        "Create ./site/index.html.",
        false,
    );
    let outbox = std::path::Path::new(&squad.agent("coordinator-1").board_dir).join(OUTBOX_DIR);
    fs::create_dir_all(&outbox).expect("no outbox");
    let path = outbox.join("0001.json");

    // Every prefix of the object, which is every moment a poll could land in.
    for cut in [8usize, whole.len() / 3, whole.len() / 2, whole.len() - 1] {
        fs::write(&path, &whole[..cut]).expect("a partial write failed");
        squad.tick();
        assert!(
            squad.messages.is_empty(),
            "a fragment at {cut} was routed as a message"
        );
        assert!(
            squad.refused.is_empty(),
            "a fragment at {cut} was reported to the sender as a mistake: {:?}",
            squad.refused
        );
        assert!(path.exists(), "a fragment at {cut} was thrown away");
    }

    // And the moment it lands complete, it goes.
    fs::write(&path, &whole).expect("the write failed");
    squad.tick();
    assert_eq!(
        squad.messages.len(),
        1,
        "the finished message never arrived"
    );
    assert_eq!(
        squad.messages[0].recipient_agent_ids,
        vec![squad.id_of("builder-1")]
    );
    assert_eq!(squad.inbox("builder-1").len(), 1);
    assert!(
        !path.exists(),
        "a routed message was left to be routed again"
    );

    // Read exactly once, however long the run goes on.
    for _ in 0..3 {
        assert!(squad.tick().is_empty());
    }
    assert_eq!(squad.messages.len(), 1);
}

#[test]
fn a_malformed_message_costs_the_squad_only_itself() {
    let mut squad = Squad::launch("malformed");
    squad.writes(
        "coordinator-1",
        &envelope(
            &["builder-1"],
            "assignment",
            "Task 1 - skeleton",
            "Create ./site/index.html.",
            false,
        ),
    );
    // An agent that stopped mid-object. Written far enough in the past that it
    // is a mistake rather than a message still arriving.
    squad.writes(
        "coordinator-1",
        "{\"recipientAgentIds\": [\"builder-2\"], \"messageType\": ",
    );
    squad.writes(
        "coordinator-1",
        &envelope(
            &["builder-2"],
            "assignment",
            "Task 2 - stylesheet",
            "Create ./site/styles.css.",
            false,
        ),
    );
    squad.age_outbox("coordinator-1");
    squad.tick();

    assert_eq!(
        squad.messages.len(),
        2,
        "a good message beside a bad one was lost"
    );
    assert_eq!(squad.inbox("builder-1").len(), 1);
    assert_eq!(squad.inbox("builder-2").len(), 1);
    // The sender is told, because it is the only one who can fix it, and the
    // file is kept beside its outbox rather than deleted.
    assert_eq!(squad.refused.len(), 1, "{:?}", squad.refused);
    assert!(squad.refused[0].0 == "coordinator-1");
    let outbox = std::path::Path::new(&squad.agent("coordinator-1").board_dir).join(OUTBOX_DIR);
    assert_eq!(
        fs::read_dir(&outbox)
            .expect("no outbox")
            .flatten()
            .filter(|entry| entry
                .path()
                .extension()
                .is_some_and(|kind| kind == "rejected"))
            .count(),
        1,
        "the unreadable file was not kept for the agent to see"
    );
}

#[test]
fn one_invented_handle_costs_the_whole_message_which_is_why_the_briefing_says_so() {
    // `resolve_recipients` refuses the message rather than the name, so a
    // coordinator that addressed four real teammates and one imagined one tells
    // none of them anything — and the refusal is silent. The briefing has to
    // carry that, because nothing else will.
    let mut squad = Squad::launch("invented");
    squad.writes(
        "coordinator-1",
        &envelope(
            &["builder-1", "builder-2", "scout-1", "builder-3"],
            "assignment",
            "Task 1 - everyone start",
            "Begin on your part of the mission.",
            false,
        ),
    );
    squad.tick();

    assert!(
        squad.messages.is_empty(),
        "a message with an unknown recipient was accepted"
    );
    assert_eq!(squad.refused.len(), 1);
    assert!(squad.refused[0].1.contains("does not exist"));
    for handle in ["builder-1", "builder-2", "scout-1"] {
        assert!(
            squad.inbox(handle).is_empty(),
            "{handle} was told something"
        );
    }

    // Which is what the protocol tells every agent, in as many words.
    assert!(squad
        .briefing("coordinator-1")
        .contains("if one name on the list is not on the roster the whole message\n  is refused"));
    // And a description instead of a handle fails the same way.
    let mut described = Squad::launch("described");
    described.writes(
        "coordinator-1",
        &envelope(
            &["the first builder"],
            "assignment",
            "Task 1",
            "Start.",
            false,
        ),
    );
    described.tick();
    assert!(described.messages.is_empty());
    assert!(described
        .briefing("coordinator-1")
        .contains("\"the first builder\" is not"));
}

#[test]
fn a_repeated_subject_with_new_content_is_not_mistaken_for_a_cycle() {
    // A task title is a natural subject for a correction exchange. Different
    // bodies are progress, not a cycle, and must never wedge either participant.
    let mut looping = Squad::launch("pingpong");
    for round in 0..4 {
        looping.writes(
            "coordinator-1",
            &envelope(
                &["builder-1"],
                "assignment",
                "Task 1",
                &format!("Round {round}."),
                false,
            ),
        );
        looping.writes(
            "builder-1",
            &envelope(
                &["coordinator-1"],
                "status_update",
                "Task 1",
                &format!("Ack {round}."),
                false,
            ),
        );
        looping.tick();
    }
    assert!(looping.refused.is_empty(), "{:?}", looping.refused);
    assert_eq!(looping.messages.len(), 8);

    // The same eight exchanges with a subject line that says what each message
    // is — what the briefing asks for — go through untouched.
    let mut distinct = Squad::launch("distinct");
    for round in 0..4 {
        distinct.writes(
            "coordinator-1",
            &envelope(
                &["builder-1"],
                "assignment",
                &format!("Task 1 round {round} - what to change"),
                &format!("Round {round}."),
                false,
            ),
        );
        distinct.writes(
            "builder-1",
            &envelope(
                &["coordinator-1"],
                "status_update",
                &format!("Task 1 round {round} - done, paths inside"),
                &format!("Ack {round}."),
                false,
            ),
        );
        distinct.tick();
    }
    assert!(distinct.refused.is_empty(), "{:?}", distinct.refused);
    assert_eq!(distinct.messages.len(), 8);
    assert!(distinct.briefing("builder-1").contains(
        "An exact\n  payload repeatedly travelling back and forth is suppressed as a cycle"
    ));
}

#[test]
fn the_board_path_a_squad_agent_names_reaches_the_agent_it_named_it_to() {
    // This was a finding first. `make_message` runs `credentials::redact` over
    // the subject and the body, and its heuristic for an opaque key was "24 or
    // more alphanumerics with at least one digit", measured after separators
    // were stripped. A file path is exactly that shape once it is long enough,
    // so the one thing every briefing tells an agent to include was the thing
    // most likely to be removed on the way in — silently, with the recipient
    // shown `[redacted]`.
    //
    // Every board path carries a digit by construction: the handle at the end
    // of it is `scout-1`. So no absolute board path a squad agent named ever
    // reached its reader, and the boards feature quietly did nothing. The fix
    // is in the redactor, which no longer reads a rooted or extensioned path as
    // an opaque blob; a slash-separated key still is one.
    let mut squad = Squad::launch("redaction");
    let absolute = format!("{}/findings.md", squad.agent("scout-1").board_dir);
    squad.writes(
        "scout-1",
        &envelope(
            &["coordinator-1"],
            "status_update",
            "Findings are on the board",
            &format!("Notes: {absolute} Short form: scout-1/findings.md Source: site/index.html"),
            false,
        ),
    );
    squad.tick();

    let content = &squad.messages[0].content;
    assert!(
        content.contains(&absolute),
        "the absolute board path was redacted away: {content}"
    );
    assert!(!content.contains("[redacted]"));
    // The shorter shapes the templates ask for survive too, so the wording and
    // the redactor agree rather than one compensating for the other.
    assert!(content.contains("scout-1/findings.md"));
    assert!(content.contains("site/index.html"));
}

#[test]
fn a_briefing_echoed_back_by_its_own_pane_sends_nothing() {
    // This was a finding first. The briefing has to show a complete, valid
    // envelope or nothing will emit one, and a complete valid envelope is
    // exactly what the parser looks for. FlagForge AI types the briefing into the
    // agent's own terminal and then reads that terminal with the same parser,
    // so a runtime that echoes the paste rather than collapsing it had its own
    // examples read back as messages it sent — a phantom assignment to
    // `builder-1` in the feed at the exact moment the operator starts watching.
    //
    // Closed by leaving every example's recipient a placeholder: an echo now
    // resolves to nobody and is refused, while the delimiters and the JSON
    // shape are still there to copy. The reader is told to substitute a real
    // handle, and `every_worked_example_in_a_briefing_is_a_message_that_agent_
    // may_send` proves the example is valid the moment it does.
    let mut squad = Squad::launch("echo");
    for handle in HANDLES {
        let echoed = squad.briefing(handle).to_string();
        squad.prints(handle, &echoed);
        squad.tick();
    }

    assert!(
        squad.messages.is_empty(),
        "an echoed briefing sent {} message(s): {:?}",
        squad.messages.len(),
        squad
            .messages
            .iter()
            .map(|message| (&message.subject, &message.recipient_agent_ids))
            .collect::<Vec<_>>()
    );
}

#[test]
fn the_whole_cascade_runs_from_briefing_to_review() {
    let mut squad = Squad::launch("cascade");

    // 1. Launch. Five panes, five briefings, nothing else.
    for handle in HANDLES {
        assert!(squad.inbox(handle).is_empty());
    }

    // 2. The coordinator decomposes and assigns, one message per owner.
    let mut round_one = Vec::new();
    for (handle, subject, content) in [
        (
            "builder-1",
            "Task 1 - index.html",
            "Create site/index.html: header, features, footer.",
        ),
        (
            "builder-2",
            "Task 2 - styles.css",
            "Create site/styles.css and link it. Markup is task 1's.",
        ),
        (
            "scout-1",
            "Task 3 - brand facts",
            "Read the brand URL in the supporting context; write the palette down.",
        ),
        (
            "reviewer-1",
            "Task 4 - review",
            "Stand by; I will hand you each task with its paths.",
        ),
    ] {
        round_one.push((handle, subject, content));
    }
    for (handle, subject, content) in round_one {
        squad.writes(
            "coordinator-1",
            &envelope(&[handle], "assignment", subject, content, false),
        );
    }
    squad.tick();
    for handle in ["builder-1", "builder-2", "scout-1", "reviewer-1"] {
        assert_eq!(squad.inbox(handle).len(), 1, "{handle} was not assigned");
    }

    // 3. The scout posts a board file and reports it, then finds something that
    //    changes the plan.
    let board = format!("{}/brand.md", squad.agent("scout-1").board_dir);
    fs::write(&board, "# Brand\n\n- ink, bone, amber\n").expect("board write");
    squad.writes(
        "scout-1",
        &envelope(
            &["coordinator-1"],
            "status_update",
            "Task 3 done - brand facts on the board",
            "Palette: ink, bone, amber. Full notes: scout-1/brand.md",
            false,
        ),
    );
    squad.tick();
    assert!(squad.messages[4].content.contains("scout-1/brand.md"));
    squad.writes(
        "scout-1",
        &envelope(
                &["coordinator-1"],
                "status_update",
                "Plan change - the brand page pins a webfont we cannot ship",
                "The palette is fine but the type is a licensed webfont. Substitute a system stack or the page will not render as designed.",
                true,
            ),
    );
    squad.tick();

    // 4. Both builders report, with paths.
    for (handle, subject, content) in [
        ("builder-1", "Task 1 done - index.html", "Created site/index.html. Header, features, footer. Linked site/styles.css."),
        ("builder-2", "Task 2 done - styles.css", "Created site/styles.css using the palette from the scout's board. System font stack, per the plan change."),
    ] {
        squad.writes(
            handle,
            &envelope(&["coordinator-1"], "status_update", subject, content, false),
        );
    }
    squad.tick();

    // 5. The coordinator hands the paths to the reviewer, which reports back.
    squad.writes(
        "coordinator-1",
        &envelope(
                &["reviewer-1"],
                "assignment",
                "Task 4a - review tasks 1 and 2",
                "Check ./site/index.html and ./site/styles.css against the mission. The README is still outstanding.",
                false,
            ),
    );
    squad.tick();
    squad.writes(
        "reviewer-1",
        &envelope(
                &["coordinator-1"],
                "review_finding",
                "Review of tasks 1 and 2 - one requirement not met",
                "Met: index.html and styles.css exist, the link resolves, the palette matches the board. Not met: the mission asks for a README and there is none.",
                false,
            ),
    );
    squad.tick();

    // 6. The operator follows up, and the coordinator re-delegates. Nothing in
    //    the app treats this differently from round one.
    squad.operator_says(
        &["coordinator-1"],
        "Good. Add the README the reviewer flagged, then stop.",
    );
    squad.tick();
    squad.writes(
        "coordinator-1",
        &envelope(
                &["builder-1"],
                "assignment",
                "Task 5 - the README the review found missing",
                "New from the operator: create ./site/README.md saying how to open index.html in a browser. Nothing else changes.",
                false,
            ),
    );
    squad.tick();

    assert!(squad.refused.is_empty(), "{:?}", squad.refused);
    assert_eq!(squad.malformed, 0);
    assert_eq!(
        squad.ledger(),
        vec![
            (
                "coordinator-1".into(),
                vec!["builder-1".into()],
                AgentMessageType::Assignment,
                MessagePriority::Normal
            ),
            (
                "coordinator-1".into(),
                vec!["builder-2".into()],
                AgentMessageType::Assignment,
                MessagePriority::Normal
            ),
            (
                "coordinator-1".into(),
                vec!["scout-1".into()],
                AgentMessageType::Assignment,
                MessagePriority::Normal
            ),
            (
                "coordinator-1".into(),
                vec!["reviewer-1".into()],
                AgentMessageType::Assignment,
                MessagePriority::Normal
            ),
            (
                "scout-1".into(),
                vec!["coordinator-1".into()],
                AgentMessageType::StatusUpdate,
                MessagePriority::Normal
            ),
            (
                "scout-1".into(),
                vec!["coordinator-1".into()],
                AgentMessageType::StatusUpdate,
                MessagePriority::High
            ),
            (
                "builder-1".into(),
                vec!["coordinator-1".into()],
                AgentMessageType::StatusUpdate,
                MessagePriority::Normal
            ),
            (
                "builder-2".into(),
                vec!["coordinator-1".into()],
                AgentMessageType::StatusUpdate,
                MessagePriority::Normal
            ),
            (
                "coordinator-1".into(),
                vec!["reviewer-1".into()],
                AgentMessageType::Assignment,
                MessagePriority::Normal
            ),
            (
                "reviewer-1".into(),
                vec!["coordinator-1".into()],
                AgentMessageType::ReviewFinding,
                MessagePriority::Normal
            ),
            (
                "user".into(),
                vec!["coordinator-1".into()],
                AgentMessageType::CoordinatorDirective,
                MessagePriority::Normal
            ),
            (
                "coordinator-1".into(),
                vec!["builder-1".into()],
                AgentMessageType::Assignment,
                MessagePriority::Normal
            ),
        ]
    );
    // Every message delivered, exactly once, and no pane typed into while busy.
    assert!(squad
        .messages
        .iter()
        .all(|message| message.delivery_state == "delivered"));
    assert_eq!(squad.inbox("coordinator-1").len(), 6);
    assert_eq!(squad.inbox("builder-1").len(), 2);
    assert_eq!(squad.inbox("builder-2").len(), 1);
    assert_eq!(squad.inbox("scout-1").len(), 1);
    assert_eq!(squad.inbox("reviewer-1").len(), 2);
    for _ in 0..5 {
        assert!(
            squad.tick().is_empty(),
            "a further poll delivered something again"
        );
    }

    // The evidence quoted in SWARM_BEHAVIOR.md.
    println!("\n{}", squad.transcript());
}
