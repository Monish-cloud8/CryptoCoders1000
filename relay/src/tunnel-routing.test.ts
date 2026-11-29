import { describe, expect, it } from "vitest";
import {
  expectedTunnelResponsePhase,
  isTunnelTarget,
  shouldResetTunnelClient,
  shouldTrackTunnelPending,
  startsTunnelEpoch,
  tunnelEpochMatches,
  tunnelPendingStorageKey,
  tunnelResponseMatchesPending,
  type TunnelPending,
} from "./tunnel-routing";

describe("relay tunnel routing v2", () => {
  const pending: TunnelPending = {
    clientId: "client_one",
    epoch: "epoch-new",
    id: "req-one",
    expectedPhase: "response",
    createdAt: 1,
  };

  it("tracks handshake/request responses but never stream frames", () => {
    expect(shouldTrackTunnelPending("client_hello")).toBe(true);
    expect(shouldTrackTunnelPending("client_auth")).toBe(true);
    expect(shouldTrackTunnelPending("request")).toBe(true);
    expect(shouldTrackTunnelPending("stream")).toBe(false);
    expect(expectedTunnelResponsePhase("client_hello")).toBe("server_hello");
    expect(expectedTunnelResponsePhase("client_auth")).toBe("server_auth");
    expect(expectedTunnelResponsePhase("request")).toBe("response");
    expect(expectedTunnelResponsePhase("stream")).toBeNull();
    expect(startsTunnelEpoch("client_hello")).toBe(true);
    expect(startsTunnelEpoch("request")).toBe(false);
  });

  it("keys pending work by clientId + epoch + id", () => {
    expect(
      tunnelPendingStorageKey("client_one", "epoch-a", "same-id"),
    ).not.toBe(tunnelPendingStorageKey("client_two", "epoch-a", "same-id"));
    expect(
      tunnelPendingStorageKey("client_one", "epoch-a", "same-id"),
    ).not.toBe(tunnelPendingStorageKey("client_one", "epoch-b", "same-id"));
  });

  it("drops epoch/phase/client mismatches and accepts only the pending response", () => {
    const response = {
      version: 2 as const,
      kind: "tunnel" as const,
      phase: "response" as const,
      id: "req-one",
      epoch: "epoch-new",
      clientId: "client_one",
      body: "ciphertext",
    };
    expect(tunnelResponseMatchesPending(pending, response)).toBe(true);
    expect(
      tunnelResponseMatchesPending(pending, {
        ...response,
        epoch: "epoch-old",
      }),
    ).toBe(false);
    expect(
      tunnelResponseMatchesPending(pending, {
        ...response,
        clientId: "client_two",
      }),
    ).toBe(false);
    expect(tunnelEpochMatches("epoch-new", "epoch-old")).toBe(false);
    expect(tunnelEpochMatches("epoch-new", "epoch-new")).toBe(true);
  });

  it("targets only the current physical socket for one client and epoch", () => {
    const attachment = {
      connectionId: "conn-new",
      clientId: "client_one",
      tunnelV2: true,
      tunnelEpoch: "epoch-new",
    };
    expect(
      isTunnelTarget(attachment, "conn-new", "client_one", "epoch-new"),
    ).toBe(true);
    expect(
      isTunnelTarget(attachment, "conn-old", "client_one", "epoch-new"),
    ).toBe(false);
    expect(
      isTunnelTarget(attachment, "conn-new", "client_two", "epoch-new"),
    ).toBe(false);
    expect(
      isTunnelTarget(attachment, "conn-new", "client_one", "epoch-old"),
    ).toBe(false);
  });

  it("resets only Tunnel V2 clients when Desktop reconnects", () => {
    expect(shouldResetTunnelClient({ tunnelV2: true })).toBe(true);
    expect(shouldResetTunnelClient({ tunnelV2: false })).toBe(false);
    expect(shouldResetTunnelClient({})).toBe(false);
  });
});
