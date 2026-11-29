# SWARM_CONTRACT.md — the shared model for the ProofSwarm v2 rebuild

Lead-owned. Every lane codes against this and does not change it unilaterally.
If a lane needs a change here, it reports back rather than editing.

Ground rules from `PROOFSWARM-PLAN.md` §1 apply verbatim to every lane:
existing `styles.css` tokens, React hooks state, Rust store. No Tailwind, no
Zustand, no new styling system. No HTTP client in the
binary. `MAX_TERMINALS` is 16 (a 4x4 grid). The envelope marker stays
`<<<PROOFSWARM_MESSAGE>>>`.

---

## 1. The squad

A squad is exactly five agents with fixed roles. The preset is the shipped one;
the shape is data so a different roster is a data change later.

| Handle | Role | Count |
| --- | --- | --- |
| `coordinator-1` | Coordinator | 1 |
| `builder-1`, `builder-2` | Builder | 2 |
| `scout-1` | Scout | 1 |
| `reviewer-1` | Reviewer | 1 |

**Handle** is the agent's identity everywhere a human or an agent names it:
`<role-slug>-<1-based index within that role>`. Lowercase, ASCII, stable for the
life of the run. Handles — never internal ids — appear in preambles, in chat
labels, in the target dropdown, and in `recipientAgentIds` as agents write it.

### Role enum

`ManagerRole` (`src-tauri/src/manager.rs:95`) gains two variants:

```rust
pub enum ManagerRole {
    Coordinator,   // NEW — serialises as "coordinator"
    Planner,
    Researcher,
    Scout,         // NEW — serialises as "scout"
    FrontendBuilder,
    …unchanged…
}
```

Additive only, so stored records still deserialise. `label()` gains
`Coordinator => "Coordinator"` and `Scout => "Scout"`. `writes_files()` is
`false` for both. Every other `match` on `ManagerRole` must be updated —
`cargo build` will list them.

---

## 2. Persisted record changes

All new fields are `#[serde(default)]` so existing state files load unchanged.
That is the migration; no rewrite pass is needed, and the corruption-safe read
path is untouched.

### `SwarmAgentRecord` (`swarm.rs:121`) gains

```rust
/// `coordinator-1`. Stable identity used in preambles, chat and addressing.
#[serde(default)]
pub handle: String,
/// Absolute path to this agent's board directory. Empty for pre-v2 records.
#[serde(default)]
pub board_dir: String,
```

### `SwarmRunRecord` (`swarm.rs:74`) gains

```rust
/// The directory every agent in this run was spawned in.
#[serde(default)]
pub cwd: String,
/// `<cwd>/.proofstack/swarm/<slug>/boards`. Empty for pre-v2 records.
#[serde(default)]
pub boards_root: String,
/// The operator's mission text, verbatim, as given to the agents.
#[serde(default)]
pub mission: String,
/// Supporting context the operator attached.
#[serde(default)]
pub context_items: Vec<SwarmContextItem>,
```

`proposal_id`, `proposal_version` and `manager_request_id` become
`#[serde(default)]` `String`/`u32` — a direct squad has no proposal. Empty
string means "not from a proposal".

### New record

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmContextItem {
    /// "path" | "url"
    pub kind: String,
    /// Project-relative path, or the URL as typed.
    pub value: String,
}
```

URLs are **passed to agents as text**. The binary never fetches one.

---

## 3. Message bus changes

### 3.1 Handles are valid recipients

`make_message` resolves each entry of `recipient_agent_ids` as **either** an
internal agent id **or** a handle, case-insensitively, and stores the canonical
internal id. An entry matching neither is still rejected. `"all"` and
`"everyone"` resolve to every agent in the run except the sender.

This is what lets an agent address `builder-1` without ever seeing an
`agt_…` id.

### 3.2 Urgent

`MessageEnvelope` gains:

```rust
#[serde(default)]
pub urgent: bool,
```

`urgent: true` maps to `MessagePriority::High`. An explicit `priority` still
works and wins if both are present. Preambles document `urgent` only.

### 3.3 The coordinator may delegate

`swarm.rs:581-591` currently rejects `Assignment`, `CoordinatorDirective`,
`ShutdownRequest` and `VerificationResult` from every agent sender. Relax to:

- an agent whose `role == ManagerRole::Coordinator` **may** send `Assignment`
  and `CoordinatorDirective`;
- `VerificationResult` and `ShutdownRequest` stay reserved for the service —
  no agent declares its own work verified or shuts the swarm down.

Everything else about `make_message` is unchanged: subject/content limits in
characters, marker stripping, credential redaction, per-agent and per-pair rate
limits, non-wedging repeated-payload cycle suppression, and recipient-aware
content-hash dedupe.

### 3.4 What must not regress

The hardened parser semantics are load-bearing and their tests must keep
passing verbatim wherever the code moves: poll-cursor partial-tail retention
(`parse_envelopes` → `consumed`), per-recipient delivery tracking
(`undelivered_recipients` / `delivered_recipient_ids`), unreachable-recipient
exclusion (`can_receive` / `ready_for_delivery`), recipient-aware dedupe,
ANSI-aware markers, and the
marker-stripping that stops a delivered body re-entering as a forged envelope.

---

## 4. Preamble templates

Files, not inline strings. `src-tauri/templates/preambles/`:

```
protocol.md      shared: marker format, fields, urgent, valid recipients, boards
coordinator.md   decompose → assign by handle → track → re-delegate → report
builder.md       execute assigned task, create real files, report what/where
scout.md         research, post board report, message coordinator (urgent if plan-changing)
reviewer.md      review builder output against the mission, report to coordinator
```

Loaded with `include_str!` so they compile in — nothing is read from disk at
runtime, matching the existing "fixed at compile time" boundary.

Placeholders, substituted by simple string replacement:

| Token | Meaning |
| --- | --- |
| `{{handle}}` | `builder-1` |
| `{{role}}` | `Builder` |
| `{{mission}}` | operator's mission text, verbatim |
| `{{roster}}` | one line per teammate: `coordinator-1 — Coordinator (Claude Code)` |
| `{{board_dir}}` | this agent's board directory, absolute |
| `{{boards_root}}` | the shared boards root |
| `{{cwd}}` | the working directory |
| `{{context}}` | rendered supporting-context list, or `none` |
| `{{protocol}}` | the whole of `protocol.md` |

A template version constant travels with them so a prompt change is visible in
records: `pub const PREAMBLE_VERSION: u32 = 2;`

---

## 5. Boards

```
<cwd>/.proofstack/swarm/<slug>/boards/<handle>/
```

`<slug>` is the swarm name lowercased, non-alphanumerics collapsed to `-`,
trimmed, capped at 48 chars, falling back to the run id when empty. Rust
creates every directory at launch, before any PTY starts, and refuses a path
that escapes `cwd` using the existing `validate_project_path` check.

Board files are ordinary files in the checkout, so the existing file tree shows
them with no change.

---

## 6. IPC surface (lead writes the TS side; SA-1 writes Rust)

```ts
// src/lib/api.ts
export function launchSquad(
  workspaceConfigurationId: string,
  spec: SquadLaunchSpec,
): Promise<SwarmDashboard>;

