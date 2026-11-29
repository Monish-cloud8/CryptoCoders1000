# FlagForge AI

> **Toggle Wars (Flagsmith hackathon):** this repo also contains **Flagsmith Lab** (Track 03: self-hosted Flagsmith + zero-change experiment preflight + a GitHub Action, in [`lab/`](lab/README.md)), the **`flagsmith-experiment` Agent Skill** (Track 04, [`skills/flagsmith-experiment`](skills/flagsmith-experiment/SKILL.md)), and a **Flagsmith** agent persona in FlagForge AI. Start at **[TOGGLE_WARS.md](TOGGLE_WARS.md)**.

FlagForge AI is one Tauri 2 desktop application with two modes:

- **ProofSpace** — the existing visible multi-terminal workspace for Claude Code and Codex CLI sessions.
- **ProofSwarm** — a squad of five agents in five visible terminals, working one mission in one folder, with every message they send each other in a live feed.

## Download FlagForge AI

Download the desktop installer from [CryptoCoders1000 Releases](https://github.com/Monish-cloud8/CryptoCoders1000/releases). FlagForge AI opens directly to the workspace. You can use the desktop app without a FlagForge AI account or subscription. Connect an AI provider or a local agent CLI when you need it.

## Routes and session preservation

- `/` — two-choice home
- `/proofspace[/workspaceId]` — ProofSpace setup or saved terminal workspace
- `/proofswarm[/swarmId]` — the squad wizard, or the squad at work

Routes use the History API without another router dependency. Switching modes never stops a runtime session. Session ownership and detached xterm instances live above the routed views, preserving running PTYs and scrollback while another mode is visible.

## ProofSwarm flow

A squad is five agents with fixed roles — one Coordinator, two Builders, a
Scout and a Reviewer — each running the CLI you chose for it, all in one
folder. There is no proposal to approve and no worktree to prepare: a squad is
approved by launching it.

1. **Roster.** Pick the squad, then a CLI per role. A CLI that is installed but
   not signed in stays in the dropdown saying so, rather than being chosen for
   you or silently dropped.
2. **Mission.** One brief for the whole squad. `@` opens a path picker and the
   accepted path is written into the text, because the mission reaches the
   agents verbatim. Supporting context takes file paths *and* URLs — a URL is
   handed over as text for the agents to fetch with their own tools; the binary
   makes no network call.
3. **Directory, name, Launch.** The folder comes from the OS picker or a
   recorded project, never a typed path. Launch spawns five PTYs in it.
4. **Watch.** Each agent gets a role preamble naming it (`builder-1`), the
   mission, the roster it can address, the message protocol and its board
   directory. The Coordinator decomposes the mission and assigns numbered tasks
   to teammates *by handle*; work and completion reports flow back through the
   same bus. Every message appears in the chat feed as it is parsed from PTY
   output.
5. **Direct it.** The composer sends to one agent or all of them. A follow-up
   to `coordinator-1` makes it re-assign the affected tasks — that emerges from
   the preamble and the bus, with no app-side special casing.

Agents write reports to shared boards under
`<cwd>/.proofstack/swarm/<name>/boards/<handle>/`. A board file named in the
feed is clickable and opens in the dock's editor.

Delivery is idle-aware: a message is never typed into a pane mid-generation, is
tracked per recipient so a busy pane cannot make it re-arrive in one that
already took it, skips panes that can never receive again, and is suppressed if
the same content was just sent.

The gated path — a Commander proposal, per-task Git worktrees, independent
verification of completion claims, topological integration behind an explicit
merge approval, and the redacted proof package — remains implemented in Rust
and covered by its tests, but is no longer what the ProofSwarm surface drives.

## The workspace dock

A ProofSpace workspace splits its area between the terminal grid and a dock on
the right (`⌘J`, or the Dock button in the toolbar). The dock never covers the
panes — the point of it is watching an agent work while reading what it is
working on.

- **Code** — a file tree and editor over the same checkout the agents are in.
  Paths crossing IPC are project-relative and rebuilt against the recorded
  project root in Rust, so the editor cannot reach outside the project; a
  symlink pointing out of it fails the same check as `../`. Saving sends back
  the timestamp the buffer was opened with, and Rust refuses the write if an
  agent changed the file underneath it.
- **Browser** — a real child webview, so a dev server can be previewed and
  inspected. Only `http`/`https` addresses open.
- **Canvas** — an alpha pan/zoom board of notes, stored per project.

Clicking a URL an agent printed opens it in the Browser tab; clicking a file
path opens it in Code, but only when the path is genuinely inside the project.

## Design tool

The Browser's **Select** button injects an element picker into the page. Click
an element and a composer appears with its selector and markup, a prompt box,
an optional attachment, and a target pane — sending writes a formatted briefing
into that pane's PTY.

FlagForge AI drives the page with `eval` and reads its answer back with
`eval_with_callback`. It deliberately does **not** grant the page FlagForge AI's
IPC: a site you browse gets no callable surface into the app. Everything that
comes back is treated as untrusted text — bounded, stripped of control
characters, never executed and never used to resolve a path.

## Notifications

A pane that produced output and then went quiet for eight seconds raises a
toast with **Jump to pane**, which switches workspace if needed, maximizes that
pane and flashes it. The wording is deliberate: FlagForge AI knows the output
stopped, not that the work succeeded, so it says the pane is *waiting*. The
chime is synthesised rather than bundled, and is configurable in Settings.

`⌘K` opens a command palette over workspaces, the current workspace's panes,
and the handful of actions worth a shortcut. It only reaches things that are
already reachable by clicking, and starts no sessions.

## Reused architecture and safety boundaries

- existing Tauri shell, React renderer, project/workspace records, runtime catalog, `portable-pty` session manager, xterm output routing, verification allowlist, credential redaction, and atomic JSON persistence;
- no shell command, executable path, CLI flags, worktree path, branch, sender identity, task status, verification verdict, or merge target is trusted from React/agent output;
- generated worktrees live below `<app-data>/proofswarm/worktrees/<workspace-short>/<task-short>/`; proof packages live below `<app-data>/proofswarm/proofs/`;
- Git operations are Rust-constructed and non-forced; no reset, clean, stash, forced checkout/removal/push, or ref rewrite;
- task dependencies unlock only from engine verification; target integration always needs explicit user approval;
- credential-bearing login streams are visible but capture is cleared/paused, messages/reports/check output are redacted at capture, and export performs a final recursive redaction pass.

See [system_architecture.md](system_architecture.md) for record lifecycles and trust boundaries.

## Development

Requirements: Node.js/npm, stable Rust, and the platform dependencies required by Tauri 2.

```sh
npm install
npm run dev
npm test
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features -- -D warnings
npm run tauri -- dev
```

Provider connections are documented in [docs/PLUGIN_AUTH_AUDIT.md](docs/PLUGIN_AUTH_AUDIT.md). ProofStack-owned OAuth (authorization-code + PKCE with a loopback callback) is configured per provider through `PROOFSTACK_OAUTH_<PROVIDER>_*` environment variables; copy [.env.example](.env.example) and fill in values taken from each provider's official documentation. An unconfigured provider keeps its manual or CLI-managed sign-in and is reported as `UNVERIFIED — CONFIGURATION REQUIRED` rather than guessing endpoints.

The public app’s Updates page links to this repository’s GitHub Releases for manual downloads.

## Current limitations

- A full app-process restart cannot reattach to already-dead OS PTYs; persisted run/worktree records and orphan recovery remain available.
- CLI readiness/login/permission detection is conservative text-pattern detection and may need calibration as third-party CLI output changes.
- Read-only roles receive no private worktree as designed, so their no-write constraint is enforced by the approved prompt/task engine rather than an OS-level read-only filesystem sandbox.
- Integration reruns the first detected build and test recipes. Additional project-specific/security recipes remain visible in task verification evidence but are not all rerun automatically after integration.
- The production frontend bundle currently emits Vite's advisory warning for a chunk over 500 kB.
