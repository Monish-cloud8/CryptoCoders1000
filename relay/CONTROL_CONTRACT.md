# ProofStack Relay Control Contract V1

This contract covers transport behavior shared by Desktop, the Cloudflare relay,
and mobile clients. Product RPC operation names and payload DTOs remain in the
existing V1 protocol.

The canonical machine-readable fixture is
`fixtures/control-contract-v1.json`; `src/control-contract.ts` must match it.
V1 uses protocol version `1`, a 256 KiB message limit, and a 256 KiB client frame
limit. A participant must reject an outbound envelope that exceeds the message
limit before writing it to the socket. The relay cannot inspect WebSocket frame
fragmentation after Cloudflare reassembles a message, so the frame value is a
client configuration requirement while the relay enforces the message value.

Mobile sends an application `ping` every 25 seconds. The relay considers an
authenticated mobile socket stale after 90 seconds without an application
message and closes it with `4008 heartbeat_timeout`. An unauthenticated socket
gets 15 seconds to send its handshake. Desktop uses WebSocket Ping control
frames; Cloudflare handles those without delivering them to `webSocketMessage`,
so Desktop liveness remains transport-owned in V1.

Existing close semantics are stable: policy errors use code `1008` with the
wire error as the reason, replacement uses `4001 replaced`, revocation uses
`4003 revoked`, and relay send backpressure uses `1013 backpressure`. Unknown
internal exception text is never copied into a close reason.

Relay origins are canonicalized before deriving internal room or public socket
URLs: paths, queries, and fragments are discarded, HTTP(S) and WS(S) schemes
are converted for the target transport, default ports collapse naturally, and
credential-bearing URLs are rejected. The V1 public socket path remains
`/ws/{desktop_id}`.
