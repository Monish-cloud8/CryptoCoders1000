# FlagForge AI Release Guard — Toggle Wars

**Track 2: AI Agents and Feature Flags / Track 4: Flagsmith Agent Skills.** This is an integration with the official Flagsmith v2 CLI, not a simulated live dashboard. Local sandbox is separately labeled. The application never publishes code or applies a proposed flag change until the operator confirms the exact proposal.

## Setup and demo

1. Install Flagsmith CLI v2 from https://github.com/Flagsmith/flagsmith-cli (macOS: `brew install Flagsmith/tap/flagsmith`). Run `flagsmith login` in a terminal; use a dedicated test organization/project and non-production environment. The installed CLI uses its own credentials, never an admin token typed into FlagForge AI. Get the numeric project ID and **client-side** environment SDK key from Flagsmith. A live Flagsmith account is required.
2. Open FlagForge AI → Release Guard. The default Sandbox shows a local approval loop without network writes. Queue 10% treatment for `checkout_v2`, confirm, move the synthetic bucket across the threshold, then queue and approve rollback. Sandbox is a demonstration, not a Flagsmith experiment.
3. Switch to Live Flagsmith, enter the project and environment, connect. Optionally select a registered Git project to inspect changed-file metadata. Ask the Codex-backed planner for a release plan. It proposes one change, not code edits or an automatic deployment. Review the operation/reason, queue and explicitly confirm the exact target. Creation is project-wide and disabled by default. Use a fresh `checkout_v2` flag with stable `control` default and one `treatment` variant. Approve 10% allocation (remainder control), then verify via Live SDK preview using synthetic identities. Repeat for further rollout, or disable to roll back. Verify actual SDK evaluation after each change; small samples are not an experiment.
4. Optional standalone demo: `FLAGSMITH_ENVIRONMENT_KEY=your_client_side_key node demo/flagsmith-release-guard/server.mjs`. Open http://127.0.0.1:4176. `FLAGSMITH_FEATURE` defaults to `checkout_v2`. Without a key, the demo explicitly uses offline control; a request error also falls back to control. A real enabled treatment result shows express checkout. Do not use actual customer identities. The demo uses the public SDK API, not an admin credential.
5. Track 4 skill: `skills/flagsmith-release-guard/SKILL.md` (bundled in FlagForge AI Agent Skills) covers code gating, tests, CLI creation, staged rollout, operator approvals, read-back and rollback. It is portable to coding agents using the Agent Skills format.

## Safety and limitations

- The UI and backend run inside the existing authenticated FlagForge AI shell. Cloud CLI commands use fixed argv, explicit scope, noninteractive execution and no shell interpolation. Proposal IDs are single-use; mutations serialize, state is re-read before writing and verified after. No automatic retry on uncertain writes. The read/write pair is not an atomic remote compare-and-swap; avoid concurrent external edits.
- Overrides are blocked because disabling an environment default cannot guarantee that all segment/identity overrides are disabled. Only flags with default `control` and one `treatment` variant support the native rollout path. Actual treatment assignment is done by Flagsmith, not by FlagForge AI. Creating a feature affects all environments in its project, disabled by default. Server writes require a compatible Flagsmith instance (2.263.0+). Current integration targets Flagsmith Cloud.
- Release Guard has session-scoped proposals/history, no persistent audit database or monitoring/automatic rollback. Release Guard does not deploy code. Flagsmith Lab runs experiment preflight separately, and the existing Agent/Code workflow handles application changes and general project tests. User review of actual test evidence is required. Codex receives optional selected project file names/status and flag names/states, not source contents or flag values. Do not paste secrets in the prompt.
- The sandbox is local and does not call Codex/Flagsmith. Live operations require CLI sign-in and the correct test project. Live SDK calls may count toward SDK usage. A real external experiment, production rollout, submission or public GitHub repo is not created by this integration.

## Verification

`npm run typecheck`, `npm test`, `npm run build`, `cargo check --manifest-path src-tauri/Cargo.toml --lib`, `cargo test --manifest-path src-tauri/Cargo.toml --lib release_guard::tests`, `node --test demo/flagsmith-release-guard/feature.test.mjs`.

