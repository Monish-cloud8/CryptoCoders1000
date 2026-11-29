# Proofstack Remote Relay V1

Remote access is opt-in. A Proofstack Desktop opens one outbound `wss://`
connection to the Cloudflare Worker only after it has been enabled. It never
opens a listener on the desktop and it never sends provider credentials,
environment variables, executable paths, or absolute filesystem paths.

## Deployed relay

The development Worker is:

`https://proofstack-remote-relay.proofstack-remote-relay.workers.dev`

The WebSocket endpoint is the same URL with `https://` replaced by `wss://`.
The account's `workers.dev` subdomain must be enabled once in Cloudflare
Workers & Pages; Wrangler v4 no longer exposes a `wrangler subdomain` command.

## Enable remote access

The persisted setting defaults to `enabled: false` in Proofstack's private
app-data `remote.json`. For development, set the URL and opt in at startup:

```bash
PROOFSTACK_REMOTE_ACCESS_ENABLED=1 \
PROOFSTACK_RELAY_URL=wss://proofstack-remote-relay.proofstack-remote-relay.workers.dev \
npm run dev
```

The startup opt-in is persisted. The Tauri commands
`remote_access_enable`, `remote_access_disable`, and `remote_access_status`
are used by the Desktop Remote Access settings page. `remote_access_enable`
accepts an optional `relayUrl`; it accepts only `wss://` URLs.

Once connected, invoke the local-only Tauri command
`remote_access_create_pairing` to get `{ credential, expiresAt }`. This command
is intentionally not a relay operation; the pairing credential is returned only
to the local desktop UI boundary. The Desktop UI uses the response to render a
QR code locally and never writes the payload to disk, localStorage, analytics,
or logs.
For a headless development run, an explicit
`PROOFSTACK_REMOTE_PAIRING_FILE=/tmp/proofstack-pairing.txt` opt-in asks the
desktop to create a fresh pairing credential after registration and write it
with owner-only permissions. The file contains no device secret and should be
removed after copying.

## Proofstack Mobile QR Pairing

Proofstack Desktop creates a QR code locally after the user selects **Pair New
Device**. Proofstack Mobile must parse the QR as UTF-8 JSON with this exact
versioned schema:

```json
{
  "type": "proofstack.remote.pair",
  "version": 1,
  "desktop_id": "desktop_<uuid>",
  "pairing_credential": "<temporary credential>",
  "relay_url": "wss://proofstack-remote-relay.proofstack-remote-relay.workers.dev"
}
```

Field meanings:

- `type` is the Proofstack Mobile pairing discriminator.
- `version` is the QR format version and is the value `1` for this schema.
- `desktop_id` is the persisted opaque Desktop identity, including its
  `desktop_` prefix.
- `pairing_credential` is the existing relay-issued short-lived, single-use
  credential. It is the `credential` value returned by
  `remote_access_create_pairing`.
- `relay_url` identifies the expected production relay. Proofstack Mobile pins
  this value to its built-in trusted relay origin (scheme, host, effective
  port, and path) and rejects QR codes that try to redirect authentication to
  another WebSocket endpoint.

The relay response's `expiresAt` is the authoritative expiration timestamp.
Desktop removes the credential from the renderer when that time is reached and
shows **Pairing code expired**. Generating another code replaces the QR shown in
Desktop; previously issued records remain governed by the relay's existing
single-use/expiry and bounded-record behavior.

The current protocol does not send a desktop-side event when a particular
pairing credential is consumed. Desktop therefore leaves the QR flow
authoritative only through the relay expiration timer; Mobile is authoritative
about pairing success. After pairing, authenticated clients can use
`clients.list`, `client.rename`, and `client.revoke` to manage the mobile
credentials authorized for that desktop room. Revocation deletes the stored
credential and closes a currently connected revoked client.

## Test client

Install once:

```bash
cd relay/test-client
npm install
```

Pair and run the read-only acceptance calls:

