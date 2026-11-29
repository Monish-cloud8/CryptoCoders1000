# SWARM_BEHAVIOR.md — what the squad cascade is proven to do, and what is not

**No live squad has been run.** Nothing in this document was produced by a real
Claude Code or Codex session. Every result below comes from
`src-tauri/src/cascade_tests.rs`, a deterministic harness that drives the real
parser, the real message bus and the real briefings with *simulated* CLI
transcripts. The boundary between what that proves and what it cannot is the
point of this document; section 3 is the list of things that still need a human
at the keyboard, and it is not short.

Read alongside `SWARM_GAPS.md` (what was missing) and `SWARM_CONTRACT.md` (what
was agreed). Numbering follows `SWARM_GAPS.md`'s §2 traversal, because
`PROOFSWARM-PLAN.md` itself is not in this repository — it reached the lane as a
brief. Where a criterion is named below it is named the way the brief named it.

---

## 1. What the harness is

`cascade_tests.rs` replaces exactly one thing: the five CLI processes. Nothing
else is stood in for.

| Real component | In the harness |
| --- | --- |
| `swarm::parse_envelopes` | the real function, on realistic PTY text |
| `swarm::make_message` | the real function, real senders, real roster |
| `swarm::undelivered_recipients` / `ready_for_delivery` | the real functions |
| `preamble::render` + `templates/preambles/*.md` | the real briefings |
| `swarm::assign_handles`, `swarm::board_slug` | the real functions |
| `advance_swarm_blocking`'s poll loop | mirrored: cursor advanced by `parsed.consumed`, sender is the agent whose pane produced the text |
| `advance_swarm_blocking`'s delivery loop | mirrored: `undelivered_recipients` → `ready_for_delivery` → settled → type the block → record the recipient |
| `send_swarm_message` | mirrored field for field |
| The board directories | **real directories and real files**, under a temp working directory |
| The five CLI processes | **simulated** — a `String` per pane standing in for the session capture buffer |
| `session_manager.output_settled(…)` | **simulated** — a `bool` per pane |
| `execute::submission_steps` / the PTY write | **not exercised** — the block is formatted and recorded, not typed into a terminal |

So a statement here about *routing, priority, duplication, loss, or refusal* is
a statement about shipped code. A statement about *a pane* is a statement about
a `String`.

The transcripts are written the way a CLI actually emits output: dim narration
before the envelope, the block painted with CSI colour, an OSC title update in
the middle, prose after it, and — in
`an_envelope_split_the_way_a_pty_delivers_it_is_never_lost` — the whole thing
handed over one byte at a time through the marker region.

---

## 2. Proven deterministically

`cargo test --manifest-path src-tauri/Cargo.toml cascade_tests` — 17 passed,
0 failed.

### 2.1 §2.3.13 — role preambles on spawn

`a_launched_squad_briefs_every_pane_with_something_it_can_act_on`

Each of the five agents is typed exactly one briefing, and each briefing carries
its own handle in bold, the operator's mission verbatim, the envelope protocol,
every teammate's handle in backticks, its own board directory, the shared boards
root, and the supporting context with the URL marked as something the agent must
fetch itself. Role duties are asserted individually: the coordinator is told to
send one `assignment` per task, the builders are told not to edit a file before
one arrives, the scout is told to start without one, and the reviewer is told it
will not see a builder's report.

`handles_are_assigned_from_the_roster_and_are_the_only_name_an_agent_has`

`assign_handles` on the shipped roster produces
`coordinator-1, builder-1, builder-2, scout-1, reviewer-1`. Each agent's internal
id contains no part of its handle, which is what makes the handle the only name
that exists outside ProofStack.

`every_worked_example_in_a_briefing_is_a_message_that_agent_may_send`

The strongest of the preamble tests. The worked examples inside a briefing are
real envelopes, so the real parser is pointed at the briefing itself and every
example it finds is fed to `make_message` as if that agent had written it. For
all five roles: it parses, the bus accepts it, and it is addressed to somebody
other than the reader. The coordinator is shown exactly one `assignment`
example; no other role is shown any.

`every_handle_a_briefing_names_in_prose_is_one_that_resolves`

Every `` `word-1` `` token in every rendered briefing is on the roster. A typo
in a template — "report to `cordinator-1`" — is an instruction to send a message
that is refused whole and never explained, so it fails here instead.

### 2.2 §2.3.14 — the delegation cascade

`the_coordinator_assigns_by_handle_and_each_task_reaches_exactly_that_pane`

