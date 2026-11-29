function parseRelayURL(input: string | URL): URL {
  const url = input instanceof URL ? new URL(input.href) : new URL(input);
  if (url.username || url.password) throw new Error("invalid_relay_url");
  if (!["http:", "https:", "ws:", "wss:"].includes(url.protocol)) {
    throw new Error("invalid_relay_url");
  }
  return url;
}

export function canonicalHttpOrigin(input: string | URL): string {
  const url = parseRelayURL(input);
  if (url.protocol === "ws:") url.protocol = "http:";
  if (url.protocol === "wss:") url.protocol = "https:";
  return url.origin;
}

export function canonicalWebSocketOrigin(input: string | URL): string {
  const url = parseRelayURL(input);
  if (url.protocol === "http:") url.protocol = "ws:";
  if (url.protocol === "https:") url.protocol = "wss:";
  return url.origin;
}

export function relayWebSocketURL(input: string | URL, deviceId: string): URL {
  const url = new URL(canonicalWebSocketOrigin(input));
  url.pathname = `/ws/${encodeURIComponent(deviceId)}`;
  return url;
}

export function relayRoomURL(input: string | URL, deviceId: string): URL {
  const url = new URL(canonicalHttpOrigin(input));
  url.pathname = "/room";
  url.searchParams.set("device_id", deviceId);
  return url;
}