```bash
npm start -- \
  --relay wss://proofstack-remote-relay.proofstack-remote-relay.workers.dev \
  --device desktop_<uuid> \
  --supabase-access-token <signed-in-user-access-token> \
  --pairing <copied-pairing-credential>
```

`PROOFSTACK_SUPABASE_ACCESS_TOKEN` may be used instead of the command-line
flag. Pairing and later client authentication intentionally require the signed-in
user token so the relay can re-check device ownership server-side rather than
trusting a desktop id or long-lived client credential alone.

The client prints `ping`, `desktop.status`, real `projects.list`, the first
real project's `project.sessions.list`, and history for the first available
Agent Mode conversation. It does not send an agent message unless `--send`
is supplied together with `--target-kind` and `--target-id`.

## Protocol and authorization

Every request is version 1, uses a UUID request id, and carries one of the
allowlisted operations. `ping` and `desktop.status` are answered by the relay.
The authenticated desktop exposes typed, bounded data/session operations
through `RemoteApi`; no renderer Tauri command is called for read operations.
`workspaces.list` returns the saved terminal grids, layout metadata, configured
runtime identifiers, and live session summaries. It omits absolute filesystem
paths and returns a pane folder only as a project-relative label. The mobile
client uses `workspace.sessions.start` after an explicit confirmation to start
assigned panes that are not already live, through the same desktop session
manager used by the local workspace controls. Unassigned panes are skipped and
partial launch failures are reported per pane. `workspace.session.start` starts
exactly one assigned pane (`workspaceConfigurationId` + `terminalConfigurationId`)
through the same pipeline and returns that pane's outcome; a pane that is
already live is reported with its existing `sessionId` and `started: false`, and
an unassigned pane is refused with `invalid_request`. The mobile Terminals
screen uses it for its per-pane Start buttons.

Source control from the phone uses three bounded mutations that run a fixed
git argument list in the project root with `GIT_TERMINAL_PROMPT=0` and
`ssh -oBatchMode=yes` so nothing can block on a prompt: `project.git.commit`
(`projectId`, `message`, `stageAll`), `project.git.push` (current branch, sets
an `origin` upstream when there is none, never forces), and
`project.git.checkout` (`branch`, `create`; names are validated to
`[A-Za-z0-9/_.-]`). Each returns `{ ok, action, output }` where `output` is
git's own bounded message, so a failed action explains itself.

### Pairing and client identity (QR-only)

The desktop authenticates to its room with `desktop.authenticate`, which
requires its device secret **and** a live Supabase access token; the verified
user becomes the room's `ownerUserId`. Phones do **not** sign in. `client.pair`
needs only the one-time pairing credential the desktop just minted (32 random
bytes, single-use, 5-minute TTL, rate-limited); the new client record inherits
the room's `ownerUserId`. `client.authenticate` needs only the issued client
credential (Keychain-held on the phone). If a phone does present a Supabase
token and it verifies to a *different* user than the room's owner, the relay
refuses with `permission_denied`; an absent or unverifiable token is ignored,
because the credential itself is the proof of pairing.

`desktop.status` answers `{ online, connectedAt, lastSeenAt, deviceId,
everConnected }`. `everConnected: false` means no desktop has ever
authenticated in the room the phone is connected to — the phone is paired
against a device id the desktop no longer uses and must re-pair.

The Voice tab uses `voice.session.start`, `voice.session.audio`,
`voice.session.command`, and `voice.session.stop`. The relay forwards those
operations to the authenticated desktop. Input audio is not stored as a pending
request, and `voice-*` events are forwarded without a replay sequence.