The coordinator prints four numbered `assignment` envelopes addressed to
`builder-1`, `builder-2`, `scout-1` and `reviewer-1` by handle. All four are
accepted; each resolves to exactly one internal agent id and it is the right
one; each is queued for exactly that pane and typed into it once; nothing is
queued for the coordinator itself. Every delivered block is headed
`From: coordinator-1` — the handle, which is what makes a reply possible at all.

`a_scout_names_a_real_board_file_and_a_plan_changing_finding_arrives_urgent`

The scout writes a real file into the real board directory ProofSwarm created at
launch, reports it by name, and the name survives into the coordinator's copy and
resolves back to that file on disk, inside the scout's own board directory and
under the shared root. A following plan-changing finding sent with
`"urgent":true` becomes `MessagePriority::High`; the completion note stays
`Normal`.

`builders_report_completion_and_the_reviewer_reports_to_the_coordinator`

Both builders report completion to `coordinator-1` with paths; the coordinator
hands the paths to `reviewer-1`; the reviewer reports a `review_finding` back to
`coordinator-1`. The whole ledger is asserted as an ordered list of
sender/recipients/type/priority.

`a_task_id_the_coordinator_invented_never_costs_it_the_assignment`

A coordinator that writes `relatedTaskIds`, `relatedCriterionIds` and `hopCount`
beside a perfectly good assignment still gets the assignment through; the
invented id is dropped rather than believed. The same test asserts no briefing
contains the string `relatedTaskIds`, so nothing invites it.

`one_invented_handle_costs_the_whole_message_which_is_why_the_briefing_says_so`

An assignment addressed to `builder-1, builder-2, scout-1, builder-3` is refused
whole: none of the three real teammates is told anything, and the refusal is
silent. `"the first builder"` fails the same way. Both are what the protocol now
warns about in as many words, and the test asserts the warning is there.

### 2.3 §2.3.15 — the operator follow-up loop

`an_operator_follow_up_re_delegates_with_no_app_side_special_casing`

The operator messages `coordinator-1` through `send_swarm_message`'s exact
envelope. It arrives headed `From: User`. The coordinator then prints a *fresh*
`assignment` to `builder-1` saying what changed, and it is delivered as a second
block into that pane. No branch anywhere knows this is a second round: the same
`poll` → `make_message` → `deliver` path runs both times.

The coordinator template now says a re-assignment must say what changed rather
than repeat the original wording, because an identical message is suppressed by
the content-hash dedupe and never arrives.

### 2.4 §2.3.16 — idle-aware, per-recipient, deduped, boundary-safe delivery

`a_pane_mid_generation_is_skipped_and_no_poll_ever_delivers_twice`

One message for both builders while `builder-1` is mid-generation. `builder-2`
takes it; `builder-1` is not typed into. Four further polls type nothing at all
— least of all into `builder-2` again. `builder-1` settles, takes it exactly
once, the message flips to `delivered`, and four more polls type nothing. Then
an `all` broadcast with `scout-1` `Exited`: three panes take it, the exited one
is skipped rather than holding the queue, and repeated polls do not re-deliver.

`an_envelope_split_the_way_a_pty_delivers_it_is_never_lost`

The same assignment delivered six ways: whole; cut inside the start marker; cut
mid-JSON; cut inside the end marker; cut at all three; and cut at every byte
across a ten-byte window spanning the start marker. Every one produces exactly
one accepted message, addressed to `builder-1`, typed into that pane once, with
three further polls adding nothing.

`a_malformed_envelope_costs_the_squad_only_itself`

A good envelope, a truncated one, and another good one in a single burst of
output: one counted malformed, two accepted, one block into each builder, and
nothing invented from the fragment.

### 2.5 The whole thing end to end

`the_whole_cascade_runs_from_briefing_to_review` — real output, from
`cargo test … the_whole_cascade_runs_from_briefing_to_review -- --nocapture`:

