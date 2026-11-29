export {
  MAX_FRAME_BYTES,
  MAX_MESSAGE_BYTES,
  PROTOCOL_VERSION,
} from "./control-contract";
import { MAX_MESSAGE_BYTES, PROTOCOL_VERSION } from "./control-contract";

export type Operation =
  | "ping"
  | "desktop.status"
  | "projects.list"
  | "workspaces.list"
  | "project.sessions.list"
  | "project.git.status"
  | "project.git.diff"
  | "project.files.search"
  | "providers.status.list"
  | "automations.state"
  | "automation.create"
  | "automation.update"
  | "automation.enable"
  | "automation.delete"
  | "automation.run"
  | "automation.cancel"
  | "automation.proof"
  | "automation.approve"
  | "automation.discard"
  | "usage.token_activity"
  | "skills.list"
  | "plugins.state"
  | "agents.list"
  | "agent.conversation.start"
  | "project.files.list"
  | "project.file.read"
  | "project.file.write"
  | "agent.run.events.list"
  | "attention.list"
  | "manager.message.send"
  | "manager.plan.approve"
  | "manager.plan.cancel"
  | "manager.questions.answer"
  | "session.get"
  | "session.history.get"
  | "session.message.send"
  | "agent.conversation.stop"
  | "runtime.input.send"
  | "runtime.interrupt"
  | "runtime.stop"
  | "runtime.resize"
  | "runtime.output.get"
  | "runtime.models.list"
  | "runtime.model.select"
  | "computer.status"
  | "computer.snapshot"
  | "computer.input"
  | "workspace.sessions.start"
  | "workspace.session.start"
  | "project.git.commit"
  | "project.git.push"
  | "project.git.checkout"
  | "swarm.dashboards.list"
  | "swarm.message.send"
  | "swarm.advance"
  | "swarm.agent.restart"
  | "proofcheck.workspaces.list"
  | "proofcheck.workspace.create"
  | "proofcheck.scan.start"
  | "proofcheck.scan.cancel"
  | "proofcheck.triage.set"
  | "voice.session.start"
  | "voice.session.audio"
  | "voice.session.command"
  | "voice.session.stop"
  | "clients.list"
  | "client.rename"
  | "client.revoke"
  | "desktop.authenticate"
  | "desktop.pairing.create"
  | "client.pair"
  | "client.authenticate";

export type RemoteErrorCode =
  | "not_found"
  | "invalid_request"
  | "unsupported_protocol_version"
  | "unsupported_operation"
  | "malformed_payload"
  | "message_too_large"
  | "project_not_found"
  | "session_not_found"
  | "conversation_not_found"
  | "session_unavailable"
  | "device_offline"
  | "authentication_failed"
  | "pairing_invalid"
  | "pairing_expired"
  | "pairing_used"
  | "rate_limited"
  | "resync_required"
  | "duplicate_request"
  | "provider_unavailable"
  | "permission_denied"
  | "conflict"
  | "internal";

export type RequestEnvelope = {
  version: typeof PROTOCOL_VERSION;
  kind: "request";
  id: string;
  operation: Operation;
  payload: unknown;
};

export type ResponseEnvelope = {
  version: typeof PROTOCOL_VERSION;
  kind: "response";
  id: string;
  operation: Operation;
  payload: unknown;
};

export type ErrorEnvelope = {
  version: typeof PROTOCOL_VERSION;
  kind: "error";
  id: string;
  operation: Operation | null;
  error: RemoteErrorCode;
};

export type EventEnvelope = {
  version: typeof PROTOCOL_VERSION;
  kind: "event";
  id: string;
  sequence: number | null;
  eventType: string;
  projectId: string | null;
  sessionId: string | null;
  conversationId: string | null;
  payload: unknown;
};

export type WireEnvelope =
  | RequestEnvelope
  | ResponseEnvelope
  | ErrorEnvelope
  | EventEnvelope;

export type SessionTarget =
  | { kind: "runtime_session"; id: string }
  | { kind: "agent_run"; id: string }
  | { kind: "agent_conversation"; id: string };

