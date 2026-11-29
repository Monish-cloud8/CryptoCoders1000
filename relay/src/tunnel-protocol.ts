import { decode, type WireEnvelope } from "./protocol";

export const TUNNEL_PROTOCOL_VERSION = 2 as const;
export const MAX_TUNNEL_MESSAGE_BYTES = 384 * 1024;
export const MAX_TUNNEL_FRAME_BYTES = MAX_TUNNEL_MESSAGE_BYTES;
export const TUNNEL_RESET_CLOSE = {
  code: 1012,
  reason: "tunnel_reset",
} as const;

export type ClientTunnelPhase =
  | "client_hello"
  | "client_auth"
  | "request"
  | "stream";

export type DesktopTunnelPhase =
  | "server_hello"
  | "server_auth"
  | "response"
  | "event";

export type TunnelPhase = ClientTunnelPhase | DesktopTunnelPhase;

export type ClientTunnelEnvelope = {
  version: typeof TUNNEL_PROTOCOL_VERSION;
  kind: "tunnel";
  phase: ClientTunnelPhase;
  id: string;
  epoch: string;
  body: string;
};

export type ForwardedClientTunnelEnvelope = ClientTunnelEnvelope & {
  clientId: string;
};

export type DesktopTunnelEnvelope = {
  version: typeof TUNNEL_PROTOCOL_VERSION;
  kind: "tunnel";
  phase: DesktopTunnelPhase;
  id: string;
  epoch: string;
  clientId: string;
  body: string;
};

export type ClientFacingTunnelEnvelope = Omit<
  DesktopTunnelEnvelope,
  "clientId"
>;

export type TunnelErrorCode =
  | "invalid_tunnel"
  | "tunnel_epoch_mismatch"
  | "tunnel_duplicate"
  | "tunnel_rate_limited"
  | "device_offline"
  | "tunnel_reset"
  | "client_not_found"
  | "permission_denied"
  | "message_too_large";

export type TunnelError = {
  version: typeof TUNNEL_PROTOCOL_VERSION;
  kind: "tunnel_error";
  id: string;
  epoch: string | null;
  error: TunnelErrorCode;
  retryable: boolean;
};

export type TunnelControl = {
  version: typeof TUNNEL_PROTOCOL_VERSION;
  kind: "tunnel_control";
  action: "revoke_client";
  id: string;
  clientId: string;
};

export type TunnelControlResult = {
  version: typeof TUNNEL_PROTOCOL_VERSION;
  kind: "tunnel_control_result";
  action: "revoke_client";
  id: string;
  clientId: string;
  ok: true;
};

export type TunnelMessage =
  | ClientTunnelEnvelope
  | ForwardedClientTunnelEnvelope
  | DesktopTunnelEnvelope
  | ClientFacingTunnelEnvelope
  | TunnelError
  | TunnelControl
  | TunnelControlResult;

export type AuthenticatedRelayMessage = WireEnvelope | TunnelMessage;

const clientPhases = new Set<ClientTunnelPhase>([
  "client_hello",
  "client_auth",
  "request",
  "stream",
]);

const desktopPhases = new Set<DesktopTunnelPhase>([
  "server_hello",
  "server_auth",
  "response",
  "event",
]);

const tunnelErrors = new Set<TunnelErrorCode>([
  "invalid_tunnel",
  "tunnel_epoch_mismatch",
  "tunnel_duplicate",
  "tunnel_rate_limited",
  "device_offline",
  "tunnel_reset",
  "client_not_found",
  "permission_denied",
  "message_too_large",
]);

/**
 * Decode an authenticated socket message without changing V1 behavior.
 * V1 is delegated to protocol.decode(), including its exact 256 KiB bound.
 * Only an object explicitly marked version=2 is allowed to use the larger
 * opaque-tunnel bound.
 */
export function decodeAuthenticatedRelayMessage(
  input: string | ArrayBuffer,
  source: "client" | "desktop",
): AuthenticatedRelayMessage {
  const bytes = wireBytes(input);
  if (bytes.byteLength > MAX_TUNNEL_MESSAGE_BYTES) {
    throw new Error("message_too_large");
  }

  let value: unknown;
  try {
    value = JSON.parse(new TextDecoder().decode(bytes));
  } catch {
    // Preserve V1's exact invalid JSON/error behavior.
    return decode(input);
  }
  if (!isRecord(value) || value.version !== TUNNEL_PROTOCOL_VERSION) {
    return decode(input);
  }
  return decodeTunnelValue(value, source);
}