```
  # from           to                        type                 pri     delivery   subject
  1 coordinator-1  builder-1                 Assignment           Normal  delivered  Task 1 - index.html
  2 coordinator-1  builder-2                 Assignment           Normal  delivered  Task 2 - styles.css
  3 coordinator-1  scout-1                   Assignment           Normal  delivered  Task 3 - brand facts
  4 coordinator-1  reviewer-1                Assignment           Normal  delivered  Task 4 - review
  5 scout-1        coordinator-1             StatusUpdate         Normal  delivered  Task 3 done - brand facts on the board
  6 scout-1        coordinator-1             StatusUpdate         High    delivered  Plan change - the brand page pins a webfont we cannot ship
  7 builder-1      coordinator-1             StatusUpdate         Normal  delivered  Task 1 done - index.html
  8 builder-2      coordinator-1             StatusUpdate         Normal  delivered  Task 2 done - styles.css
  9 coordinator-1  reviewer-1                Assignment           Normal  delivered  Task 4a - review tasks 1 and 2
 10 reviewer-1     coordinator-1             ReviewFinding        Normal  delivered  Review of tasks 1 and 2 - one requirement not met
 11 user           coordinator-1             CoordinatorDirective Normal  delivered  Message from the user
 12 coordinator-1  builder-1                 Assignment           Normal  delivered  Task 5 - the README the review found missing

  12 accepted, 0 refused, 0 malformed envelopes seen
  coordinator-1  briefed once, 6 message(s) delivered into its pane
  builder-1      briefed once, 2 message(s) delivered into its pane
  builder-2      briefed once, 1 message(s) delivered into its pane
  scout-1        briefed once, 1 message(s) delivered into its pane
  reviewer-1     briefed once, 2 message(s) delivered into its pane
```

Round one is split across a poll boundary mid-stream, the way a PTY delivers it.
The scout's board file is a real file. Five further polls after the last message
type nothing.

### 2.6 Partly proven, and how far

| Behaviour | What is proven here | What is not |
| --- | --- | --- |
| §2.2.12 boards | The directory layout is real: `board_slug` names the folder, every per-agent directory is created before anything runs, a written file lands inside the right one, and the name an agent uses in a message resolves back to it. | That the file tree shows them, and that clicking the name in the chat opens the file in an IDE. That is `terminalLinks.ts` and SA-3's feed, neither of which this harness touches. |
| §2.2.11 chat feed | Every message carries sender, recipients, type, priority and timestamp, and `urgent` reaches the feed as `MessagePriority::High` for the red accent to key off. | Anything rendered: bubbles, auto-scroll, jump-to-latest, role glyphs, the 200-message performance target. |
| §2.2.10 operator messaging | The envelope, the handle resolution, the broadcast-excludes-unreachable behaviour. | The target dropdown and the send control. |

---

## 3. Not proven — needs a human at the keyboard

None of the following was executed. Each needs the operator's own signed-in
CLIs, a GUI Tauri window, and their API quota.

1. **Wizard completion.** Screens A/B/C, the `@`-mention path picker, voice
   input, the directory picker, and that **Launch Swarm** starts a run rather
   than routing to an approval surface.
2. **Five real panes spawning.** That `launch_squad` brings up five PTYs in the
   chosen directory, labelled by handle, under the application-wide
   `MAX_TERMINALS = 16` ceiling.
3. **Real briefings reaching real CLIs.** That `execute::submission_steps`
   pastes an ~8 KB briefing into a Claude Code composer and a Codex prompt
   without truncation, without the bracketed-paste guard mangling it, and that
   each CLI treats it as a prompt rather than as a shell line.
4. **That a real model behaves the way the briefing asks.** Everything in §2.1
   proves the briefing *says* the right thing and that what it teaches is
   accepted by the bus. Whether a given model decomposes the mission, addresses
   `builder-1` rather than "the first builder", waits for its assignment, and
   reaches for `urgent` only when the plan changes is a property of the model,
   and it cannot be established without spending quota. **This is the single
   largest unproven claim in the rebuild.**
5. **Real files appearing on disk from real agents.** The harness writes a board
   file itself to prove the layout; no agent produced any artefact. A demo
   directory with an `index.html` in it that a squad actually wrote does not
   exist.
6. **The IDE click-through.** That a path in a chat bubble opens that file.
7. **Quit and relaunch.** That the workspace is restored, the chat history is
   intact, and `restart_squad_agent` brings a pane back and re-briefs it. The
   README already records that a full app restart cannot reattach dead OS PTYs.
8. **Login / trust / permission states.** A first-run CLI asks to trust the
   folder and sits in `NeedsPermission`, where `ready_for_delivery` is `false`
   and every message addressed to it stays queued — correctly, and invisibly.
   How that looks and how long it lasts is a live-run question.
9. **Whether a runtime echoes its briefing.** See finding 3.2.
10. **`output_settled` timing.** The harness's `settled` flag is a boolean; the
    real thing is a 900 ms quiet window against a CLI that streams tokens. That
    a 900 ms gap in a model's output means "not mid-generation" is an
    assumption, not a result.

---

## 4. Findings — reported, not fixed

