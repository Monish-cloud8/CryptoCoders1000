//! The briefing every squad agent is given when its pane settles.
//!
//! The templates are files under `templates/preambles/`, pulled in with
//! `include_str!` so they are fixed at compile time exactly like the runtime
//! catalog is. Nothing here reads from disk at runtime, so no file an agent can
//! write is ever able to change what another agent is told.

use crate::manager::ManagerRole;
use crate::swarm::{SwarmAgentRecord, SwarmContextItem};

/// Travels with the templates so a wording change is visible in the records
/// rather than being invisible after the fact.
pub const PREAMBLE_VERSION: u32 = 5;

const PROTOCOL: &str = include_str!("../templates/preambles/protocol.md");
const COORDINATOR: &str = include_str!("../templates/preambles/coordinator.md");
const BUILDER: &str = include_str!("../templates/preambles/builder.md");
const SCOUT: &str = include_str!("../templates/preambles/scout.md");
const REVIEWER: &str = include_str!("../templates/preambles/reviewer.md");

/// Every shipped template, so a rule about what briefings contain can be held
/// against all of them rather than against the ones somebody remembered.
#[cfg(test)]
pub const TEMPLATES: [&str; 5] = [PROTOCOL, COORDINATOR, BUILDER, SCOUT, REVIEWER];

/// Everything one agent's preamble needs that is not the agent itself.
pub struct PreambleContext<'a> {
    pub mission: &'a str,
    pub cwd: &'a str,
    pub boards_root: &'a str,
    pub context_items: &'a [SwarmContextItem],
    /// The whole squad, this agent included.
    pub roster: &'a [SwarmAgentRecord],
}

/// The template a role is briefed with. Every squad role has one; anything else
/// is briefed as a builder, because a role that reached a squad without its own
/// template still has to be told the protocol.
fn template_for(role: ManagerRole) -> &'static str {
    match role {
        ManagerRole::Coordinator => COORDINATOR,
        ManagerRole::Scout | ManagerRole::Researcher | ManagerRole::Planner => SCOUT,
        ManagerRole::Reviewer | ManagerRole::SecurityReviewer | ManagerRole::Tester => REVIEWER,
        _ => BUILDER,
    }
}

/// `coordinator-1 — Coordinator (claude-code)`, one line per teammate.
///
/// Handles, never internal ids: an agent addresses a teammate with what it
/// reads here, so anything this list does not contain cannot be addressed.
fn render_roster(roster: &[SwarmAgentRecord], self_id: &str) -> String {
    let lines: Vec<String> = roster
        .iter()
        .map(|agent| {
            let mine = if agent.id == self_id {
                " — this is you"
            } else {
                ""
            };
            format!(
                "- `{}` — {} ({}){mine}",
                agent.handle,
                agent.role.label(),
                agent.runtime_id
            )
        })
        .collect();
    lines.join("\n")
}