const operations = new Set<Operation>([
  "ping",
  "desktop.status",
  "projects.list",
  "workspaces.list",
  "project.sessions.list",
  "project.git.status",
  "project.git.diff",
  "project.files.search",
  "providers.status.list",
  "automations.state",
  "automation.create",
  "automation.update",
  "automation.enable",
  "automation.delete",
  "automation.run",
  "automation.cancel",
  "automation.proof",
  "automation.approve",
  "automation.discard",
  "usage.token_activity",
  "skills.list",
  "plugins.state",
  "agents.list",
  "agent.conversation.start",
  "project.files.list",
  "project.file.read",
  "project.file.write",
  "agent.run.events.list",
  "attention.list",
  "manager.message.send",
  "manager.plan.approve",
  "manager.plan.cancel",
  "manager.questions.answer",
  "session.get",
  "session.history.get",
  "session.message.send",
  "agent.conversation.stop",
  "runtime.input.send",
  "runtime.interrupt",
  "runtime.stop",
  "runtime.resize",
  "runtime.output.get",
  "runtime.models.list",
  "runtime.model.select",
  "computer.status",
  "computer.snapshot",
  "computer.input",
  "workspace.sessions.start",
  "workspace.session.start",
  "project.git.commit",
  "project.git.push",
  "project.git.checkout",
  "swarm.dashboards.list",
  "swarm.message.send",
  "swarm.advance",
  "swarm.agent.restart",
  "proofcheck.workspaces.list",
  "proofcheck.workspace.create",
  "proofcheck.scan.start",
  "proofcheck.scan.cancel",
  "proofcheck.triage.set",
  "voice.session.start",
  "voice.session.audio",
  "voice.session.command",
  "voice.session.stop",
  "clients.list",
  "client.rename",
  "client.revoke",
  "desktop.authenticate",
  "desktop.pairing.create",
  "client.pair",
  "client.authenticate",
]);

export function isRemoteApiOperation(operation: Operation): boolean {
  return [
    "projects.list",
    "workspaces.list",
    "project.sessions.list",
    "project.git.status",
    "project.git.diff",
    "project.files.search",
    "providers.status.list",
    "automations.state",
    "automation.create",
    "automation.update",
    "automation.enable",
    "automation.delete",
    "automation.run",
    "automation.cancel",
    "automation.proof",
    "automation.approve",
    "automation.discard",
    "usage.token_activity",
    "skills.list",
    "plugins.state",
    "agents.list",
    "agent.conversation.start",
    "project.files.list",
    "project.file.read",
    "project.file.write",
    "agent.run.events.list",
    "attention.list",
    "manager.message.send",
    "manager.plan.approve",
    "manager.plan.cancel",
    "manager.questions.answer",
    "session.get",
    "session.history.get",
    "session.message.send",
    "agent.conversation.stop",
    "runtime.input.send",
    "runtime.interrupt",
    "runtime.stop",
    "runtime.resize",
    "runtime.output.get",
    "runtime.models.list",
    "runtime.model.select",
    "computer.status",
    "computer.snapshot",
    "computer.input",
    "workspace.sessions.start",
    "workspace.session.start",
    "project.git.commit",
    "project.git.push",
    "project.git.checkout",
    "swarm.dashboards.list",
    "swarm.message.send",
    "swarm.advance",
    "swarm.agent.restart",
    "proofcheck.workspaces.list",
    "proofcheck.workspace.create",
    "proofcheck.scan.start",
    "proofcheck.scan.cancel",
    "proofcheck.triage.set",
    "voice.session.start",
    "voice.session.audio",
    "voice.session.command",
    "voice.session.stop",
  ].includes(operation);
}

export function isMutation(operation: Operation): boolean {
  return [
    "session.message.send",
    "agent.conversation.start",
    "agent.conversation.stop",
    "runtime.input.send",
    "runtime.interrupt",
    "runtime.stop",
    "runtime.resize",
    "runtime.model.select",
    "computer.input",
    "project.file.write",
    "automation.create",
    "automation.update",
    "automation.enable",
    "automation.delete",
    "automation.run",
    "automation.cancel",
    "automation.approve",
    "automation.discard",
    "manager.message.send",
    "manager.plan.approve",
    "manager.plan.cancel",
    "manager.questions.answer",
    "workspace.sessions.start",
    "workspace.session.start",
    "project.git.commit",
    "project.git.push",
    "project.git.checkout",
    "swarm.message.send",
    "swarm.advance",
    "swarm.agent.restart",
    "proofcheck.workspace.create",
    "proofcheck.scan.start",
    "proofcheck.scan.cancel",
    "proofcheck.triage.set",
    "voice.session.start",
    "voice.session.audio",
    "voice.session.command",
    "voice.session.stop",
    "client.rename",
    "client.revoke",
  ].includes(operation);
}