All three are outside this lane's files (`swarm.rs`, `credentials.rs` and
`lib.rs`'s poll loop). Each has a test pinning the current behaviour so the fix
is visible when it lands.

### 4.1 The redactor removed the file paths the briefings ask agents to send — FIXED

`the_board_path_a_squad_agent_names_reaches_the_agent_it_named_it_to`
· `credentials::tests::the_board_path_a_squad_agent_names_survives_redaction`
· `credentials::tests::a_slash_separated_key_is_still_redacted`

**Severity: high. Fixed by the lead after this lane reported it.**
`make_message` runs `credentials::redact` over the subject and body
(`swarm.rs:820`). `credentials::looks_like_secret` called a word a key when,
with separators stripped out, it was 24+ alphanumerics containing at least one
digit. A file path is exactly that shape once it is long enough — and every
board path carries a digit by construction, because the handle at the end of it
is `scout-1`. So no absolute board path a squad agent named ever reached its
reader; it arrived as `[redacted]`. The one thing every briefing tells an agent
to include was the thing most likely to be silently removed, and the boards
feature quietly did nothing.

`credentials::looks_like_path` now exempts a word with a rooted prefix (`/`,
`./`, `../`, `~/`, a Windows drive) or a trailing extension of eight characters
or fewer. The exemption is deliberately narrow rather than "contains a
separator": an AWS secret access key is base64 and carries slashes too, so it
has neither shape and is still redacted. This lane's template wording — the
short board name and the working-directory-relative path — is kept, so the
redactor and the briefings now agree rather than one compensating for the
other.

### 4.2 Repeated subjects no longer wedge a legitimate correction cycle — FIXED

`a_repeated_subject_with_new_content_is_not_mistaken_for_a_cycle`

**Severity: medium. Fixed.** The old guard treated four uses of one subject as a
loop even when every body advanced the work, then wedged the sender and blocked
the run. Cycle detection now requires the same payload to repeat over the same
pair; it suppresses that payload without changing either agent's status. A
correction may reuse the task title as long as its body changes.

### 4.3 A briefing echoed by its own pane re-entered as a message from that agent — FIXED

`a_briefing_echoed_back_by_its_own_pane_sends_nothing`
· `preamble::tests::the_briefing_typed_into_a_pane_cannot_come_back_as_a_message_from_it`
· `every_worked_example_in_a_briefing_is_a_message_that_agent_may_send`

**Severity: medium, conditional. Fixed — found independently by this lane and
by SA-5, which shipped the fix.** A briefing has to show a complete, valid
envelope or no agent will ever emit one — and a complete valid envelope is
exactly what `parse_envelopes` looks for. ProofStack types the briefing into the
agent's own terminal and then reads that terminal with the same parser, so a
runtime that echoes the paste rather than collapsing it to a
`[Pasted text #1 +N lines]` chip had the agent's own worked example read back as
a message it sent. For the coordinator that was a spurious `assignment` to
`builder-1` — a phantom task in the feed at the exact moment the operator starts
watching the cascade. `parse_between`'s own comment already names "preamble
echo" as a known hazard, so the shape of this was anticipated.

This lane originally judged that no wording could close it and that the fix
belonged in the poll loop. That was wrong in one respect: **leaving the
recipient a placeholder closes it**, and does so regardless of paste timing,
which a cursor advance would not. An echo now resolves to nobody and is refused,
while the delimiters and the JSON shape stay there to copy.

The cost this lane feared — "a placeholder teaches a message the bus refuses" —
is paid for by the surrounding wording, which states that the placeholder must
be replaced and that a message still addressed to it is refused. The
worked-example test was rewritten accordingly: an example must be invalid
exactly as printed, and valid the moment a real handle is substituted. No poll-loop
change was needed, so `advance_swarm_blocking` is untouched.

Whether any shipped runtime actually echoes is item 9 of §3 — a live-run
question. It no longer matters for correctness.

### 4.4 Watched, not tripped

- **Per-agent rate limit.** `MAX_MESSAGES_PER_AGENT_WINDOW = 24` outbound within
  the last 96 messages of the run. The coordinator is the hub and sends the
  majority of a squad's traffic, so it is the one that would reach 24 first. A
  twelve-message cascade is nowhere near it; a long run with several correction
  cycles could be.
- **Broadcasts count against every pair.** The pair limit counts any stored
  message whose recipients *overlap*, so each `["all"]` a coordinator sends
  counts toward its next twelve messages to every individual teammate. The
  protocol now discourages unnecessary broadcasts, partly for this reason.

