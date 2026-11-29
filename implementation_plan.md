# ProofStack validation and improvement plan

## Amazon Alexa+ MCP implementation (2026-10-09)

Authorized by the user's request to build and configure the complete flow.
- [NEW] `src-tauri/src/proofstack_mcp.rs`: opt-in authenticated loopback Streamable HTTP server, MCP 2025-11-25, real workspace/swarm/ProofCheck tools and local approval proposals.
- [NEW] `src-tauri/src/proofstack_mcp_planner.rs`: isolated read-only Codex conversational tool planner with validated structured output.
- [MODIFY] `src-tauri/src/lib.rs`: register server state and commands.
- [NEW] `src/pages/ProofStackControl.tsx`, scoped CSS and `src/lib/proofstackMcp.ts`: real MCP conversation client, tool trace and local approvals.
- [MODIFY] `src/App.tsx`, `src/workspace/routing.ts`, shared/product sidebar wrappers: add Control route and approved navigation handling while retaining running sessions.
- [NEW] CLI client, live smoke harness and `docs/PROOFSTACK_MCP_HACKATHON.md`: reproducible external client and accurate submission instructions.
- [MODIFY] `package.json`, `system_architecture.md`: runnable scripts and architecture contract.
- Verification: focused protocol/auth/approval/planner tests, TypeScript/build checks, installed desktop flow and independent external HTTP smoke. Preserve existing edits and app data.

Preserve all pre-existing changes. Work locally; no release, deployment, account changes, or credential changes.

## Agent identity
- [NEW] `src/workspace/agentPersonas.ts`: five named persona definitions and stable legacy fallback.
- [MODIFY] `src/components/AgentAvatar.tsx`, `src/components/agent/AgentSetup.tsx`, `src/components/agent/AgentSidebar.tsx`, `src/pages/AgentChat.tsx`, `src/workspace/agentChats.ts`, and roster creation owner: persist chosen portrait, selectable setup, descriptions, names in chat.
- [NEW/MODIFY] focused persistence tests and scoped picker CSS.
- Mirror relevant desktop source into the website demo while preserving browser-only adapters.

## Trusted enforcement and scanning
- [MODIFY] `src-tauri/src/auth.rs`, `src-tauri/src/lib.rs` and internal launch boundaries: enforce verified subscription in native code and reject untrusted release endpoint overrides.
- [MODIFY] website `lib/stripe-plan.ts` and related authenticated billing routes: validate exact product entitlement and account ownership.
- Inspect ProofCheck discovery, execution, parsers, scoring, cancellation, and output; fix evidence-supported defects with representative fixtures.

## Website
- [MODIFY] About page and scoped styles: accurate product explanation using existing typography, colors, and product surfaces.
- Inspect homepage desktop mirror and mock adapters; keep interactions simulated.
- Run route, responsive, link, accessibility, console, build, lint, type, and security checks. Fix demonstrated failures.

## Acceptance
- Inspect cumulative diff, preserve unrelated work, re-run affected checks after corrections.
- Compare all requirements against recorded evidence and report platform/credential/deployment limits honestly.
