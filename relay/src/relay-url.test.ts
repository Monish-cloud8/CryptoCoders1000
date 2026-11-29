import { describe, expect, it } from "vitest";
import {
  canonicalHttpOrigin,
  canonicalWebSocketOrigin,
  relayRoomURL,
  relayWebSocketURL,
} from "./relay-url";

describe("relay URL canonicalization", () => {
  it("normalizes HTTP and WebSocket origins without carrying path/query state", () => {
    expect(canonicalHttpOrigin("wss://Relay.Example:443/path?q=1#x")).toBe(
      "https://relay.example",
    );
    expect(
      canonicalWebSocketOrigin("https://Relay.Example:443/path?q=1#x"),
    ).toBe("wss://relay.example");
  });

  it("builds canonical V1 public and internal socket URLs", () => {
    const deviceId = "desktop_550e8400-e29b-41d4-a716-446655440000";
    expect(
      relayWebSocketURL("https://relay.example/base?q=1", deviceId).href,
    ).toBe(`wss://relay.example/ws/${deviceId}`);
    expect(relayRoomURL("wss://relay.example/base?q=1", deviceId).href).toBe(
      `https://relay.example/room?device_id=${deviceId}`,
    );
  });

  it("rejects credential-bearing and unsupported relay URLs", () => {
    expect(() => canonicalHttpOrigin("https://user@relay.example")).toThrow(
      "invalid_relay_url",
    );
    expect(() => canonicalHttpOrigin("ftp://relay.example")).toThrow(
      "invalid_relay_url",
    );
  });
});