Suggested submission recording: show Codex planning with an actual sandbox Flagsmith account, approval queue before any write, real Flagsmith console state after create/rollout, synthetic SDK result, rollback read-back, and skill documentation. Keep private project code and credentials out of recording and public submission; confirm eligibility with organizers before publishing any existing project code.

## V2: Canary incident-to-recovery demonstration

The Canary Lab evaluates up to 40 synthetic identities, then executes four deterministic checkout assertions per successful SDK evaluation. Treatment-only fault injection deliberately double-applies a coupon. The control path remains unchanged. A failed treatment with healthy control recommends rollback; missing treatment coverage or SDK errors never count as a successful release. Preparing rollback only fills the proposal form; the operator must queue, review, and confirm it. Run the same sample again after the disabled state is verified. Copy the proof pack from Release evidence to retain the approvals and both canary reports (environment keys are redacted).

For a portable read-only SDK probe, use `FLAGSMITH_ENVIRONMENT_KEY=... FLAGSMITH_FEATURE=checkout_v2 CANARY_COUNT=24 node demo/flagsmith-release-guard/probe.mjs --inject-fault`. This is synthetic contract testing, not user conversion or production health telemetry. The demo server also shows the expected and observed coupon total. Set `RELEASE_GUARD_INJECT_FAULT=1` to demonstrate the regression in treatment only.

Live mode supports project and environment discovery with the signed-in Flagsmith CLI. Select a Development environment; the manual input is still available. The planner now records actual Codex CLI input/output token counts when reported and measured planning duration. Only compact flag metadata and optional Git status metadata are passed to Codex. Deterministic probe and rollback recommendation do not need an extra AI call.

Track 4 includes the portable `skills/flagsmith-release-guard/scripts/guard.mjs` helper. It creates a read-only, expiring proposal file with an environment fingerprint and before-state, then requires a human-operated interactive confirmation, checks freshness again, performs the requested CLI write, and verifies the read-back. See the skill and demo script for commands. Never run its `apply` command through an unattended agent.

### Observed QA (Nov 27, 2026)

- 854 repository frontend tests passed; 7 standalone SDK/checkout/canary tests passed. Type checking and Rust check passed. Browser QA passed the sandbox rollout, injected regression, evidence-backed rollback, human approval, recovery, proof JSON export, mocked project discovery/live read, and a 390 px responsive layout with no JS exceptions.
- Real Flagsmith Development read: 12 synthetic identities on an existing disabled flag, 48 passing control assertions, 0 SDK errors, 0 treatment identities, 495 ms measured probe time. Verdict: **no treatment exposure**, not a treatment pass. No live management write was made.
- Codex structured planning run using that observed state returned a disabled-flag creation proposal, without executing it. Reported 44,358 input tokens (21,888 cached), 241 output tokens. This is observed CLI usage, including the CLI/model context overhead; not a claimed token savings benchmark. A compact CLI flag summary was 48 bytes versus a 256-byte raw response in the measured one-flag environment.
- The complete live create → rollout → incident → rollback sequence still needs separate operator approvals in a disposable Development environment. Do not present sandbox screenshots as live results. No submission or publication was performed.

For the walkthrough and recording checklist, see `docs/FLAGSMITH_DEMO_SCRIPT.md`.

## Flagsmith Lab and Agent Skills

- In FlagForge AI, choose **Release Guard → Flagsmith Lab**. Start Docker, then choose **Start lab**. FlagForge AI uses its own Compose project and loopback port 18764. **Stop lab** keeps its data.
- Start the application under test, register its folder in FlagForge AI, and add a trusted `preflight.config.mjs` at that folder's root. The `examples/react-pricing/preflight.config.mjs` example and `lab/README.md` document the format. Select the project and choose **Run preflight**. The report compares browser activity with exposures and conversions ingested by the local Flagsmith instance.
- In **Agent → New agent**, select **Flagsmith** and a coding provider. Use **/flagsmith-experiment** to load its bundled experiment skill. **/flagsmith-release-guard** loads the release workflow and its proposal helper.
- The files used by the app come from [CryptoCoders1000](https://github.com/Monish-cloud8/CryptoCoders1000) and [CryptoCoders1000 PR #1](https://github.com/Monish-cloud8/CryptoCoders1000/pull/1). The Lab CLI and composable GitHub Action are also available under `lab/`.
