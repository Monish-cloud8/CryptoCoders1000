import { describe, expect, it } from "vitest";
import {
  MAX_FRAME_BYTES,
  MAX_MESSAGE_BYTES,
  boundedReplay,
  cursorRequiresResync,
  decode,
  encode,
  isMutation,
  isRemoteApiOperation,
  makeRequest,
  oversizeFallback,
} from "./protocol";

describe("relay protocol", () => {
  it("round trips a versioned request with a UUID id", () => {
    const request = makeRequest("projects.list");
    expect(decode(encode(request))).toEqual(request);
    expect(request.version).toBe(1);
  });

  it("rejects unsupported versions, malformed payloads, and unknown operations", () => {
    expect(() =>
      decode(
        JSON.stringify({
          version: 2,
          kind: "request",
          id: crypto.randomUUID(),
          operation: "ping",
          payload: {},
        }),
      ),
    ).toThrow("unsupported_protocol_version");
    expect(() => decode("not-json")).toThrow("invalid_request");
    expect(() =>
      decode(
        JSON.stringify({
          version: 1,
          kind: "request",
          id: crypto.randomUUID(),
          operation: "unknown",
          payload: {},
        }),
      ),
    ).toThrow("malformed_payload");
  });

  it("enforces the V1 message/frame bound and keeps oversize failures on the request", () => {
    expect(MAX_MESSAGE_BYTES).toBe(256 * 1024);
    expect(MAX_FRAME_BYTES).toBe(MAX_MESSAGE_BYTES);

    const request = makeRequest("projects.list");
    const oversizedResponse = {
      version: 1 as const,
      kind: "response" as const,
      id: request.id,
      operation: request.operation,
      payload: { data: "x".repeat(MAX_MESSAGE_BYTES) },
    };
    expect(() => encode(oversizedResponse)).toThrow("message_too_large");
    expect(oversizeFallback(oversizedResponse)).toEqual({
      version: 1,
      kind: "error",
      id: request.id,
      operation: request.operation,
      error: "message_too_large",
    });

    expect(() => decode("x".repeat(MAX_MESSAGE_BYTES + 1))).toThrow(
      "message_too_large",
    );
  });

  it("keeps replay bounded and rejects a stale cursor", () => {
    const events = boundedReplay(
      [{ sequence: 1 }, { sequence: 2 }],
      { sequence: 3 },
      2,
    );
    expect(events.map((event) => event.sequence)).toEqual([2, 3]);
    expect(cursorRequiresResync(events, 0)).toBe(true);
    expect(cursorRequiresResync(events, 2)).toBe(false);
  });

  it("keeps file writes mutating and output/file reads remote-only", () => {
    expect(isRemoteApiOperation("project.files.list")).toBe(true);
    expect(isRemoteApiOperation("workspaces.list")).toBe(true);
    expect(isRemoteApiOperation("project.git.status")).toBe(true);
    expect(isRemoteApiOperation("project.git.diff")).toBe(true);
    expect(isRemoteApiOperation("project.files.search")).toBe(true);
    expect(isRemoteApiOperation("providers.status.list")).toBe(true);
    expect(isRemoteApiOperation("project.file.read")).toBe(true);
    expect(isRemoteApiOperation("runtime.output.get")).toBe(true);
    expect(isRemoteApiOperation("runtime.models.list")).toBe(true);
    expect(isRemoteApiOperation("runtime.model.select")).toBe(true);
    expect(isRemoteApiOperation("attention.list")).toBe(true);
    expect(isRemoteApiOperation("manager.message.send")).toBe(true);
    expect(isRemoteApiOperation("manager.plan.approve")).toBe(true);
    expect(isRemoteApiOperation("manager.questions.answer")).toBe(true);
    expect(isMutation("project.file.write")).toBe(true);
    expect(isMutation("manager.message.send")).toBe(true);
    expect(isMutation("manager.plan.approve")).toBe(true);
    expect(isMutation("manager.plan.cancel")).toBe(true);
    expect(isMutation("manager.questions.answer")).toBe(true);
    expect(isMutation("project.file.read")).toBe(false);
    expect(isMutation("project.git.status")).toBe(false);
    expect(isMutation("project.files.search")).toBe(false);
    expect(isMutation("runtime.output.get")).toBe(false);
    expect(isMutation("runtime.models.list")).toBe(false);
    expect(isMutation("runtime.model.select")).toBe(true);
    expect(isRemoteApiOperation("workspace.sessions.start")).toBe(true);
    expect(isMutation("workspace.sessions.start")).toBe(true);
    expect(isRemoteApiOperation("workspace.session.start")).toBe(true);
    expect(isMutation("workspace.session.start")).toBe(true);
    for (const op of [
      "project.git.commit",
      "project.git.push",
      "project.git.checkout",
    ] as const) {
      expect(isRemoteApiOperation(op)).toBe(true);
      expect(isMutation(op)).toBe(true);
    }
  });

  it("routes agent conversation stop as a deduped remote mutation", () => {
    const request = makeRequest("agent.conversation.stop", {
      conversationId: "acv_one",
    });
    expect(decode(encode(request))).toEqual(request);
    expect(isRemoteApiOperation("agent.conversation.stop")).toBe(true);
    expect(isMutation("agent.conversation.stop")).toBe(true);
  });

  it("round-trips runtime model selection with an optional effort", () => {
    const withEffort = makeRequest("runtime.model.select", {
      sessionId: "sess_one",
      modelId: "gpt-6-astra",
      effort: "high",
    });
    expect(decode(encode(withEffort))).toEqual(withEffort);

    const withoutEffort = makeRequest("runtime.model.select", {
      sessionId: "sess_one",
      modelId: "gpt-6-astra",
    });
    expect(decode(encode(withoutEffort))).toEqual(withoutEffort);
  });

  it("keeps computer snapshots read-only and computer input mutating", () => {
    expect(isRemoteApiOperation("computer.status")).toBe(true);
    expect(isRemoteApiOperation("computer.snapshot")).toBe(true);
    expect(isRemoteApiOperation("computer.input")).toBe(true);
    expect(isMutation("computer.status")).toBe(false);
    expect(isMutation("computer.snapshot")).toBe(false);
    expect(isMutation("computer.input")).toBe(true);
  });

  it("treats authorized-device changes as mutations", () => {
    expect(isMutation("clients.list")).toBe(false);
    expect(isMutation("client.rename")).toBe(true);
    expect(isMutation("client.revoke")).toBe(true);
  });

  it("keeps Swarm and ProofCheck controls on the authenticated remote API", () => {
    expect(isRemoteApiOperation("swarm.dashboards.list")).toBe(true);
    expect(isRemoteApiOperation("agents.list")).toBe(true);
    expect(isRemoteApiOperation("agent.conversation.start")).toBe(true);
    expect(isMutation("agents.list")).toBe(false);
    expect(isMutation("agent.conversation.start")).toBe(true);
    expect(isRemoteApiOperation("proofcheck.workspaces.list")).toBe(true);
    expect(isMutation("swarm.message.send")).toBe(true);
    expect(isMutation("swarm.advance")).toBe(true);
    expect(isMutation("swarm.agent.restart")).toBe(true);
    expect(isMutation("proofcheck.workspace.create")).toBe(true);
    expect(isMutation("proofcheck.scan.start")).toBe(true);
    expect(isMutation("proofcheck.scan.cancel")).toBe(true);
    expect(isMutation("proofcheck.triage.set")).toBe(true);
  });

  it("keeps GPT-Live voice operations on the authenticated remote API", () => {
    for (const operation of [
      "voice.session.start",
      "voice.session.audio",
      "voice.session.command",
      "voice.session.stop",
    ] as const) {
      expect(isRemoteApiOperation(operation)).toBe(true);
      expect(isMutation(operation)).toBe(true);
      expect(decode(encode(makeRequest(operation)))).toEqual(
        expect.objectContaining({ operation }),
      );
    }
  });

  it("classifies automation and desktop-owned read parity operations", () => {
    for (const operation of [
      "automations.state",
      "automation.proof",
      "usage.token_activity",
      "skills.list",
      "plugins.state",
    ] as const) {
      expect(isRemoteApiOperation(operation)).toBe(true);
      expect(isMutation(operation)).toBe(false);
    }

    for (const operation of [
      "automation.create",
      "automation.update",
      "automation.enable",
      "automation.delete",
      "automation.run",
      "automation.cancel",
      "automation.approve",
      "automation.discard",
    ] as const) {
      expect(isRemoteApiOperation(operation)).toBe(true);
      expect(isMutation(operation)).toBe(true);
    }

    const request = makeRequest("automation.enable", {
      automationId: "auto_one",
      enabled: false,
    });
    expect(decode(encode(request))).toEqual(request);
  });
});
