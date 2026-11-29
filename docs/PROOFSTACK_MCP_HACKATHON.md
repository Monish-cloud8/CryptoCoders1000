# ProofStack MCP: Alexa+ hackathon runbook

Updated October 9, 2026. This guide records the local MCP and simulator setup plus the evidence gathered so far; see Verification state for tested and still-unverified paths.

## What this demo is

ProofStack Control is an Alexa+ experience simulator. It demonstrates ProofStack's own conversational interface and MCP tools; it does not connect to, register with, or run on an Alexa+ device. The Alexa+ Add-on developer tools are limited to select partners, and the hackathon FAQ says participants can use their own simulator or front end instead. The official rules allow a self-hosted MCP server or an optional simulation built with the entrant's own agentic tools. See the [official rules](https://amazonappdev2026.devpost.com/rules) and [hackathon FAQ](https://amazonappdev2026.devpost.com/details/faqs).

The local server targets MCP `2025-11-25` over Streamable HTTP. It is opt-in, binds to `127.0.0.1` on a random port, and exposes one `/mcp` endpoint. This is a local desktop integration; the app does not provide a public endpoint or Alexa+ device registration flow. The [MCP 2025-11-25 transport specification](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports#streamable-http) describes the HTTP request and session headers.

## Start the local server

From the `proofstack-tauri` directory, install dependencies and run the desktop development app:

```sh
npm install
npm run dev
```

Tauri loads the Vite development server at `http://localhost:1421`. `npm run dev:web` starts only Vite on that port; use `npm run dev` to exercise native MCP commands.

1. Open **Control** in the sidebar (the page route is `/control`) and find **Local MCP server**.
2. Select **Start local server**. The server starts only after this action. The page displays the endpoint; the bearer token stays in the native process and is never displayed or persisted by the page.
3. Select **Copy client config** to copy two `export` lines containing the endpoint and token. Paste them into a local terminal to set the environment for the CLI commands below. The clipboard now contains a live credential: use it only on this computer and clear or replace it when done. **Stop server** closes the listener and revokes the token; starting again creates a new endpoint and token, so copy fresh client config.

The endpoint has the form `http://127.0.0.1:<port>/mcp`. The port is selected at runtime. This server requires the fresh 64-character hex bearer token it generated when starting. Another MCP client on the same computer can connect if it supports Streamable HTTP and per-server `Authorization: Bearer …` headers. Use that client's own documented configuration format; this project does not define an Alexa+ registration format. The loopback endpoint is not reachable by remote clients.

## Use the runnable MCP client

Run these commands from `proofstack-tauri`. In ProofStack Control, select **Copy client config**, then paste the copied lines directly into this local terminal. The app never displays the token; the copied configuration sets `PROOFSTACK_MCP_ENDPOINT` and `PROOFSTACK_MCP_TOKEN` in the shell environment. The CLI redacts the token from printed results and errors.

List tools, then call the read-only project/workspace status tool:

```sh
node scripts/proofstack-mcp-client.mjs list
node scripts/proofstack-mcp-client.mjs call get_projects_and_workspaces '{}'
```

The client also accepts a JSON object for tool arguments, for example `call <tool-name> '{"key":"value"}'`. It sends MCP JSON-RPC requests only; it does not execute shell commands. It performs `initialize`, `notifications/initialized`, then `tools/list` or `tools/call`, carries the negotiated protocol version and any session ID on later requests, and handles JSON or finite SSE responses. The ProofStack server returns JSON. Requests have a bounded 15-second default timeout. The bearer token is sent in the `Authorization` header and is redacted from printed results and errors.

To run the live, read-only smoke check:

```sh
node scripts/proofstack-mcp-smoke.mjs
```

The harness requires both environment variables and a loopback `/mcp` endpoint. It checks an unauthenticated request for HTTP 401, an invalid Origin for 403, an unsupported protocol version for 400, GET for 405, and malformed JSON-RPC for 400. It then initializes with the token, lists tools, confirms `get_projects_and_workspaces` advertises `readOnlyHint: true`, verifies unsupported arguments return MCP `isError: true`, and calls the status tool with empty arguments. It prints the actual parsed status result. It does not invoke mutation tools. A successful run checks the server and token that are active at that moment; it does not establish Alexa+ device access.

To stop using the copied local credentials in the current shell:

```sh
unset PROOFSTACK_MCP_ENDPOINT PROOFSTACK_MCP_TOKEN
```

## Available tools and approvals

Read-only tools return current ProofStack data, including saved projects and workspaces, Swarm status/messages, and ProofCheck results. `get_projects_and_workspaces` is the smoke harness's selected status tool.

`request_workspace_start` takes a saved ProofSpace `workspaceConfigurationId` and can request starting that workspace's configured terminals; it cannot supply arbitrary paths, commands, or runtimes. `request_proofcheck_scan` takes a saved ProofCheck `workspaceId` plus `mode: "quick"`, `"standard"`, or `"full"`; project commands and runtime probes are disabled for this tool. `request_swarm_message` and `request_navigation` create other local proposals. These tools do not silently apply actions. Every request appears in **Needs approval** in ProofStack Control for a person to approve or reject. There is no remote MCP approval tool, so an external client cannot approve its own pending operation.

## Conversational simulator setup

The **Talk to ProofStack** planner uses the installed local Codex CLI and its existing sign-in; no API key is needed in ProofStack. There is no separate model picker or model field on this page. The planner starts an isolated one-shot `codex exec` with `--ignore-user-config`, so the normal Codex `config.toml` model/provider settings do not apply to this turn. In the current development environment the isolated CLI resolves to `gpt-6.1-sol` via `openai` with reasoning effort `none`; another installation may resolve to a different CLI default. Configure the local Codex CLI login; ProofStack does not offer a model choice for this planner.

The invocation is ephemeral and read-only. It disables shell, apps, browser, and computer-use tools. The CLI chooses structured calls from the live MCP tool catalog; any action still goes through the MCP server and its local approval flow. The page's planner depends on `codex exec` supporting `--ignore-user-config`, `--ignore-rules`, `--ephemeral`, and `--sandbox read-only`. The installed development environment reports `codex-cli 0.160.1`, whose `codex exec --help` contains those flags. For another installation, check `codex --version` and `codex exec --help`.

**Manual tool explorer** works independently and can call the MCP server without the conversational planner or Codex CLI login.

Current source bounds the planner to two tool-call rounds followed by a final planning pass. Real conversations have discovered local records, returned real MCP results, and queued navigation, workspace-start, and scan proposals. Approval remains a separate local action.

## Hackathon submission notes

- The current path is the simulated Alexa+ experience plus a self-hosted MCP server. Do not describe it as a real Alexa+ device integration or claim access to Amazon's partner-only developer tools.
- A private GitHub repository is allowed. Before submitting, invite the reviewers named in the [official rules and FAQ](https://amazonappdev2026.devpost.com/rules): `chris-trag`, `knmeiss`, `giolaq`, `anishamalde`, `mosesroth`, and `emersonsklar`, plus the Devpost reviewer listed in the [FAQ](https://amazonappdev2026.devpost.com/details/faqs). Invitations must be accepted; the FAQ says they expire after seven days, so add or resend them near submission.
- The public demo video must be less than three minutes and hosted on YouTube or Vimeo. Show the project functioning and use only media the team has rights to use.
- The submission deadline is **October 23, 2026 at 12:00 p.m. PDT**.
- This guide does not establish an AWS integration. Only claim the AWS Builder mini-challenge if the project actually uses and documents an eligible AWS tool or service.

## Suggested demo outline (about 2:45)

- **0:00–0:20 — Set expectations.** Introduce ProofStack Control as an Alexa+ experience simulator backed by ProofStack's own local MCP server, not an Alexa+ device integration.
- **0:20–0:45 — Start the server.** In Control, start the local MCP server and select **Copy client config**. Keep the token out of the screen recording.
- **0:45–1:20 — Show the real MCP call.** In a terminal, run the client `list` command and call `get_projects_and_workspaces`. Show the live tool result, not a hard-coded count or sample.
- **1:20–2:05 — Show a guarded action.** In Control, ask to open ProofCheck. Show the pending navigation request under **Needs approval**, approve it locally, and show the app navigate while the Control chat remains available.
- **2:05–2:45 — Explain the boundary.** Show the available tools and state that requests to start a saved workspace or scan a saved ProofCheck workspace require local approval. Close by repeating that this is a simulator, with no Alexa+ device or partner-console connection.

The installed Control chat has also started a saved ProofSpace workspace and a quick ProofCheck source scan after local approval. A scan-start result does not establish a completed scan or a clean security verdict. Swarm message delivery needs a saved live Swarm for a separate demonstration.

## Verification state

- **Installed app and MCP server:** `/Applications/proofstack.app` launched; Control started the loopback server and advertised eight tools.
- **Live CLI smoke:** passed unauthenticated 401, invalid-Origin 403, unsupported protocol 400, GET 405, invalid JSON-RPC 400, and invalid tool arguments returning `isError: true`. The authenticated status call returned parsed live data: 19 projects, one workspace, and zero active sessions at verification time; counts reflect that machine's local data.
- **Planner probe:** the development binary answered “What projects and workspaces?” by calling `get_projects_and_workspaces` and returning the correct live result.
- **Installed chat and approval flow:** typing “Open ProofCheck” created a pending `request_navigation`; approving it locally navigated to `/proofcheck`, and returning to Control preserved the chat.
- **Workspace start:** a typed request queued `request_workspace_start`; approval launched the saved Taskmate Codex terminal. ProofSpace displayed one idle agent. The validation terminal was subsequently stopped, returning the session count to zero.
- **Source scan start:** a typed request discovered the saved ProofCheck workspace and queued `request_proofcheck_scan`; approval created scan `scan_1791566530255_89203_0`. The MCP result identified it as `Running`, with `finishedAt: null` and `repoModified: false`. Final scan completion/results are not verified.
- **External proposal rejection:** the independent CLI queued a dashboard navigation request. Local rejection removed it from the pending queue, recorded a rejected outcome, and left Control open.
- **Checks/build:** eight Rust MCP/planner tests, 26 existing routing/shell/product-tab tests, TypeScript checking, and the production frontend build passed. The installed development app passed strict signature verification and launched from `/Applications/proofstack.app`; its frontend uses the running Vite server on port 1421.
- **Transport observation:** one CLI read received HTTP 400 during scan verification. A retry and 20 subsequent initialize/initialized/read sequences passed; the isolated failure's cause was not diagnosed.
- **Still unverified:** live `request_swarm_message` delivery and microphone speech recognition. No saved Swarm existed in this validation session.
- **Alexa+ device:** not connected or tested; this submission path is explicitly a simulator.
