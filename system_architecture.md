# ProofStack architecture state

## CLI account profiles

Settings can create multiple named sign-in profiles for CLIs with a documented
relocatable config home. Codex uses `CODEX_HOME`; Claude Code uses
`CLAUDE_CONFIG_DIR`. ProofStack creates and selects directories but never reads
or copies their credentials. Profile creation runs the vendor's fixed login
command directly in the isolated directory, and activation only changes future
launches—already-running processes keep the environment they started with.

## Dashboard token activity cache

`App.tsx` owns one `useTokenActivity` controller for the lifetime of the
desktop application shell. It starts the native local-history scan before the
Dashboard route opens, then keeps that completed snapshot stable while the user
visits other ProofStack routes. A later scan only starts when the user clicks
Dashboard's `Refresh data` button. Refresh is single-flight, so repeated clicks
cannot overlap an expensive filesystem scan. Route changes do not unmount the
controller or cancel its in-progress scan.

The native collector keeps a process-local parsed-record cache keyed by each
history file's size and modification time. Unchanged Claude, Codex, and Gemini
files are not reparsed, and the OpenCode database cache also watches its SQLite
WAL sidecar. Directory traversal still detects new or removed sessions, and a
changed file is reparsed before the next snapshot is returned.

The native token collector exposes only installed CLIs with explicit,
provider-owned history adapters: Claude Code, Codex CLI, Gemini CLI, and
OpenCode. Generic executables discovered on `PATH` are launch candidates, not
token providers, and never appear on the Dashboard. The UI derives its 30-day
trend and 365-day local-calendar heatmap from the same native records; it does
not estimate usage from prompts or transcript length.

## Remote Access pairing UI

The Settings surface owns the `RemoteAccess` page. It reads and changes the
existing persisted remote setting through `remote_access_status`,
`remote_access_enable`, and `remote_access_disable`; relay connectivity is
shown from the controller's real `online` flag. Pairing uses the existing
`remote_access_create_pairing` path. The local Tauri boundary returns the
relay's `credential` and authoritative `expiresAt`, and the renderer combines
those with the persisted `deviceId` and `relayUrl` into the documented QR JSON.

The QR credential stays in React memory only, is rendered locally with
`qrcode`, and is cleared on close or expiration. The relay currently does not
emit a desktop-side pairing-consumed event or expose paired-device listing and
revocation, so the UI does not claim success or fabricate a devices list.

## Agent Mode presentation contract

Agent Mode uses a compact two-tier desktop header, a bounded inner chat rail,
and a centered 920px conversation measure at wide window sizes. New chats show
one large prompt and the native composer without decorative cards or suggestion
chips. Active chats keep user messages on a raised surface and assistant output
on the page itself. These presentation rules are scoped under `.agentpg` so the
larger Agent chat scale does not alter workspace, swarm, or manager chats.

## Agent Mode computer use

Computer use is a host capability, not a Plugins catalog row. When enabled in
Settings and both Accessibility and Screen Recording are granted to
`com.proofstack.desktop`, ProofStack spawns an embedded `cua-driver serve`
daemon as a direct child (`CUA_DRIVER_EMBEDDED=1`) and injects only an MCP
proxy (`cua-driver mcp --embedded --socket …`) into Agent Mode launches.
Agent CLIs never spawn `serve`. Workspace, swarm, and summary launches omit
it. Remote-relay turns omit it unless “Allow remote computer use” is on.
Per-agent opt-out lives on the Agent record. Stop ends the shared cua session.

## Agent Mode native chat boundary

Agent Mode is a ProofStack-owned chat surface, never an embedded terminal.
Claude Code runs through its resident stream-JSON pipe adapter; Codex CLI and
OpenCode run one documented headless JSONL process per turn through the shared
`agent_chat` runner. The renderer receives provider-tagged protocol lines and
completion records, normalizes them into user/assistant/tool/usage/error events,
and persists each provider's continuation id with the chat.

Provider stderr and nonzero exits become visible inline errors. An explicit
stop kills only that chat's current child and returns the transcript to idle.

