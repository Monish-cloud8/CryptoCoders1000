/**
 * Transport-level contract shared by every ProofStack relay participant.
 *
 * Keep product RPC payloads in `protocol.ts`. This file is intentionally small:
 * it describes only versioning, transport bounds, heartbeat/liveness policy,
 * and stable WebSocket close semantics. `fixtures/control-contract-v1.json`
 * mirrors these values so non-TypeScript clients can consume the same contract.
 */
export const RELAY_CONTROL_CONTRACT = {
  protocolVersion: 1,
  maxMessageBytes: 256 * 1024,
  maxFrameBytes: 256 * 1024,
  heartbeatIntervalMs: 25_000,
  clientLivenessTimeoutMs: 90_000,
  pendingAuthenticationTimeoutMs: 15_000,
  close: {
    policyViolation: 1008,
    tryAgainLater: 1013,
    replaced: 4001,
    revoked: 4003,
    livenessTimeout: 4008,
  },
  reason: {
    invalidRequest: "invalid_request",
    authenticationFailed: "authentication_failed",
    malformedPayload: "malformed_payload",
    permissionDenied: "permission_denied",
    replaced: "replaced",
    revoked: "revoked",
    backpressure: "backpressure",
    heartbeatTimeout: "heartbeat_timeout",
    authenticationTimeout: "authentication_timeout",
  },
} as const;

export const PROTOCOL_VERSION = RELAY_CONTROL_CONTRACT.protocolVersion;
export const MAX_MESSAGE_BYTES = RELAY_CONTROL_CONTRACT.maxMessageBytes;
export const MAX_FRAME_BYTES = RELAY_CONTROL_CONTRACT.maxFrameBytes;

export type RelayConnectionRole = "pending" | "desktop" | "client";

export type RelayConnectionActivity = {
  role: RelayConnectionRole;
  joinedAt: number;
  lastActivityAt?: number;
};

export type RelayCloseDescriptor = {
  code: number;
  reason: string;
};

const STABLE_POLICY_REASONS = new Set([
  "invalid_request",
  "unsupported_protocol_version",
  "unsupported_operation",
  "malformed_payload",
  "message_too_large",
  "authentication_failed",
  "permission_denied",
  "pairing_invalid",
  "pairing_expired",
  "pairing_used",
  "rate_limited",
]);

export function policyClose(reason: string): RelayCloseDescriptor {
  return {
    code: RELAY_CONTROL_CONTRACT.close.policyViolation,
    reason: STABLE_POLICY_REASONS.has(reason)
      ? reason
      : RELAY_CONTROL_CONTRACT.reason.invalidRequest,
  };
}

export const RELAY_CLOSE = {
  replaced: {
    code: RELAY_CONTROL_CONTRACT.close.replaced,
    reason: RELAY_CONTROL_CONTRACT.reason.replaced,
  },
  revoked: {
    code: RELAY_CONTROL_CONTRACT.close.revoked,
    reason: RELAY_CONTROL_CONTRACT.reason.revoked,
  },
  backpressure: {
    code: RELAY_CONTROL_CONTRACT.close.tryAgainLater,
    reason: RELAY_CONTROL_CONTRACT.reason.backpressure,
  },
  heartbeatTimeout: {
    code: RELAY_CONTROL_CONTRACT.close.livenessTimeout,
    reason: RELAY_CONTROL_CONTRACT.reason.heartbeatTimeout,
  },
  authenticationTimeout: {
    code: RELAY_CONTROL_CONTRACT.close.livenessTimeout,
    reason: RELAY_CONTROL_CONTRACT.reason.authenticationTimeout,
  },
} as const satisfies Record<string, RelayCloseDescriptor>;

/**
 * Desktop currently sends transport-level WebSocket Ping frames. Cloudflare's
 * hibernatable WebSocket API handles those control frames without surfacing them
 * to `webSocketMessage`, so the application liveness deadline applies only to
 * pending/client sockets. iOS emits the V1 protocol `ping` every 25 seconds.
 */
export function connectionLivenessDeadline(
  connection: RelayConnectionActivity,
): number | null {
  const lastActivityAt = connection.lastActivityAt ?? connection.joinedAt;
  if (connection.role === "pending") {
    return (
      lastActivityAt + RELAY_CONTROL_CONTRACT.pendingAuthenticationTimeoutMs
    );
  }
  if (connection.role === "client") {
    return lastActivityAt + RELAY_CONTROL_CONTRACT.clientLivenessTimeoutMs;
  }
  return null;
}

export function connectionIsStale(
  connection: RelayConnectionActivity,
  now: number,
): boolean {
  const deadline = connectionLivenessDeadline(connection);
  return deadline !== null && deadline <= now;
}

export function nextMaintenanceDeadline(
  replayExpiresAt: number | null,
  connections: Iterable<RelayConnectionActivity>,
): number | null {
  let next = replayExpiresAt;
  for (const connection of connections) {
    const deadline = connectionLivenessDeadline(connection);
    if (deadline !== null && (next === null || deadline < next))
      next = deadline;
  }
  return next;
}

export function closeWebSocket(
  ws: Pick<WebSocket, "close">,
  descriptor: RelayCloseDescriptor,
): void {
  try {
    ws.close(descriptor.code, descriptor.reason);
  } catch {
    // A concurrent close is already the desired terminal state.
  }
}