fn render_context(items: &[SwarmContextItem]) -> String {
    if items.is_empty() {
        return "none".to_string();
    }
    items
        .iter()
        .map(|item| match item.kind.as_str() {
            // Said out loud, because FlagForge AI itself never fetches one: if
            // the agent does not open it, nothing has read it.
            "url" => format!("- {} — a URL. Fetch it yourself.", item.value),
            _ => format!("- {} — a path in the working directory.", item.value),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Replaces every `{{token}}` this module knows about, in one pass.
///
/// One pass rather than a chain of `replace` calls because the mission and the
/// context are operator text: a mission containing `{{roster}}` must reach the
/// agent as those nine characters, not as the roster. What is substituted in is
/// never rescanned. An unknown token is left exactly as written, so a template
/// typo shows up as `{{handel}}` in the output instead of vanishing.
fn interpolate(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else {
            // No closing brace anywhere after this: the rest is literal text.
            out.push_str(&rest[open..]);
            return out;
        };
        let token = &after[..close];
        match values.iter().find(|(name, _)| *name == token) {
            Some((_, value)) => out.push_str(value),
            None => out.push_str(&rest[open..open + 2 + close + 2]),
        }
        rest = &after[close + 2..];
    }
    out.push_str(rest);
    out
}

/// The whole briefing for one agent, ready to be typed into its pane.
pub fn render(agent: &SwarmAgentRecord, context: &PreambleContext) -> String {
    let roster = render_roster(context.roster, &agent.id);
    let items = render_context(context.context_items);
    let role = agent.role.label();
    // Someone this reader may actually address, so the worked example is one it
    // can copy rather than one the bus refuses. A shared example naming a fixed
    // handle is self-addressed for whichever agent has that handle.
    let teammate = context
        .roster
        .iter()
        .find(|other| other.id != agent.id)
        .map(|other| other.handle.as_str())
        .unwrap_or("coordinator-1");
    // How many are actually out there. The squad presets run 5, 10 or 15, and a
    // briefing that says "one of five" to a Platoon builder is wrong about the
    // one fact that decides how carefully it stays inside its own files.
    let agent_count = context.roster.len().to_string();
    let peer_count = context.roster.len().saturating_sub(1).to_string();
    let values: Vec<(&str, &str)> = vec![
        ("teammate", teammate),
        ("agent_count", agent_count.as_str()),
        ("peer_count", peer_count.as_str()),
        ("handle", agent.handle.as_str()),
        ("role", role),
        ("mission", context.mission),
        ("roster", roster.as_str()),
        ("board_dir", agent.board_dir.as_str()),
        ("boards_root", context.boards_root),
        ("cwd", context.cwd),
        ("context", items.as_str()),
    ];
    // The shared protocol is interpolated first and then substituted in whole,
    // so its own `{{board_dir}}` is this agent's board rather than a literal.
    let protocol = interpolate(PROTOCOL, &values);
    let values = [values, vec![("protocol", protocol.as_str())]].concat();
    interpolate(template_for(agent.role), &values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swarm::SwarmAgentStatus;

    fn agent(handle: &str, role: ManagerRole) -> SwarmAgentRecord {
        SwarmAgentRecord {
            id: format!("agt_test_{handle}"),
            swarm_id: "s1".into(),
            task_id: String::new(),
            role,
            handle: handle.into(),
            board_dir: format!("/tmp/project/.proofstack/swarm/demo/boards/{handle}"),
            runtime_id: "claude-code".into(),
            model_id: None,
            terminal_configuration_id: "swt_1".into(),
            runtime_session_id: None,
            worktree_id: None,
            branch: None,
            prompt_version: PREAMBLE_VERSION,
            prompt_hash: "hash".into(),
            prompt_dispatched_at: None,
            status: SwarmAgentStatus::Ready,
            blocked_since: None,
            accumulated_blocked_ms: 0,
            last_activity_at: 1,
            output_cursor: 0,
            pinned: false,
        }
    }

    fn squad() -> Vec<SwarmAgentRecord> {
        vec![
            agent("coordinator-1", ManagerRole::Coordinator),
            agent("builder-1", ManagerRole::GeneralBuilder),
            agent("builder-2", ManagerRole::GeneralBuilder),
            agent("scout-1", ManagerRole::Scout),
            agent("reviewer-1", ManagerRole::Reviewer),
        ]
    }

    /// A Platoon: the largest preset, and the one a briefing written for five
    /// gets wrong. Sized off `MAX_TERMINALS` so it stays the largest.
    fn platoon() -> Vec<SwarmAgentRecord> {
        let mut roster = vec![agent("coordinator-1", ManagerRole::Coordinator)];
        for index in 1..=8 {
            roster.push(agent(
                &format!("builder-{index}"),
                ManagerRole::GeneralBuilder,
            ));
        }
        for index in 1..=3 {
            roster.push(agent(&format!("scout-{index}"), ManagerRole::Scout));
        }
        for index in 1..=3 {
            roster.push(agent(&format!("reviewer-{index}"), ManagerRole::Reviewer));
        }
        roster
    }

    /// The squad presets are 5, 10 and 15, so every count in a briefing has to
    /// come off the roster. A template that says "one of five" is wrong for two
    /// of the three, and wrong about how carefully to share the directory.
    #[test]
    fn briefings_count_the_squad_they_are_actually_in() {
        for roster in [squad(), platoon()] {
            let size = roster.len();
            for agent in &roster {
                let rendered = render(
                    agent,
                    &PreambleContext {
                        mission: "Add a health endpoint.",
                        cwd: "/tmp/project",
                        boards_root: "/tmp/project/.proofstack/swarm/demo/boards",
                        context_items: &[],
                        roster: &roster,
                    },
                );
                assert!(
                    rendered.contains(&format!("one of {size} agents")),
                    "{} was not told the squad is {size}",
                    agent.handle
                );
                if matches!(agent.role, ManagerRole::GeneralBuilder) {
                    assert!(
                        rendered.contains(&format!("The other {} agents", size - 1)),
                        "{} was not told how many share its directory",
                        agent.handle
                    );
                }
                // Every teammate is still addressable by handle at this size.
                for teammate in &roster {
                    assert!(
                        rendered.contains(&teammate.handle),
                        "{} is missing {} from its roster",
                        agent.handle,
                        teammate.handle
                    );
                }
            }
        }
    }

    #[test]
    fn every_role_template_is_fully_interpolated_and_names_the_agent() {
        let roster = squad();
        for agent in &roster {
            let rendered = render(
                agent,
                &PreambleContext {
                    mission: "Add a health endpoint.",
                    cwd: "/tmp/project",
                    boards_root: "/tmp/project/.proofstack/swarm/demo/boards",
                    context_items: &[],
                    roster: &roster,
                },
            );
            // A token left behind is a briefing that tells the agent to read a
            // path spelled `{{board_dir}}`, which is worse than no briefing.
            assert!(
                !rendered.contains("{{") && !rendered.contains("}}"),
                "{} kept a placeholder:\n{rendered}",
                agent.handle
            );
            assert!(rendered.contains(&agent.handle), "{} unnamed", agent.handle);
            assert!(rendered.contains("Add a health endpoint."));
            assert!(rendered.contains(&agent.board_dir));
            assert!(rendered.contains("/tmp/project/.proofstack/swarm/demo/boards"));
            // The channel, specifically: an agent that is not told where to
            // write a message has no way to send one.
            assert!(
                rendered.contains(&format!("{}/outbox/", agent.board_dir)),
                "{} was not told where its outbox is",
                agent.handle
            );
            assert!(rendered.contains("recipientAgentIds"), "no protocol");
            // Every teammate is addressable by handle, or it cannot be reached.
            for teammate in &roster {
                assert!(
                    rendered.contains(&format!("`{}`", teammate.handle)),
                    "{} is missing {} from its roster",
                    agent.handle,
                    teammate.handle
                );
            }
        }
    }

    #[test]
    fn a_url_in_the_context_is_handed_over_as_text_to_fetch() {
        let roster = squad();
        let rendered = render(
            &roster[3],
            &PreambleContext {
                mission: "Research the API.",
                cwd: "/tmp/project",
                boards_root: "/tmp/project/.proofstack/swarm/demo/boards",
                context_items: &[
                    SwarmContextItem {
                        kind: "url".into(),
                        value: "https://example.test/spec".into(),
                    },
                    SwarmContextItem {
                        kind: "path".into(),
                        value: "src/api.ts".into(),
                    },
                ],
                roster: &roster,
            },
        );
        assert!(rendered.contains("https://example.test/spec"));
        assert!(rendered.contains("Fetch it yourself."));
        assert!(rendered.contains("src/api.ts"));
    }

    #[test]
    fn operator_text_is_never_rescanned_for_placeholders() {
        // The mission box is free text. If substitution ran as a chain of
        // replaces, a mission naming `{{roster}}` would print the roster inside
        // the mission — one operator typing a token and getting the squad's
        // internals interpolated into their own sentence.
        let roster = squad();
        let rendered = render(
            &roster[0],
            &PreambleContext {
                mission: "Document the {{roster}} token and the {{board_dir}} path.",
                cwd: "/tmp/project",
                boards_root: "/tmp/project/.proofstack/swarm/demo/boards",
                context_items: &[],
                roster: &roster,
            },
        );
        assert!(rendered.contains("Document the {{roster}} token and the {{board_dir}} path."));
    }

    #[test]
    fn the_briefing_typed_into_a_pane_cannot_come_back_as_a_message_from_it() {
        // FlagForge AI types the whole briefing into the agent's own terminal.
        // Whatever the pane echoes used to be attributed to that agent, so a
        // complete valid envelope inside a briefing was a message ProofSwarm
        // sent to itself in that agent's name — a real `assignment` to
        // `builder-1` reading "Short line / The body.", in the feed, at the one
        // moment the operator is watching the cascade start.
        //
        // Closed twice over now. A message is a file an agent writes, so a
        // pane echo is not a channel at all; and no briefing carries a
        // transport delimiter for an echo to carry back.
        let roster = squad();
        for agent in &roster {
            let briefing = render(
                agent,
                &PreambleContext {
                    mission: "Add a health endpoint.",
                    cwd: "/tmp/project",
                    boards_root: "/tmp/project/.proofstack/swarm/demo/boards",
                    context_items: &[],
                    roster: &roster,
                },
            );
            assert!(
                !briefing.contains("<<<PROOFSWARM_MESSAGE>>>")
                    && !briefing.contains("<<<END_PROOFSWARM_MESSAGE>>>"),
                "{}'s briefing carries a transport delimiter again",
                agent.handle
            );
            // That the *product* cannot turn an echo into a message is
            // proved where the product is —
            // `cascade_tests::a_briefing_echoed_back_by_its_own_pane_sends_nothing`
            // replays each briefing back through its own pane and checks the
            // conversation stays empty. It is no longer a property of the
            // parser: `advance_swarm_blocking` drops what a pane parses to.
            // The worked example is still there to copy — and now it names a
            // real teammate, because nothing can send it by accident.
            assert!(briefing.contains("recipientAgentIds"), "no example");
        }
    }

    #[test]
    fn an_unknown_token_survives_rather_than_disappearing() {
        // A template typo has to be visible. Silently dropping it would ship a
        // preamble missing a whole instruction with nothing to notice.
        assert_eq!(
            interpolate("a {{handle}} b {{handel}} c", &[("handle", "scout-1")]),
            "a scout-1 b {{handel}} c"
        );
        assert_eq!(interpolate("unclosed {{handle", &[]), "unclosed {{handle");
    }
}