Each `AgentChat` record also owns the bounded, serializable transcript snapshot.
The Claude, Codex, and OpenCode parsers hydrate from that snapshot, continue
event ids after its last event, and write updated snapshots through the existing
agent-chat localStorage path. Restored in-progress output is settled so reopening
the app never presents an orphaned turn as still running.
Agent creation and provider switching expose only detected CLIs with a native
adapter (currently Claude Code, Codex CLI, and OpenCode); terminal-only and
custom CLIs remain available in terminal products but cannot enter Agent Mode.
Rust rejects PTY requests at the Agent-session command boundary, so renderer
changes cannot reintroduce provider TUI chrome as a fallback.

## One desktop application, two product modes

ProofStack remains one Tauri 2 binary and one React application. History routes are `/`, `/proofspace[/workspaceId]`, and `/proofswarm[/swarmId]`. ProofSpace retains the existing visible multi-terminal workspace. ProofSwarm adds an isolated coordinated-run surface; it is not a second repository, process host, or Tauri application.

Both modes reuse canonical project records, runtime detection, the Rust `portable-pty` session manager, detached xterm retention, allowlisted verification commands, credential redaction, and the atomic versioned JSON workspace store. `App.tsx` owns runtime sessions above either route. Route changes unmount a view but do not call stop, so live ProofSpace and ProofSwarm PTYs keep running and their xterm instances retain scrollback.

## Commander and immutable approval

ProofSwarm calls the existing conversational Manager planner Commander. It reuses bounded project inspection, request classification/refinement, blocking clarifications, smallest-useful-team sizing, dependency graphs, acceptance/proof criteria, runtime/model routing, and prompt generation. ProofSwarm alone appends the delimited structured message/report contract; ProofSpace prompts keep their established human report format.

Every approved `SwarmProposalRecord` is an immutable request/graph snapshot with exact proposal and prompt versions. Rust rejects stale, duplicate, cross-mode, cross-project, or unanswered approvals. Launch rechecks those versions and the prepared Git base before starting anything.

## Milestone 2: Git isolation

Writable assignments receive generated branches and worktrees under:

`<app-data>/proofswarm/worktrees/<workspace-short>/<task-short>`

This keeps generated checkouts outside the primary checkout and bounds orphan discovery. Branches use the Rust-generated form `ps/<workspace-short>/<task-short>-<safe-slug>`. Raw renderer/agent paths, branches, Git argv, and writability claims are never accepted.

`worktrees.rs` canonicalizes containment, resolves symlinks, records the exact base commit, requires an exact-HEAD acknowledgement for a dirty primary checkout, creates worktrees transactionally, rolls back partial creation non-forcibly, and preserves unmerged branches. Cleanup never resets, stashes, cleans, force-removes, rewrites, or discards dirty work. Orphans are discovered read-only and require an explicit archive/delete action.

Short path identities retain both the beginning and end of long generated IDs. This keeps sibling task suffixes distinct even when every task shares the same Manager request prefix; a real-Git regression test covers that collision class.

The Git surface is fixed internally: repository/head/status inspection, branch existence, worktree list/add/non-forced remove, diff inspection, ancestor checks, safe merge, first-parent commit inspection, additive revert, and merged-branch deletion. There is no generic Git command endpoint.

## Milestone 3: visible worker launch

`launch_swarm` binds a run to the approved proposal, prompt versions, prepared worktrees, target branch, and base commit. It reuses the existing runtime executable/model allowlists, environment minimization, PTY manager, paste-safe submission steps, title sanitization, output subscriptions, and application-wide 16-session hard cap. Rust chooses cwd, argv, title, role, runtime, model, branch, and task identity.

Workers are visible xterm panes. Readiness states include launch, ready, working, login/trust/permission pause, exit, wedge, failure, and stop. Login/trust/permission output stays visible in xterm but retained capture is immediately cleared and paused. Only the user can interact with the live terminal and explicitly resume capture. Dispatch is idempotent through `promptDispatchedAt` plus exact prompt-version binding; exit or quiet output never verifies a task.

