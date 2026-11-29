# Relay Tunnel V2

Tunnel V2 is an opaque relay transport layered on top of the existing V1
pairing/authentication flow. It does **not** replace or widen the V1
`WireEnvelope` contract: V1 remains version `1` with its existing 256 KiB
encoded limit.

## Negotiation and outer authentication

Pairing and reconnect authentication remain V1 requests (`client.pair` and
`client.authenticate`). A Tunnel V2 client adds these payload fields:

```json
{ "tunnelVersion": 2, "lastSequence": 0 }
```

`tunnelVersion: 2` is the backwards-compatible capability marker. The relay
does not replay V1 events for a socket carrying this marker. `lastSequence: 0`
is still sent for compatibility, but zero by itself never opts a legacy V1
client into Tunnel V2.

## Opaque tunnel frames

The encoded Tunnel V2 limit is 393,216 bytes (384 KiB). This is separate from
the unchanged V1 262,144-byte limit and leaves room for a 256 KiB encrypted
inner frame after AEAD overhead and base64 expansion.

Client -> relay:

```json
{
  "version": 2,
  "kind": "tunnel",
  "phase": "client_hello | client_auth | request | stream",
  "id": "opaque correlation id",
  "epoch": "client-chosen connection epoch",
  "body": "opaque encrypted/base64 text"
}
```

Clients MUST NOT send `clientId`; the relay rejects such frames. The relay
injects the authenticated outer identity before forwarding to Desktop:

```json
{
  "version": 2,
  "kind": "tunnel",
  "phase": "client_hello | client_auth | request | stream",
  "id": "...",
  "epoch": "...",
  "clientId": "client_<uuid>",
  "body": "..."
}
```

Desktop -> relay:

```json
{
  "version": 2,
  "kind": "tunnel",
  "phase": "server_hello | server_auth | response | event",
  "id": "...",
  "epoch": "...",
  "clientId": "client_<uuid>",
  "body": "..."
}
```

The relay routes only to that mapped client and strips `clientId` before
delivery to the phone. It never inspects `body`, so inner operations, payloads,
event types, and application errors remain end-to-end opaque.

The V2 outer envelope is strict: unknown top-level fields are rejected. The QR
secure-bootstrap credential and the durable device credential minted by the
secure handshake must therefore never appear as V2 JSON fields. They are
carried only inside encrypted `body`; the relay can neither read nor persist
them. The existing V1 pairing credential remains a separate relay-only outer
credential.

`client_hello`, `client_auth`, and `request` create pending entries keyed by
`clientId + epoch + id`; `stream` never does. A new `client_hello` becomes the
active epoch for that physical client and clears prior Tunnel V2 pending work.
Desktop replies with an old epoch or without matching pending state are
dropped. `event` is targeted by `clientId + epoch` and is never broadcast or
replayed.

## Relay errors and reset

Relay-owned failures use:

```json
{
  "version": 2,
  "kind": "tunnel_error",
  "id": "...",
  "epoch": "... or null",
  "error": "device_offline | tunnel_epoch_mismatch | tunnel_duplicate | tunnel_rate_limited | message_too_large | ...",
  "retryable": true
}
```

When Desktop is replaced/reconnects, Tunnel V2 phone sockets are closed with
WebSocket code `1012`, reason `tunnel_reset`. This is retryable: the phone
reconnects through V1 outer authentication and starts a fresh epoch with
`client_hello`. Late responses from the old epoch are discarded.

## Desktop-only revoke control

Desktop may revoke the outer authorized-device mapping without exposing a
ProofStack application RPC through the tunnel:

```json
{
  "version": 2,
  "kind": "tunnel_control",
  "action": "revoke_client",
  "id": "control correlation id",
  "clientId": "client_<uuid>"
}
```

Success is returned only to Desktop as:

```json
{
  "version": 2,
  "kind": "tunnel_control_result",
  "action": "revoke_client",
  "id": "...",
  "clientId": "client_<uuid>",
  "ok": true
}
```

The revoked phone socket is closed using the existing `4003 / revoked`
contract.

The machine-readable fixture is `fixtures/tunnel-contract-v2.json`.
