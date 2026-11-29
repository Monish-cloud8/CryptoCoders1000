import { describe, expect, it, vi } from "vitest";
import { encode, makeRequest } from "./protocol";
import { encodeTunnelMessage } from "./tunnel-protocol";

vi.mock("cloudflare:workers", () => ({ DurableObject: class {} }));

import { DeviceRoom } from "./device-room";
import { RELAY_CLOSE } from "./control-contract";
import {
  classifyClientOperation,
  isEphemeralEventType,
  shouldTrackPending,
} from "./routing";
import { hashCredential } from "./auth";

describe("device room routing policy", () => {
  it("handles ping and status locally", () => {
    expect(classifyClientOperation("ping", false)).toBe("local");
    expect(classifyClientOperation("desktop.status", false)).toBe("local");
    expect(classifyClientOperation("clients.list", false)).toBe("local");
    expect(classifyClientOperation("client.rename", false)).toBe("local");
    expect(classifyClientOperation("client.revoke", false)).toBe("local");
  });

  it("routes only the allowlisted Proofstack operations to an online desktop", () => {
    expect(classifyClientOperation("projects.list", true)).toBe("desktop");
    expect(classifyClientOperation("project.git.status", true)).toBe("desktop");
    expect(classifyClientOperation("project.git.diff", true)).toBe("desktop");
    expect(classifyClientOperation("project.files.search", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("providers.status.list", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("project.files.list", true)).toBe("desktop");
    expect(classifyClientOperation("project.file.read", true)).toBe("desktop");
    expect(classifyClientOperation("project.file.write", true)).toBe("desktop");
    expect(classifyClientOperation("runtime.output.get", true)).toBe("desktop");
    expect(classifyClientOperation("runtime.models.list", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("runtime.model.select", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("attention.list", true)).toBe("desktop");
    expect(classifyClientOperation("manager.message.send", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("manager.plan.approve", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("manager.questions.answer", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("session.message.send", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("agent.conversation.stop", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("agents.list", true)).toBe("desktop");
    expect(classifyClientOperation("agent.conversation.start", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("desktop.authenticate", true)).toBe(
      "unsupported",
    );
    expect(classifyClientOperation("runtime.input.send", true)).toBe("desktop");
    expect(classifyClientOperation("runtime.interrupt", true)).toBe("desktop");
    expect(classifyClientOperation("runtime.stop", true)).toBe("desktop");
    expect(classifyClientOperation("runtime.resize", true)).toBe("desktop");
    expect(classifyClientOperation("computer.status", true)).toBe("desktop");
    expect(classifyClientOperation("computer.snapshot", true)).toBe("desktop");
    expect(classifyClientOperation("computer.input", true)).toBe("desktop");
    expect(classifyClientOperation("automations.state", true)).toBe("desktop");
    expect(classifyClientOperation("automation.create", true)).toBe("desktop");
    expect(classifyClientOperation("automation.proof", true)).toBe("desktop");
    expect(classifyClientOperation("usage.token_activity", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("skills.list", true)).toBe("desktop");
    expect(classifyClientOperation("plugins.state", true)).toBe("desktop");
    expect(classifyClientOperation("voice.session.start", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("voice.session.audio", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("voice.session.command", true)).toBe(
      "desktop",
    );
    expect(classifyClientOperation("voice.session.stop", true)).toBe("desktop");
  });

  it("does not track live audio as a pending mutation and keeps voice events ephemeral", () => {
    expect(shouldTrackPending("voice.session.audio")).toBe(false);
    expect(shouldTrackPending("voice.session.start")).toBe(true);
    expect(shouldTrackPending("voice.session.stop")).toBe(true);
    expect(isEphemeralEventType("voice-output-audio-delta")).toBe(true);
    expect(isEphemeralEventType("assistant-message")).toBe(false);
  });

  it("returns offline for a valid operation without a desktop", () => {
    expect(classifyClientOperation("projects.list", false)).toBe("offline");
    expect(classifyClientOperation("automations.state", false)).toBe("offline");
  });
});

describe("device room transport binding", () => {
  it("does not downgrade a V2 credential to V1 plaintext or survive revocation", async () => {
    const storage = new MemoryStorage();
    const sockets: FakeSocket[] = [];
    const ctx = {
      storage,
      getWebSockets: () => sockets as unknown as WebSocket[],
      setWebSocketAutoResponse: () => undefined,
      acceptWebSocket: () => undefined,
    };
    const room = Object.create(DeviceRoom.prototype) as any;
    room.ctx = ctx;

    const credentialHash = await hashCredential("credential");
    const clientId = "client_v2";
    await storage.put(`client:${credentialHash}`, {
      clientId,
      createdAt: 1,
      ownerUserId: "owner_one",
      tunnelV2: true,
    });
    await storage.put("clientIndex", [credentialHash]);

    const socket = new FakeSocket({
      role: "pending",
      deviceId: "desktop_00000000-0000-4000-8000-000000000000",
      connectionId: "connection_one",
      joinedAt: 1,
    });
    sockets.push(socket);

    const authenticated = await (room as any).authenticateClient(
      socket,
      socket.deserializeAttachment(),
      makeRequest("client.authenticate", { credential: "credential" }),
    );
    expect(authenticated.tunnelV2).toBe(true);

    await room.webSocketMessage(
      socket as unknown as WebSocket,
      encode(makeRequest("projects.list")),
    );
    expect(socket.closed).toEqual({ code: 1008, reason: "invalid_request" });
    expect(socket.sent.map((message) => JSON.parse(message).kind)).toEqual([
      "response",
    ]);

    await (room as any).revokeClient(clientId);
    socket.closed = undefined;
    await room.webSocketMessage(
      socket as unknown as WebSocket,
      encodeTunnelMessage({
        version: 2,
        kind: "tunnel",
        phase: "client_hello",
        id: "hello",
        epoch: "epoch_one",
        body: "opaque",
      }),
    );
    expect(socket.closed).toEqual({ code: 4001, reason: "replaced" });
  });

  it("publicly revokes a legacy client and closes its live socket", async () => {
    const storage = new MemoryStorage();
    const target = new FakeSocket({
      role: "client",
      clientId: "client_target",
      deviceId: "desktop_00000000-0000-4000-8000-000000000000",
      connectionId: "target_connection",
      joinedAt: 1,
    });
    const requester = new FakeSocket({
      role: "client",
      clientId: "client_requester",
      deviceId: "desktop_00000000-0000-4000-8000-000000000000",
      connectionId: "requester_connection",
      joinedAt: 1,
    });
    const sockets = [target, requester];
    const room = Object.create(DeviceRoom.prototype) as any;
    room.ctx = {
      storage,
      getWebSockets: () => sockets as unknown as WebSocket[],
      setWebSocketAutoResponse: () => undefined,
      acceptWebSocket: () => undefined,
    };

    const targetHash = await hashCredential("target-credential");
    await storage.put(`client:${targetHash}`, {
      clientId: "client_target",
      createdAt: 1,
      ownerUserId: "owner_one",
      tunnelV2: false,
    });
    await storage.put("clientIndex", [targetHash]);

    await (room as any).handleClientMessage(
      requester,
      requester.deserializeAttachment(),
      makeRequest("client.revoke", { clientId: "client_target" }),
    );

    expect(JSON.parse(requester.sent[0])).toMatchObject({
      kind: "response",
      operation: "client.revoke",
      payload: { ok: true },
    });
    expect(target.closed).toEqual(RELAY_CLOSE.revoked);
    await expect(storage.get(`client:${targetHash}`)).resolves.toBeUndefined();
  });
});

class MemoryStorage {
  private readonly values = new Map<string, unknown>();

  async get<T>(key: string): Promise<T | undefined> {
    return this.values.get(key) as T | undefined;
  }

  async put<T>(key: string, value: T): Promise<void> {
    this.values.set(key, value);
  }

  async delete(key: string): Promise<boolean> {
    return this.values.delete(key);
  }

  async setAlarm(): Promise<void> {}

  async deleteAlarm(): Promise<void> {}
}

class FakeSocket {
  readonly sent: string[] = [];
  closed?: { code: number; reason: string };

  constructor(private attachment: unknown) {}

  serializeAttachment(value: unknown): void {
    this.attachment = value;
  }

  deserializeAttachment(): unknown {
    return this.attachment;
  }

  send(message: string): void {
    this.sent.push(message);
  }

  close(code: number, reason: string): void {
    this.closed = { code, reason };
  }
}