export function decodeTunnelMessage(
  input: string | ArrayBuffer,
  source: "client" | "desktop" | "any" = "any",
): TunnelMessage {
  const bytes = wireBytes(input);
  if (bytes.byteLength > MAX_TUNNEL_MESSAGE_BYTES) {
    throw new Error("message_too_large");
  }
  let value: unknown;
  try {
    value = JSON.parse(new TextDecoder().decode(bytes));
  } catch {
    throw new Error("invalid_tunnel");
  }
  if (!isRecord(value)) throw new Error("invalid_tunnel");
  return decodeTunnelValue(value, source);
}

export function encodeTunnelMessage(message: TunnelMessage): string {
  const encoded = JSON.stringify(message);
  if (new TextEncoder().encode(encoded).byteLength > MAX_TUNNEL_MESSAGE_BYTES) {
    throw new Error("message_too_large");
  }
  return encoded;
}

export function makeTunnelError(
  id: string,
  epoch: string | null,
  error: TunnelErrorCode,
  retryable = false,
): TunnelError {
  return {
    version: TUNNEL_PROTOCOL_VERSION,
    kind: "tunnel_error",
    id,
    epoch,
    error,
    retryable,
  };
}

export function isTunnelMessage(
  message: AuthenticatedRelayMessage,
): message is TunnelMessage {
  return message.version === TUNNEL_PROTOCOL_VERSION;
}

export function isTunnelV2Requested(payload: unknown): boolean {
  return isRecord(payload) && payload.tunnelVersion === TUNNEL_PROTOCOL_VERSION;
}