---

## 5. Preamble changes and the failure each closes

`PREAMBLE_VERSION` 2 → 3, so the change is visible in the stored records.

| Where | Change | Failure it closes |
| --- | --- | --- |
| `protocol.md` | Worked example is a `status_update`, not an `assignment`, and its recipient is a literal placeholder | A builder, scout or reviewer copying the shared example and having its first message refused as a reserved type; and — the stronger reason, found later — an echoed briefing re-entering as a real message from the agent it was typed into |
| `protocol.md` | "Send these fields and no others; a field you invent is discarded" — and no field name beyond the five is mentioned | An agent inventing `relatedTaskIds` because a schema showed it |
| `protocol.md` | "if one name on the list is not on the roster the whole message is refused, and the other agents on it are never told anything" | One hallucinated handle silently costing an entire round of assignments |
| `protocol.md` | Subject "says what *this message* is. Not the task's title: four messages sharing a subject line … is read as a loop and pauses both your queues" | Finding 4.2 |
| `protocol.md` | Paths written relative to the working directory; boards named the short way `handle/file.md` | Finding 4.1 |
| `protocol.md` | "Merely important is not urgent. If everything is urgent, nothing is." | Over-use of `urgent` bleaching the one signal the chat paints red |
| `protocol.md` | "A refused message is not reported back to you" | An agent assuming silence means delivery |
| `coordinator.md` | A worked `assignment` example | The coordinator guessing the shape of the one message the whole cascade depends on |
| `coordinator.md` | "addressed to the single handle that owns it"; "`builder-1` is a valid recipient; 'the first builder' is not, and a message addressed that way is refused whole" | Addressing a description instead of a handle |
| `coordinator.md` | On a follow-up: "A re-assignment is a new `assignment` message saying what changed … an identical message is suppressed as a duplicate and never arrives" | A re-delegation being eaten by the content-hash dedupe |
| `coordinator.md` | "You have no view into anyone else's pane. If a teammate has not messaged you, they have not reported" | The coordinator answering on a teammate's behalf |
| `coordinator.md` | Step 5 now hands reported work to `reviewer-1` with the paths | The reviewer never being triggered — see below |
| `builder.md` | "do not create or edit a single file … if you both act on your own reading of it, the squad gets two half-implementations of the same thing and neither of you knows" | A builder starting before its assignment arrives |
| `builder.md` | "You cannot hand work to the other builder — only `coordinator-1` may assign — so ask it to instead" | A builder trying to delegate and its message being refused with nothing said |
| `builder.md` | Report lists every file by working-directory-relative path | Finding 4.1, and a report the coordinator cannot pass on |
| `scout.md` | "An `assignment` from `coordinator-1` may arrive while you are already working. It narrows what to look at; it is not a reason to throw away what you have found" | The scout discarding its work when the coordinator's assignment lands |
| `scout.md` | "A progress note sent urgent teaches the squad to ignore the next real one" | Over-use of `urgent` |
| `reviewer.md` | **"You will not see a builder's completion report: builders report to `coordinator-1`, and you are not a recipient of that message."** Names its real trigger and tells it to ask rather than review on a guess | The reviewer sitting idle for the entire run waiting for a message it is not addressed on. This was a genuine hole in the topology, not a wording nit |
| `reviewer.md` | `correction_request` to the builder with `coordinator-1` on the same message | The coordinator marking a task done that the reviewer had rejected |
| `preamble.rs` | No handle is interpolated into a worked example at all | An example naming a real teammate is a valid envelope, so a pane echoing its own briefing sends it. The `{{example_recipient}}` token this lane added was removed for that reason |

---

## 6. Reproducing this

```
export PATH="$HOME/.cargo/bin:$PATH"
cargo test --manifest-path src-tauri/Cargo.toml cascade_tests
cargo test --manifest-path src-tauri/Cargo.toml \
  the_whole_cascade_runs_from_briefing_to_review -- --nocapture
```

Gates on this branch, all clean:

| Gate | Result |
| --- | --- |
| `cargo test` | 611 passed, 0 failed, 5 ignored (585 before this lane; the audit fixes added the rest) |
| `cargo clippy --all-targets --all-features -- -D warnings` | clean |
| `cargo fmt -- --check` | clean |

The hardened parser tests named in `SWARM_CONTRACT.md` §3.4 — partial-tail
retention, per-recipient delivery tracking, unreachable-recipient exclusion,
content-hash dedupe, ANSI stripping, marker stripping — are untouched and still
pass.