export function searchProjectPaths(
  projectId: string,
  query: string,
  limit: number,
): Promise<string[]>;

export function restartSquadAgent(
  workspaceConfigurationId: string,
  agentId: string,
): Promise<SwarmDashboard>;
```

```ts
// src/types.ts
export interface SquadMemberSpec {
  role: "coordinator" | "builder" | "scout" | "reviewer";
  runtimeId: string;          // "claude-code" | "codex-cli" | …
}

export interface SwarmContextItem {
  kind: "path" | "url";
  value: string;
}

export interface SquadLaunchSpec {
  name: string;
  cwd: string;                // absolute, validated in Rust
  mission: string;
  contextItems: SwarmContextItem[];
  members: SquadMemberSpec[]; // ordered; handles assigned by role occurrence
}
```

`SwarmAgentRecord` gains `handle: string` and `boardDir: string`.
`SwarmRunRecord` gains `cwd`, `boardsRoot`, `mission`, `contextItems`.
`AgentMessage` is unchanged on the wire.

Tauri command names, snake_case: `launch_squad`, `search_project_paths`,
`restart_squad_agent`.

`search_project_paths` is bounded: it walks the recorded project root, skips
`.git`/`node_modules`/`target`/`dist`, caps at 20 000 entries visited and
`limit` results, and returns project-relative forward-slashed paths. It is the
only new read command; the wizard's `@`-picker is its only caller.

---

## 7. Launch, in order

`launch_squad` does exactly this, and fails atomically before spawning anything
if any step fails:

1. Validate the workspace is ProofSwarm and no live run exists.
2. Validate `cwd` — absolute, exists, a directory, inside a recorded project.
3. Validate `members` — exactly the Squad shape, every `runtimeId` in the
   catalog and detected as ready.
4. Assign handles by role occurrence order.
5. Create the run record, boards root, and every per-agent board directory.
6. Create one `TerminalConfiguration` per agent, `display_name` = the handle.
7. Spawn one PTY per agent **in `cwd`** — not a worktree.
8. Mark agents `Launching`. `advance_swarm` dispatches each agent's preamble
   once its pane settles, exactly as it already dispatches task prompts.

No proposal, no approval, no worktree preparation is required or consulted.

## 8. What the UI may assume

- `dashboard.agents[].handle` is always populated for a v2 run.
- `dashboard.run.status` is `launching` until every agent has left `Queued`,
  then `running`. "Swarm connected" = every agent in `Ready`/`Working`.
- `dashboard.messages` is the whole feed, oldest first after
  `orderedMessages()`. Sender `null` + `userOrigin: false` is **ProofSwarm
  itself** speaking, not the coordinator.
- Role identity in the UI is carried by **label + glyph + role colour**. The
  five `--role-*` tokens at the top of `styles.css` are a bounded exception to
  the one-accent rule, added on the operator's instruction: five handles that
  differ by one character are not tellable apart in a live feed. They are used
  in ProofSwarm's graph and chat only, never for state. `urgent` messages still
  use the existing `--state-error` /`--error-soft` / `--error-line` tokens, and
  the accent still means what it means everywhere else.

## 9. File ownership while lanes run in parallel

| Path | Owner |
| --- | --- |
| `src-tauri/**` | SA-1 |
| `src-tauri/templates/preambles/**` | SA-4 (SA-1 creates placeholders) |
| `src/components/proofswarm/SquadWizard*.tsx`, `src/workspace/squadWizard*.ts` | SA-2 |
| `src/components/proofswarm/SquadWorkspace*.tsx`, `src/components/proofswarm/ChatFeed*.tsx`, `src/workspace/squadChat*.ts` | SA-3 |
| `src/types.ts`, `src/lib/api.ts`, `src/pages/ProofSwarm.tsx` | **Lead only** |
| `src/styles.css` | SA-2 and SA-3 append to their own clearly-marked block; lead merges |

No lane edits a file another lane owns. A lane that believes it must, stops and
reports instead.