## Step 7: full-screen product flow

ProofSwarm uses an original graphite full-screen setup and run surface informed by the supplied visual references. Direct Squad setup collects a fixed five-agent roster, shared mission, real recorded Git directory, optional project-relative context paths and URLs, and a persisted swarm name. It launches straight into the graph/chat/terminal workspace; proposal-driven swarms still restore into their authoritative Manager, workspace, launch, or live-run stage after navigation or restart.

The live surface has Run, Terminals, Messages, Verification, and Proof views. Nodes and terminal panes come only from persisted backend agent/session records. The Messages view shows the complete typed timeline, including user-to-agent directives and expandable structured envelopes. A Home control allows switching modes without stopping owned PTYs.

## Milestone 4: task engine and message bus

`swarm.rs` owns task/run/agent/message state. React and terminal text cannot assign statuses. Roots dispatch only after the PTY is ready; downstream tasks unlock only when every dependency is independently `verified`.

Agents communicate only through JSON envelopes between `<<<PROOFSWARM_MESSAGE>>>` / `<<<END_PROOFSWARM_MESSAGE>>>`. Completion claims use the corresponding `PROOFSWARM_REPORT` delimiters. Rust binds sender identity to the originating session, validates same-swarm recipients and references, reserves coordinator and verification message types, strips controls, redacts secret-shaped text, caps sizes/hops/task budgets, deduplicates, rate-limits agents and pairs, and detects ping-pong loops. Limit trips wedge the sender, block the run, and surface an escalated timeline record. Messages persist before safe-point PTY delivery; high-priority deliveries escalate after 30 seconds without acknowledgement. The UI exposes the complete filterable timeline and structured record for every message.

## Milestone 5: evidence-based verification

A completion report is a claim tied to a session, assignment, and prompt version. It moves work only to `awaiting_verification`. The engine derives versioned criteria from the approved proof requirements and existing trusted project-command detection, then runs allowlisted build/test/lint/typecheck recipes in the assignment worktree.

The mandatory diff inspection compares the claimed file list with the committed Git diff, rejects out-of-scope/protected changes, out-of-tree symlinks, and secret-shaped additions, and verifies a specific commit. Required unavailable/manual criteria block until the user explicitly confirms or rejects the evidence. Failed checks create cited, bounded correction requests. Historical criteria remain persisted when a retry creates a new required set. New commits de-verify the task and block downstream dependents. Only the engine emits `verification_result` messages.

## Milestone 6: integration, rollback, and proof

Only tasks verified at their current exact commits may enter integration. Rust computes topological order, creates a dedicated integration worktree/branch, and merges generated assignment branches without automatic conflict strategies. Conflicts and post-merge failures stop. After the user resolves and commits in the integration worktree, `continue_swarm_integration` proves the verified branch is an ancestor, continues in order, and reruns detected build/test checks.

Final approval shows the redacted integrated diff and verification summary. The primary target must still be clean and at its recorded pre-integration commit; the only target update is an explicit `--ff-only` merge. Rollback never rewrites refs: while the target still equals the recorded post-integration commit, ProofSwarm walks the integration first-parent history and creates additive revert commits.

Proof export writes `<app-data>/proofswarm/proofs/<run-id>/README.md` and `proof.json`. It is assembled from persisted records: original request, clarifications, every proposal version, exact proposal prompts and versions, roster/routing, task histories, full messages, claims, all current and historical criteria, confirmations, worktree/base/head records, per-branch diffs, final integrated diff, merge/rollback data, and Manager audit events. Capture-time redaction is followed by a final recursive JSON redaction pass with a redaction log. A run closes only after terminal task states, terminal integration, and package creation.

## Workspace dock: editor, browser, canvas