function decodeTunnelValue(
  value: Record<string, unknown>,
  source: "client" | "desktop" | "any",
): TunnelMessage {
  if (value.version !== TUNNEL_PROTOCOL_VERSION) {
    throw new Error("unsupported_protocol_version");
  }
  if (typeof value.kind !== "string") throw new Error("invalid_tunnel");

  if (value.kind === "tunnel") {
    const id = readIdentifier(value.id);
    const epoch = readIdentifier(value.epoch);
    if (typeof value.phase !== "string" || typeof value.body !== "string") {
      throw new Error("invalid_tunnel");
    }

    if (source === "client") {
      if (Object.prototype.hasOwnProperty.call(value, "clientId")) {
        throw new Error("spoofed_client_id");
      }
      assertOnlyKeys(value, [
        "version",
        "kind",
        "phase",
        "id",
        "epoch",
        "body",
      ]);
      if (!clientPhases.has(value.phase as ClientTunnelPhase)) {
        throw new Error("invalid_tunnel");
      }
      return {
        version: TUNNEL_PROTOCOL_VERSION,
        kind: "tunnel",
        phase: value.phase as ClientTunnelPhase,
        id,
        epoch,
        body: value.body,
      };
    }

    if (source === "desktop") {
      assertOnlyKeys(value, [
        "version",
        "kind",
        "phase",
        "id",
        "epoch",
        "clientId",
        "body",
      ]);
      if (!desktopPhases.has(value.phase as DesktopTunnelPhase)) {
        throw new Error("invalid_tunnel");
      }
      return {
        version: TUNNEL_PROTOCOL_VERSION,
        kind: "tunnel",
        phase: value.phase as DesktopTunnelPhase,
        id,
        epoch,
        clientId: readClientId(value.clientId),
        body: value.body,
      };
    }

    if (clientPhases.has(value.phase as ClientTunnelPhase)) {
      if (Object.prototype.hasOwnProperty.call(value, "clientId")) {
        assertOnlyKeys(value, [
          "version",
          "kind",
          "phase",
          "id",
          "epoch",
          "clientId",
          "body",
        ]);
        return {
          version: TUNNEL_PROTOCOL_VERSION,
          kind: "tunnel",
          phase: value.phase as ClientTunnelPhase,
          id,
          epoch,
          clientId: readClientId(value.clientId),
          body: value.body,
        };
      }
      assertOnlyKeys(value, [
        "version",
        "kind",
        "phase",
        "id",
        "epoch",
        "body",
      ]);
      return {
        version: TUNNEL_PROTOCOL_VERSION,
        kind: "tunnel",
        phase: value.phase as ClientTunnelPhase,
        id,
        epoch,
        body: value.body,
      };
    }
    if (!desktopPhases.has(value.phase as DesktopTunnelPhase)) {
      throw new Error("invalid_tunnel");
    }
    if (Object.prototype.hasOwnProperty.call(value, "clientId")) {
      assertOnlyKeys(value, [
        "version",
        "kind",
        "phase",
        "id",
        "epoch",
        "clientId",
        "body",
      ]);
      return {
        version: TUNNEL_PROTOCOL_VERSION,
        kind: "tunnel",
        phase: value.phase as DesktopTunnelPhase,
        id,
        epoch,
        clientId: readClientId(value.clientId),
        body: value.body,
      };
    }
    assertOnlyKeys(value, ["version", "kind", "phase", "id", "epoch", "body"]);
    return {
      version: TUNNEL_PROTOCOL_VERSION,
      kind: "tunnel",
      phase: value.phase as DesktopTunnelPhase,
      id,
      epoch,
      body: value.body,
    };
  }

  if (value.kind === "tunnel_error") {
    if (source !== "any") throw new Error("invalid_tunnel");
    assertOnlyKeys(value, [
      "version",
      "kind",
      "id",
      "epoch",
      "error",
      "retryable",
    ]);
    const error = value.error;
    if (
      typeof error !== "string" ||
      !tunnelErrors.has(error as TunnelErrorCode) ||
      typeof value.retryable !== "boolean"
    ) {
      throw new Error("invalid_tunnel");
    }
    return {
      version: TUNNEL_PROTOCOL_VERSION,
      kind: "tunnel_error",
      id: readIdentifier(value.id),
      epoch: value.epoch === null ? null : readIdentifier(value.epoch),
      error: error as TunnelErrorCode,
      retryable: value.retryable,
    };
  }

  if (value.kind === "tunnel_control") {
    if (source === "client") throw new Error("invalid_tunnel");
    assertOnlyKeys(value, ["version", "kind", "action", "id", "clientId"]);
    if (value.action !== "revoke_client") throw new Error("invalid_tunnel");
    return {
      version: TUNNEL_PROTOCOL_VERSION,
      kind: "tunnel_control",
      action: "revoke_client",
      id: readIdentifier(value.id),
      clientId: readClientId(value.clientId),
    };
  }

  if (value.kind === "tunnel_control_result") {
    if (
      source !== "any" ||
      value.action !== "revoke_client" ||
      value.ok !== true
    ) {
      throw new Error("invalid_tunnel");
    }
    assertOnlyKeys(value, [
      "version",
      "kind",
      "action",
      "id",
      "clientId",
      "ok",
    ]);
    return {
      version: TUNNEL_PROTOCOL_VERSION,
      kind: "tunnel_control_result",
      action: "revoke_client",
      id: readIdentifier(value.id),
      clientId: readClientId(value.clientId),
      ok: true,
    };
  }

  throw new Error("invalid_tunnel");
}

function wireBytes(input: string | ArrayBuffer): Uint8Array {
  return typeof input === "string"
    ? new TextEncoder().encode(input)
    : new Uint8Array(input);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readIdentifier(value: unknown): string {
  if (typeof value !== "string" || value.length < 1 || value.length > 128) {
    throw new Error("invalid_tunnel");
  }
  return value;
}

function readClientId(value: unknown): string {
  const clientId = readIdentifier(value);
  if (!clientId.startsWith("client_")) throw new Error("invalid_tunnel");
  return clientId;
}

function assertOnlyKeys(
  value: Record<string, unknown>,
  allowed: readonly string[],
): void {
  const allowedSet = new Set(allowed);
  if (Object.keys(value).some((key) => !allowedSet.has(key))) {
    throw new Error("invalid_tunnel");
  }
}
