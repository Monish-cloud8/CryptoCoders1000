import { isRemoteApiOperation, type Operation } from "./protocol";

export function classifyClientOperation(
  operation: Operation,
  desktopOnline: boolean,
): "local" | "desktop" | "offline" | "unsupported" {
  if (
    operation === "ping" ||
    operation === "desktop.status" ||
    operation === "clients.list" ||
    operation === "client.rename" ||
    operation === "client.revoke"
  )
    return "local";
  if (!isRemoteApiOperation(operation)) return "unsupported";
  return desktopOnline ? "desktop" : "offline";
}

// GPT-Live input audio is an unacked stream. Tracking each 100 ms chunk as a
// pending request would fill the Durable Object queue in seconds and then
// reject session stop/command as rate_limited.
export function shouldTrackPending(operation: Operation): boolean {
  return operation !== "voice.session.audio";
}

// Live voice frames are transient. They must not consume the sequenced
// replay cursor used by reconnecting control-plane clients.
export function isEphemeralEventType(eventType: string): boolean {
  return eventType.startsWith("voice-");
}