`files.rs` is the editor's jail. The renderer sends a project id and a
project-relative path; Rust rebuilds it against the recorded project root,
canonicalizes, and proves containment before any read or write. Canonicalizing
is what makes this hold against symlinks — a link inside the project pointing
at `/etc` resolves outside the root and is refused exactly like `../` is. Reads
are capped at 2 MB and refuse binary content; writes carry the timestamp the
buffer was opened with and are refused when the file moved on, so an agent's
work in the same checkout is never silently overwritten. Deletion is one file
or one already-empty folder, never recursive. Attachments keep only the final
component of the source name and are rebuilt under `.proofstack/attachments/`.

`browser.rs` owns a single child webview. Only `http`/`https` addresses are
accepted. The design tool injects a picker with `eval` and collects the
selection with `eval_with_callback`; the page is never granted ProofStack's
IPC, so a browsed site has no callable surface into the app. Selections are
parsed defensively, size-bounded, stripped of control characters, and used only
as text in a prompt the user reads before sending. The webview floats above the
HTML rather than flowing with it, so the renderer pushes its rectangle down on
every layout change and moves it off screen when its tab is not showing.

Because a child webview requires it, `tauri` is built with the `unstable`
feature. Nothing else in the app depends on that feature.

## Notifications and navigation

Completion is not claimed. `notifications.ts` reports only that a pane produced
output and then went quiet, and the UI says the pane is *waiting* — consistent
with the rest of ProofStack, where a quiet or exited terminal never verifies
anything. Timing is observed from the output stream without retaining a byte of
it. The watcher lives above the routed views so a pane going quiet in one
workspace is reported while another is on screen, and jump-to-pane opens that
workspace before focusing the pane. The `⌘K` palette reaches only what is
already reachable by clicking and starts no session.

## Persistence and recovery

Workspace schema version 14 adds worktrees/dirty acknowledgements, runs/tasks/agents, messages/claims, verification/confirmations, and merge/proof records in additive serde-defaulted migrations. Existing ProofSpace collections remain untouched. Live OS processes are retained across in-app route changes, not resurrected after a full application process exit; persisted swarm/worktree state and orphan discovery make the interrupted run inspectable and recoverable without blind deletion.

## Provider connections, OAuth, and the tool registry

Plugins (connected providers) are audited per vendor in `docs/PLUGIN_AUTH_AUDIT.md`; no endpoint or scope is invented. Connection state lives in `<app-data>/plugins/state.json` (atomic writes) and carries no secret — only that one exists, its status, an optional account label, and an optional token expiry. Secrets live only in the macOS keychain under the plugin credential namespace.

Two sign-in worlds coexist and never fake each other:

- **CLI-managed sign-in** — for hosted MCP providers whose OAuth runs inside the agent CLI. ProofStack registers the confirmed endpoint and injects it into the CLI's MCP config at launch (`plugins::launch_injection`); the provider's own page performs sign-in. ProofStack stores nothing for these.
- **ProofStack-owned OAuth** (`oauth.rs`, `oauth_session.rs`) — authorization-code flow with state + PKCE, a loopback redirect listener, code exchange, refresh, and revocation. Configuration comes exclusively from `PROOFSTACK_OAUTH_<PROVIDER>_*` environment variables (see `.env.example`); an unconfigured provider reports `UNVERIFIED — CONFIGURATION REQUIRED` and keeps its manual path. Access and refresh tokens go straight to the keychain; codes, tokens, and client secrets are never logged and never cross into the renderer.

Connection status is always the *effective* status (`plugins::effective_status`): a stored `Connected` record is corrected to `Expired` (token past expiry minus skew), `ReauthorizationRequired` (catalog method changed), or `Error` (keychain secret missing) before anyone acts on it. Launch injection, the renderer view, and the tool registry all read this one derivation, so they cannot disagree.

The central tool registry (`tools.rs`) answers "what may this agent do right now" from real state: a provider contributes tools only when its effective status is `Connected`, the runtime is MCP-capable, and the provider is assigned to that agent (`plugins::agent_is_authorized` — the single rule shared by discovery and execution). Discovery speaks real MCP `tools/list` (streamable HTTP or stdio); execution speaks real `tools/call` with timeouts, re-checks authorization at call time, and redacts errors before they leave the module. A disconnect removes the keychain entries and the record, which immediately removes the provider's tools from both launch injection and the registry.

