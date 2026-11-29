import { describe, expect, it } from "vitest";
import fixture from "../fixtures/tunnel-contract-v2.json";
import { encode, makeRequest } from "./protocol";
import {
  MAX_TUNNEL_MESSAGE_BYTES,
  TUNNEL_PROTOCOL_VERSION,
  TUNNEL_RESET_CLOSE,
  decodeAuthenticatedRelayMessage,
  decodeTunnelMessage,
  encodeTunnelMessage,
  makeTunnelError,
  isTunnelV2Requested,
} from "./tunnel-protocol";

describe("relay tunnel protocol v2", () => {
  it("matches the documented fixture and leaves V1 decoding untouched", () => {
    expect(TUNNEL_PROTOCOL_VERSION).toBe(fixture.version);
    expect(MAX_TUNNEL_MESSAGE_BYTES).toBe(fixture.maxEncodedMessageBytes);

    const v1 = makeRequest("projects.list");
    expect(decodeAuthenticatedRelayMessage(encode(v1), "client")).toEqual(v1);
    expect(isTunnelV2Requested({ lastSequence: 0 })).toBe(false);
    expect(isTunnelV2Requested({ tunnelVersion: 2, lastSequence: 0 })).toBe(
      true,
    );
  });

  it("treats the encrypted body as an opaque string", () => {
    const envelope = {
      version: 2 as const,
      kind: "tunnel" as const,
      phase: "request" as const,
      id: "req-opaque",
      epoch: "epoch-a",
      body: JSON.stringify({
        operation: "this.must.not.be.parsed",
        payload: { eventType: "also-opaque", error: "app-error" },
      }),
    };
    expect(
      decodeTunnelMessage(encodeTunnelMessage(envelope), "client"),
    ).toEqual(envelope);
    expect(() =>
      decodeTunnelMessage(
        JSON.stringify({
          ...envelope,
          deviceCredential: "must-never-be-plaintext",
        }),
        "client",
      ),
    ).toThrow("invalid_tunnel");
  });

  it("rejects a client-supplied clientId instead of trusting it", () => {
    expect(() =>
      decodeTunnelMessage(
        JSON.stringify({
          version: 2,
          kind: "tunnel",
          phase: "request",
          id: "req-spoof",
          epoch: "epoch-a",
          clientId: "client_attacker",
          body: "ciphertext",
        }),
        "client",
      ),
    ).toThrow("spoofed_client_id");
  });

  it("requires desktop tunnel frames to carry a mapped outer clientId", () => {
    expect(() =>
      decodeTunnelMessage(
        JSON.stringify({
          version: 2,
          kind: "tunnel",
          phase: "response",
          id: "req-one",
          epoch: "epoch-a",
          body: "ciphertext",
        }),
        "desktop",
      ),
    ).toThrow("invalid_tunnel");
  });

  it("uses a separate 384 KiB encoded cap without relaxing V1", () => {
    expect(MAX_TUNNEL_MESSAGE_BYTES).toBe(384 * 1024);
    const nearLimit = {
      version: 2 as const,
      kind: "tunnel" as const,
      phase: "stream" as const,
      id: "stream-one",
      epoch: "epoch-a",
      body: "x".repeat(300 * 1024),
    };
    expect(() => encodeTunnelMessage(nearLimit)).not.toThrow();
    expect(() =>
      encodeTunnelMessage({ ...nearLimit, body: "x".repeat(384 * 1024) }),
    ).toThrow("message_too_large");

    const oversizedV1 = JSON.stringify({
      version: 1,
      kind: "request",
      id: crypto.randomUUID(),
      operation: "projects.list",
      payload: { data: "x".repeat(256 * 1024) },
    });
    expect(() =>
      decodeAuthenticatedRelayMessage(oversizedV1, "client"),
    ).toThrow("message_too_large");
  });

  it("round trips relay tunnel errors and desktop revoke control", () => {
    const error = makeTunnelError("req-reset", "epoch-a", "tunnel_reset", true);
    expect(decodeTunnelMessage(encodeTunnelMessage(error))).toEqual(error);

    const control = {
      version: 2 as const,
      kind: "tunnel_control" as const,
      action: "revoke_client" as const,
      id: "ctl-one",
      clientId: "client_123",
    };
    expect(
      decodeTunnelMessage(encodeTunnelMessage(control), "desktop"),
    ).toEqual(control);
    expect(() =>
      decodeTunnelMessage(encodeTunnelMessage(control), "client"),
    ).toThrow("invalid_tunnel");
  });

  it("defines a retryable service-restart reset for desktop replacement", () => {
    expect(TUNNEL_RESET_CLOSE).toEqual({
      code: fixture.resetClose.code,
      reason: fixture.resetClose.reason,
    });
    expect(fixture.resetClose.retryable).toBe(true);
  });
});