The authenticated product tabs use these additional bounded operations:
`swarm.dashboards.list`, `swarm.message.send`, `swarm.advance`, and
`swarm.agent.restart` for saved ProofSwarm dashboards; and
`proofcheck.workspaces.list`, `proofcheck.workspace.create`,
`proofcheck.scan.start`, `proofcheck.scan.cancel`, and `proofcheck.triage.set`
for ProofCheck workspaces. Swarm directives, run advancement, agent restarts,
scan starts/cancellation, and finding triage are routed through the same
desktop command implementations as the local UI. The relay returns summaries,
relative finding locations, and bounded text only.

### Routines, usage, skills, and plugins

Remote V1 also exposes the Desktop-owned state behind Routines and the
read-only Dashboard/Skills/Plugins surfaces. These operations read and mutate
the same Rust records used by the Tauri UI; the relay does not maintain a
second copy of this state.

Automation operations are:

- `automations.state` with `{}`. The response contains bounded automation
  records, newest run summaries, derived stats, and truncation flags. Run
  summaries never include `worktreePath`, gate evidence paths, or raw gate
  output.
- `automation.create` with `{ "draft": <AutomationDraft> }`.
- `automation.update` with `{ "automationId": "...", "draft": <AutomationDraft> }`.
- `automation.enable` with `{ "automationId": "...", "enabled": true|false }`.
- `automation.delete` and `automation.run` with `{ "automationId": "..." }`.
- `automation.cancel`, `automation.proof`, `automation.approve`, and
  `automation.discard` with `{ "runId": "..." }`. Proof output omits evidence
  paths, command/output tails, and other host-only evidence while preserving
  bounded check status, changed-file summaries, verdict, and run metadata.

`AutomationDraft` uses the existing Desktop fields: `name`, `projectId`,
`prompt`, `runtimeId`, optional `skillId` + `skillDigest`, optional `precheck`,
`precheckTimeoutMs`, optional `schedule`, `graceMs`, `sessionMode`,
`maxRetries`, `maxRuntimeMs`, and `maxChangedFiles`. The existing Rust
validation remains authoritative.

The read-only parity operations are:

- `usage.token_activity` with `{}`. The response is the existing Rust token
  activity snapshot, capped to the newest 2,000 records and accompanied by a
  `recordsTruncated` flag.
- `skills.list` with `{ "projectId": "..." }` or `{ "projectId": null }`.
  Desktop resolves a project id to its recorded path internally. The response
  omits skill source paths, installation roots, native paths, and conflict
  source paths; catalog text and collection sizes are bounded.
- `plugins.state` with `{}`. The response contains bounded catalog metadata,
  connection status, account labels, and enabled-agent ids. It deliberately
  omits credentials, last-four credential fragments, transport commands,
  endpoints, headers, key URLs, and OAuth client material.

All automation mutations use the normal V1 recent-request-id deduplication
path. `automation.cancel` is allowed through the Desktop subscription guard so
an already-running job can still be stopped safely.

### On-demand computer control

The desktop also exposes three typed computer-control operations through the
same authenticated remote API:

- `computer.status` reports whether local Computer Use is enabled, whether the
  separate **Allow remote computer use** switch is enabled, the Accessibility
  and Screen Recording grant state, daemon state, and a safe readiness reason.
  It never returns the local cua-driver executable path.
- `computer.snapshot` performs one on-demand capture of the primary desktop
  through ProofStack's host-owned private cua-driver socket. The desktop
  downscales and JPEG-compresses the capture before returning it. The encoded
  JPEG is capped at 160 KiB before base64 expansion, leaving headroom below the
  protocol's 256 KiB JSON frame. There is no screenshot timer, streaming loop,
  WebRTC session, or background capture.
- `computer.input` accepts only the typed actions described below. It is a
  mutation and therefore uses the desktop's existing recent-request-id
  deduplication behavior.

`computer.snapshot` returns `{ snapshotId, mimeType, imageBase64, width,
height, desktopWidth, desktopHeight }`. `width`/`height` are the returned JPEG
coordinates. Click and targeted-scroll actions must echo that `snapshotId` and
use coordinates from that exact image. Desktop maps them back to the native
primary-display pixel space before invoking cua-driver. Only the latest
snapshot is accepted and it expires after 90 seconds.