The renderer receives metadata only: connection views, OAuth status (`pending`/`completed`/`failed` with no secret fields), tool definitions, and redacted tool outcomes. `src/lib/api.ts` is the typed boundary; no token-bearing type crosses it.

Hosted MCP plugins whose audited flow is `authorize` (no pasted key, code, or OAuth client secret) start that ProofStack-owned flow from the row's **Authenticate** button. The native layer discovers the vendor's authorize URL, opens it in the default browser, and completes the grant on the loopback callback. Plugins that still require a key, PAT, client ID/secret, database password, or a BYO endpoint keep their existing form.

## Remote Relay V1

The remote transport is an opt-in outbound connection owned by
`remote/relay_client.rs`. Its only backend dependency is `RemoteApi`; it never
invokes a Tauri command or creates an agent process. A bounded EventHub
subscription is independent from the existing Tauri subscriber, and the
relay client adds WSS authentication, reconnect backoff/jitter, heartbeat,
bounded queues, and a bounded duplicate-id cache for mutating requests.

Remote identity is an opaque persisted `desktop_<uuid>` plus a 256-bit device
secret stored in the existing OS credential boundary. The secret is never in
workspace JSON, React state, logs, or wire DTOs. `remote_access_enabled`
defaults false; the development environment opt-in persists its setting and
the registered Tauri enable/disable/status/pairing commands are the temporary
control surface.

Cloudflare has one Hibernation Durable Object per device id. It stores only
hashed device/pairing/client credentials, connection timestamps, pending
request routes, and a bounded replay buffer with monotonically increasing
event sequences. `ping` and `desktop.status` are relay-local. Project/session
requests are authenticated, desktop-scoped, allowlisted, and forwarded to
the desktop's `RemoteApi`. Ambiguous `session.message.send` disconnects are
never retried. A stale replay cursor returns `resync_required` so a future
mobile client can retrieve current state/history.

## Subscription access and the website contract

The desktop app is Pro-only. Its session boundary is `GET /api/desktop/session`
in the companion website: Supabase verifies the bearer token and supplies the
RLS-protected `profiles.full_name`, while the existing Stripe plan service
supplies the live `plan` and billing `interval`. The checkout prices use the
same website source: `$20/month`, or `$15/month billed annually` (`$180/year`).

Only an exact verified `plan: "pro"` unlocks the app. The desktop never treats a
cached Pro answer as sufficient: an unavailable or malformed live check keeps
the paywall closed and a failed refresh relocks an already-open session. Older
stored sessions remain readable with a missing interval and are revalidated
before access. The sidebar account label is the verified profile name followed
by `Pro` only while that live plan is active; otherwise it shows `Free`.

## Skills installation and CLI compatibility

The Skills page accepts a public GitHub repository, skill-folder, or `SKILL.md`
URL. The renderer sends only the URL and the persisted `defaultAgentId`; Rust
validates the GitHub host/path, clones with a fixed argument list, requires one
bounded readable `SKILL.md`, and never executes downloaded files.

The selected default agent is the first install target. ProofStack also copies
the skill into the shared `~/.agents/skills` folder, Claude Code's
`~/.claude/skills`, Codex's `~/.codex/skills`, and conventional skill folders
for other detected CLI runtimes. On runtime detection, existing valid skills
are copied only into missing compatibility folders, so a user's existing
agent-specific folder is never overwritten. The native catalog remains the
source of truth for what is discoverable.

## Desktop update delivery

The Tauri updater is initialized in the native builder with the process plugin
for post-install restart. `bundle.createUpdaterArtifacts` makes signed update
bundles, while `plugins.updater` pins the release feed and public verification
key in the shipped app. The private signing key never enters the repository;
the release workflow reads it only from GitHub Actions secrets. The React shell
checks the feed after launch and keeps update installation behind an explicit
operator action. Placeholder feed/key values are rejected by
`npm run release:check` so a release cannot silently ship without a working
update path.