export function makeRequest(
  operation: Operation,
  payload: unknown = {},
): RequestEnvelope {
  return {
    version: PROTOCOL_VERSION,
    kind: "request",
    id: crypto.randomUUID(),
    operation,
    payload,
  };
}

export function makeResponse(
  request: RequestEnvelope,
  payload: unknown,
): ResponseEnvelope {
  return {
    version: PROTOCOL_VERSION,
    kind: "response",
    id: request.id,
    operation: request.operation,
    payload,
  };
}

export function makeError(
  id: string,
  operation: Operation | null,
  error: RemoteErrorCode,
): ErrorEnvelope {
  return { version: PROTOCOL_VERSION, kind: "error", id, operation, error };
}

/**
 * What to put on the wire when the real envelope cannot be encoded.
 *
 * `encode` refuses anything past MAX_MESSAGE_BYTES, which is a payload problem,
 * not a transport one. The relay used to answer it by closing the client socket:
 * one oversized response (a full terminal capture serialized past the cap)
 * dropped every frame still in flight and the phone reconnected into the same
 * trap, which the operator sees as Online ↔ Offline flapping. Answer the request
 * instead so it resolves, and let the caller drop an event that has no request
 * waiting for it.
 */
export function oversizeFallback(envelope: WireEnvelope): ErrorEnvelope | null {
  if (envelope.kind === "response") {
    return makeError(envelope.id, envelope.operation, "message_too_large");
  }
  if (envelope.kind === "error") {
    return makeError(envelope.id, envelope.operation, "message_too_large");
  }
  return null;
}

export function encode(envelope: WireEnvelope): string {
  const encoded = JSON.stringify(envelope);
  if (new TextEncoder().encode(encoded).byteLength > MAX_MESSAGE_BYTES) {
    throw new Error("message_too_large");
  }
  return encoded;
}

export function decode(input: string | ArrayBuffer): WireEnvelope {
  const bytes =
    typeof input === "string"
      ? new TextEncoder().encode(input)
      : new Uint8Array(input);
  if (bytes.byteLength > MAX_MESSAGE_BYTES)
    throw new Error("message_too_large");
  let value: unknown;
  try {
    value = JSON.parse(new TextDecoder().decode(bytes));
  } catch {
    throw new Error("invalid_request");
  }
  if (!isRecord(value)) throw new Error("malformed_payload");
  if (value.version !== PROTOCOL_VERSION)
    throw new Error("unsupported_protocol_version");
  if (typeof value.kind !== "string") throw new Error("malformed_payload");
  if (
    !["request", "response", "error", "event"].includes(value.kind as string)
  ) {
    throw new Error("malformed_payload");
  }
  if (
    typeof value.id !== "string" ||
    value.id.length < 1 ||
    value.id.length > 128
  ) {
    throw new Error("invalid_request");
  }
  if (value.kind === "request") {
    if (!isOperation(value.operation)) throw new Error("malformed_payload");
    if (!isUuid(value.id)) throw new Error("invalid_request");
    return value as unknown as RequestEnvelope;
  }
  if (value.kind === "response") {
    if (!isOperation(value.operation)) throw new Error("malformed_payload");
    return value as unknown as ResponseEnvelope;
  }
  if (value.kind === "error") {
    if (value.operation !== null && !isOperation(value.operation))
      throw new Error("malformed_payload");
    if (typeof value.error !== "string") throw new Error("malformed_payload");
    return value as unknown as ErrorEnvelope;
  }
  if (value.sequence !== null && typeof value.sequence !== "number")
    throw new Error("malformed_payload");
  return value as unknown as EventEnvelope;
}

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function isUuid(value: string): boolean {
  return /^[0-9a-f]{8}-[0-9a-f]{4}-[1-5][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i.test(
    value,
  );
}

function isOperation(value: unknown): value is Operation {
  return typeof value === "string" && operations.has(value as Operation);
}

export function boundedReplay<T>(events: T[], event: T, capacity: number): T[] {
  return [...events, event].slice(-capacity);
}

export function cursorRequiresResync(
  events: Array<{ sequence: number | null }>,
  lastSequence: number,
): boolean {
  const first = events.find((event) => event.sequence !== null)?.sequence;
  return typeof first === "number" && lastSequence < first - 1;
}