The `computer.input` payload is `{ "action": ... }`, where `action.kind` is
one of:

- `tap`, `double_click`, or `right_click` with `snapshotId`, `x`, and `y`.
- `scroll` with `snapshotId`, `x`, `y`, direction `up|down|left|right`, and an
  amount from 1 through 20.
- `type_text` with non-empty UTF-8 text capped at 4 KiB per request.
- `key` with one allowlisted key.
- `hotkey` with one to four distinct modifiers from `cmd`, `shift`, `option`,
  and `ctrl`, plus one allowlisted key.

The key allowlist is `a` through `z`, `0` through `9`, Return, Tab, Escape,
arrow keys, Space, Delete, Home, End, Page Up/Down, and F1 through F12. Mobile
cannot name a cua-driver tool or executable. Desktop maps each typed action to
a fixed internal cua-driver call (`click`, `scroll`, `type_text`, `press_key`,
or `hotkey`) on the private socket.

Snapshot and input calls are admitted only when Computer Use is enabled, remote
computer use is explicitly allowed, Accessibility and Screen Recording are
granted to ProofStack, cua-driver is available, and the host-owned daemon is
ready. A configured but stopped daemon may be restarted by the desktop before
the one requested action; the remote client never starts its own daemon.

The device secret is generated with 256 bits of randomness and stored using
ProofStack's existing platform secure credential boundary (macOS Keychain or
Windows Credential Manager) under a dedicated credential id. Only its SHA-256
digest is stored in the Durable Object. The
device id is an opaque `desktop_<uuid>` value persisted in `remote.json`.
Pairing credentials are random, single-use, five-minute credentials. A
successful pairing issues a desktop-scoped client credential; credentials from
another DeviceRoom cannot authenticate here. Failed pairing attempts are
limited to ten per minute per device room.

Each DeviceRoom uses Hibernation WebSockets. Durable storage holds the device
digest, pairing/client records, pending request routes, connection timestamps,
the next event sequence, and the bounded recent event buffer. Connected socket
attachments hold only the role, opaque ids, and timestamps needed to restore
state after hibernation.

## Limits and safety

- Protocol frame: 256 KiB.
- Desktop EventHub subscriber: 512 events.
- Desktop event bridge: 256 events.
- Desktop outgoing socket queue: 128 messages.
- Desktop in-flight request tasks: 128.
- Recent mutation request ids: 128.
- Durable Object event replay: 256 events.
- Durable Object pending routes: 256 requests.
- Durable Object remembered client credentials: 64.
- Durable Object outstanding pairing records: 32.

When a bounded queue is full, the affected desktop/client connection is
closed or the request is rejected. `session.message.send` is never
automatically retried after an ambiguous disconnect. The desktop retains a
bounded recent mutation result cache so an explicitly repeated request id can
be answered without starting the agent a second time.

## Deployment

```bash
cd relay
npm install
npx wrangler dev
npx wrangler deploy
```

Deployment uses the authenticated Wrangler session. No Cloudflare API token,
custom domain, VPS, database, or paid service is required.

## V1 limitations

The native iOS client turns selected authenticated event-stream records and
the `attention.list` feed into generic local notifications while its paired
connection is active. APNs push delivery after iOS suspends or terminates the
app, device-token registration, and server-side APNs credentials remain outside
this relay contract. Tool-approval UI and remote MCP paths also remain outside
the relay contract. Agent Mode conversations without a reliable `project_id`
remain desktop-only. The native iOS client now exposes the Agent, Swarm, Code,
and Check product tabs, paired saved workspaces, live terminal panes, explicit
remote workspace starts, Swarm controls, and ProofCheck scan/triage controls;
it still requires
Proofstack Desktop to remain open and the computer to remain awake. Unsupported
platforms report the existing credential-store-unavailable state rather than
falling back to plaintext device-secret storage.
