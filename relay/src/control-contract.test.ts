import { describe, expect, it, vi } from "vitest";
import fixture from "../fixtures/control-contract-v1.json";
import {
  MAX_FRAME_BYTES,
  MAX_MESSAGE_BYTES,
  PROTOCOL_VERSION,
  RELAY_CLOSE,
  RELAY_CONTROL_CONTRACT,
  closeWebSocket,
  connectionIsStale,
  connectionLivenessDeadline,
  nextMaintenanceDeadline,
  policyClose,
} from "./control-contract";

describe("relay control contract", () => {
  it("matches the language-neutral V1 fixture", () => {
    expect(RELAY_CONTROL_CONTRACT).toEqual(fixture);
    expect(PROTOCOL_VERSION).toBe(1);
    expect(MAX_MESSAGE_BYTES).toBe(256 * 1024);
    expect(MAX_FRAME_BYTES).toBe(MAX_MESSAGE_BYTES);
  });

  it("keeps existing V1 close codes and reasons stable", () => {
    expect(policyClose("authentication_failed")).toEqual({
      code: 1008,
      reason: "authentication_failed",
    });
    expect(policyClose("arbitrary exception detail")).toEqual({
      code: 1008,
      reason: "invalid_request",
    });
    expect(RELAY_CLOSE.replaced).toEqual({ code: 4001, reason: "replaced" });
    expect(RELAY_CLOSE.revoked).toEqual({ code: 4003, reason: "revoked" });
    expect(RELAY_CLOSE.backpressure).toEqual({
      code: 1013,
      reason: "backpressure",
    });
  });

  it("expires pending handshakes and authenticated clients but not desktop raw-ping sockets", () => {
    const joinedAt = 1_000;
    const pending = { role: "pending" as const, joinedAt };
    const client = {
      role: "client" as const,
      joinedAt,
      lastActivityAt: 10_000,
    };
    const desktop = {
      role: "desktop" as const,
      joinedAt,
      lastActivityAt: 10_000,
    };

    expect(connectionLivenessDeadline(pending)).toBe(16_000);
    expect(connectionIsStale(pending, 15_999)).toBe(false);
    expect(connectionIsStale(pending, 16_000)).toBe(true);
    expect(connectionLivenessDeadline(client)).toBe(100_000);
    expect(connectionIsStale(client, 100_000)).toBe(true);
    expect(connectionLivenessDeadline(desktop)).toBeNull();
  });

  it("schedules maintenance at the earliest replay or liveness deadline", () => {
    expect(
      nextMaintenanceDeadline(200_000, [
        { role: "desktop", joinedAt: 1_000 },
        { role: "client", joinedAt: 20_000 },
      ]),
    ).toBe(110_000);
    expect(
      nextMaintenanceDeadline(50_000, [{ role: "client", joinedAt: 20_000 }]),
    ).toBe(50_000);
  });

  it("closes through the stable descriptor and tolerates an already-closed socket", () => {
    const close = vi.fn();
    closeWebSocket({ close }, RELAY_CLOSE.heartbeatTimeout);
    expect(close).toHaveBeenCalledWith(4008, "heartbeat_timeout");

    closeWebSocket(
      {
        close() {
          throw new Error("already closed");
        },
      },
      RELAY_CLOSE.heartbeatTimeout,
    );
  });
});
