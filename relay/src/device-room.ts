import { DurableObject } from "cloudflare:workers";
import {
  boundedReplay,
  cursorRequiresResync,
  decode,
  encode,
  makeError,
  makeResponse,
  oversizeFallback,
  type ErrorEnvelope,
  type EventEnvelope,
  type Operation,
  type RequestEnvelope,
  type ResponseEnvelope,
  type WireEnvelope,
} from "./protocol";
import {
  classifyClientOperation,
  isEphemeralEventType,
  shouldTrackPending,
} from "./routing";
import {
  type ClientRecord,
  type PairingRecord,
  clientRequiresTunnelV2,
  equalCredential,
  hashCredential,
  newCredential,
  pairingState,
  registrationAccepts,
  validDeviceId,
} from "./auth";
import { verifySupabaseAccessToken } from "./supabase";
import {
  RELAY_CLOSE,
  closeWebSocket,
  connectionIsStale,
  nextMaintenanceDeadline,
  policyClose,
  type RelayConnectionActivity,
} from "./control-contract";
import {
  TUNNEL_PROTOCOL_VERSION,
  TUNNEL_RESET_CLOSE,
  decodeAuthenticatedRelayMessage,
  encodeTunnelMessage,
  isTunnelMessage,
  isTunnelV2Requested,
  makeTunnelError,
  type ClientTunnelEnvelope,
  type DesktopTunnelEnvelope,
  type TunnelControl,
  type TunnelMessage,
} from "./tunnel-protocol";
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

export interface Env {
  DEVICE_ROOMS: DurableObjectNamespace;
  SUPABASE_URL?: string;
  SUPABASE_PUBLISHABLE_KEY?: string;
}

type Role = "pending" | "desktop" | "client";

type ConnectionAttachment = {
  role: Role;
  deviceId: string;
  connectionId: string;
  clientId?: string;
  ownerUserId?: string;
  joinedAt: number;
  lastActivityAt?: number;
  tunnelV2?: boolean;
  tunnelEpoch?: string;
};

type PendingRequest = {
  clientId: string;
  createdAt: number;
};

const REPLAY_CAPACITY = 256;
const REPLAY_TTL_MS = 10 * 60 * 1000;
const MAX_PAIRINGS = 32;
const MAX_CLIENTS = 64;
const MAX_PENDING = 256;
const MAX_TUNNEL_PENDING = 256;
const PENDING_TTL_MS = 5 * 60 * 1000;
const PAIRING_TTL_MS = 5 * 60 * 1000;
const PAIRING_FAILURE_LIMIT = 10;
const PAIRING_FAILURE_WINDOW_MS = 60 * 1000;

export class DeviceRoom extends DurableObject<Env> {
  async fetch(request: Request): Promise<Response> {
    if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
      return new Response("WebSocket upgrade required", { status: 426 });
    }
    const deviceId = new URL(request.url).searchParams.get("device_id");
    if (!deviceId || !validDeviceId(deviceId)) {
      return new Response("Invalid device", { status: 400 });
    }
    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    const attachment: ConnectionAttachment = {
      role: "pending",
      deviceId,
      connectionId: crypto.randomUUID(),
      joinedAt: Date.now(),
      lastActivityAt: Date.now(),
    };
    this.ctx.acceptWebSocket(server);
    server.serializeAttachment(attachment);
    await this.scheduleMaintenance();
    return new Response(null, { status: 101, webSocket: client });
  }

  async webSocketMessage(
    ws: WebSocket,
    message: string | ArrayBuffer,
  ): Promise<void> {
    let attachment = ws.deserializeAttachment() as ConnectionAttachment | null;
    if (!attachment) {
      closeWebSocket(ws, policyClose("invalid_request"));
      return;
    }

    let envelope: WireEnvelope | TunnelMessage;
    try {
      envelope =
        attachment.role === "pending"
          ? decode(message)
          : decodeAuthenticatedRelayMessage(message, attachment.role);
    } catch (error) {
      const reason = error instanceof Error ? error.message : "invalid_request";
      closeWebSocket(ws, policyClose(reason));
      return;
    }

    if (attachment.role === "pending") {
      attachment = await this.recordConnectionActivity(ws, attachment);
      const authenticated = await this.authenticate(
        ws,
        attachment,
        envelope as WireEnvelope,
      );
      if (authenticated) {
        ws.serializeAttachment(authenticated);
        await this.scheduleMaintenance();
      }
      return;
    }

    if (!(await this.ownsLogicalConnection(attachment))) {
      closeWebSocket(ws, RELAY_CLOSE.replaced);
      return;
    }
    attachment = await this.recordConnectionActivity(ws, attachment);

    if (isTunnelMessage(envelope)) {
      if (attachment.role === "desktop") {
        await this.handleDesktopTunnelMessage(ws, attachment, envelope);
      } else {
        await this.handleClientTunnelMessage(ws, attachment, envelope);
      }
      return;
    }

    if (attachment.role === "desktop") {
      await this.handleDesktopMessage(ws, attachment, envelope);
      return;
    }
    await this.handleClientMessage(ws, attachment, envelope);
  }

  async webSocketClose(ws: WebSocket): Promise<void> {
    const attachment =
      ws.deserializeAttachment() as ConnectionAttachment | null;
    if (!attachment) return;
    if (attachment.role === "desktop") {
      const connectionId = await this.ctx.storage.get<string>(
        "desktopConnectionId",
      );
      if (connectionId === attachment.connectionId) {
        await this.ctx.storage.put("desktopOnline", false);
        const now = Date.now();
        await this.ctx.storage.put("desktopLastSeenAt", now);
        await this.ctx.storage.put("lastSeenAt", now);
      }
    }
    if (attachment.role === "client" && attachment.clientId) {
      const key = this.clientConnectionKey(attachment.clientId);
      const currentConnectionId = await this.ctx.storage.get<string>(key);
      if (currentConnectionId === attachment.connectionId) {
        await this.ctx.storage.delete(key);
        await this.removePendingForClient(attachment.clientId);
        await this.removeTunnelPendingForClient(attachment.clientId);
      }
    }
    await this.scheduleMaintenance();
  }

  async webSocketError(ws: WebSocket): Promise<void> {
    await this.webSocketClose(ws);
  }

  async alarm(): Promise<void> {
    const now = Date.now();
    const replayExpiresAt =
      await this.ctx.storage.get<number>("replayExpiresAt");
    if (replayExpiresAt !== undefined && replayExpiresAt <= now) {
      await this.ctx.storage.delete("replay");
      await this.ctx.storage.delete("replayExpiresAt");
    }
    for (const socket of this.ctx.getWebSockets()) {
      const attachment =
        socket.deserializeAttachment() as ConnectionAttachment | null;
      if (!attachment || !connectionIsStale(attachment, now)) continue;
      closeWebSocket(
        socket,
        attachment.role === "pending"
          ? RELAY_CLOSE.authenticationTimeout
          : RELAY_CLOSE.heartbeatTimeout,
      );
    }
    await this.scheduleMaintenance(now, true);
  }

  private async authenticate(
    ws: WebSocket,
    attachment: ConnectionAttachment,
    envelope: WireEnvelope,
  ): Promise<ConnectionAttachment | null> {
    if (envelope.kind !== "request") {
      closeWebSocket(ws, policyClose("authentication_failed"));
      return null;
    }
    if (envelope.operation === "desktop.authenticate") {
      return this.authenticateDesktop(ws, attachment, envelope);
    }
    if (envelope.operation === "client.pair") {
      return this.pairClient(ws, attachment, envelope);
    }
    if (envelope.operation === "client.authenticate") {
      return this.authenticateClient(ws, attachment, envelope);
    }
    await this.send(
      ws,
      makeError(envelope.id, envelope.operation, "authentication_failed"),
    );
    closeWebSocket(ws, policyClose("authentication_failed"));
    return null;
  }

  private async authenticateDesktop(
    ws: WebSocket,
    attachment: ConnectionAttachment,
    request: RequestEnvelope,
  ): Promise<ConnectionAttachment | null> {
    const payload = request.payload;
    if (
      !isRecord(payload) ||
      typeof payload.deviceId !== "string" ||
      typeof payload.deviceSecret !== "string" ||
      typeof payload.supabaseAccessToken !== "string"
    ) {
      await this.send(
        ws,
        makeError(request.id, request.operation, "malformed_payload"),
      );
      closeWebSocket(ws, policyClose("malformed_payload"));
      return null;
    }
    if (payload.deviceId !== attachment.deviceId) {
      await this.send(
        ws,
        makeError(request.id, request.operation, "authentication_failed"),
      );
      closeWebSocket(ws, policyClose("authentication_failed"));
      return null;
    }
    const candidate = await hashCredential(payload.deviceSecret);
    const stored = await this.ctx.storage.get<string>("deviceSecretHash");
    if (!registrationAccepts(stored ?? null, candidate)) {
      await this.send(
        ws,
        makeError(request.id, request.operation, "authentication_failed"),
      );
      closeWebSocket(ws, policyClose("authentication_failed"));
      return null;
    }
    const ownerUserId = await verifySupabaseAccessToken(
      payload.supabaseAccessToken,
      this.env.SUPABASE_URL,
      this.env.SUPABASE_PUBLISHABLE_KEY,
    );
    if (!ownerUserId) {
      await this.send(
        ws,
        makeError(request.id, request.operation, "authentication_failed"),
      );
      closeWebSocket(ws, policyClose("authentication_failed"));
      return null;
    }
    const storedOwner = await this.ctx.storage.get<string>("ownerUserId");
    if (storedOwner && storedOwner !== ownerUserId) {
      await this.send(
        ws,
        makeError(request.id, request.operation, "permission_denied"),
      );
      closeWebSocket(ws, policyClose("permission_denied"));
      return null;
    }
    if (!storedOwner) await this.ctx.storage.put("ownerUserId", ownerUserId);
    if (!stored) await this.ctx.storage.put("deviceSecretHash", candidate);

    const authenticated: ConnectionAttachment = {
      ...attachment,
      role: "desktop",
      ownerUserId,
    };
    ws.serializeAttachment(authenticated);
    await this.ctx.storage.put("desktopConnectionId", attachment.connectionId);
    for (const existing of this.sockets("desktop")) {
      if (existing !== ws) closeWebSocket(existing, RELAY_CLOSE.replaced);
    }
    await this.resetTunnelClients();
    await this.ctx.storage.put("desktopOnline", true);
    const now = Date.now();
    await this.ctx.storage.put("connectedAt", now);
    await this.ctx.storage.put("desktopLastSeenAt", now);
    await this.ctx.storage.put("lastSeenAt", now);
    await this.send(
      ws,
      makeResponse(request, { deviceId: attachment.deviceId }),
    );
    return authenticated;
  }

  private async pairClient(
    ws: WebSocket,
    attachment: ConnectionAttachment,
    request: RequestEnvelope,
  ): Promise<ConnectionAttachment | null> {
    const payload = request.payload;
    if (!isRecord(payload) || typeof payload.credential !== "string") {
      await this.send(
        ws,
        makeError(request.id, request.operation, "malformed_payload"),
      );
      return null;
    }
    // Pairing is QR-only. The one-time pairing credential was minted by the
    // authenticated desktop seconds ago and shown on its screen, so holding
    // it *is* the proof of ownership: the phone inherits the desktop's owner
    // instead of signing into an account of its own. A room with no owner has
    // never had a desktop authenticate and cannot hand out client access.
    const storedOwner = await this.ctx.storage.get<string>("ownerUserId");
    if (!storedOwner) {
      await this.send(
        ws,
        makeError(request.id, request.operation, "permission_denied"),
      );
      return null;
    }
    const ownerUserId = storedOwner;
    if (!(await this.allowPairingAttempt())) {
      await this.send(
        ws,
        makeError(request.id, request.operation, "rate_limited"),
      );
      return null;
    }
    const hash = await hashCredential(payload.credential);
    const record = await this.ctx.storage.get<PairingRecord>(`pairing:${hash}`);
    if (!record) {
      await this.recordPairingFailure();
      await this.send(
        ws,
        makeError(request.id, request.operation, "pairing_invalid"),
      );
      return null;
    }
    const state = pairingState(record, Date.now());
    if (state === "used") {
      await this.send(
        ws,
        makeError(request.id, request.operation, "pairing_used"),
      );
      return null;
    }
    if (state === "expired") {
      await this.send(
        ws,
        makeError(request.id, request.operation, "pairing_expired"),
      );
      return null;
    }
    await this.ctx.storage.put(`pairing:${hash}`, { ...record, used: true });
    const credential = newCredential();
    const credentialHash = await hashCredential(credential);
    const clientId = `client_${crypto.randomUUID()}`;
    const clientName = readClientLabel(payload.clientName, "iPhone");
    const platform = readClientLabel(payload.platform, "iOS");
    const tunnelV2 = isTunnelV2Requested(payload);
    await this.rememberClient(credentialHash, {
      clientId,
      createdAt: Date.now(),
      ownerUserId,
      tunnelV2,
      name: clientName,
      platform,
      lastSeenAt: Date.now(),
    });
    const authenticated: ConnectionAttachment = {
      ...attachment,
      role: "client",
      clientId,
      ownerUserId,
      tunnelV2,
    };
    ws.serializeAttachment(authenticated);
    await this.ctx.storage.put(
      this.clientConnectionKey(clientId),
      attachment.connectionId,
    );
    await this.send(
      ws,
      makeResponse(request, {
        credential,
        deviceId: attachment.deviceId,
        clientId,
        ...(authenticated.tunnelV2
          ? { tunnelVersion: TUNNEL_PROTOCOL_VERSION }
          : {}),
      }),
    );
    if (!authenticated.tunnelV2) {
      await this.replay(
        ws,
        request.id,
        request.operation,
        readCursor(payload.lastSequence),
      );
    }
    return authenticated;
  }

  private async authenticateClient(
    ws: WebSocket,
    attachment: ConnectionAttachment,
    request: RequestEnvelope,
  ): Promise<ConnectionAttachment | null> {
    const payload = request.payload;
    if (!isRecord(payload) || typeof payload.credential !== "string") {
      await this.send(
        ws,
        makeError(request.id, request.operation, "malformed_payload"),
      );
      return null;
    }
    const hash = await hashCredential(payload.credential);
    const client = await this.ctx.storage.get<ClientRecord>(`client:${hash}`);
    if (!client) {
      await this.send(
        ws,
        makeError(request.id, request.operation, "authentication_failed"),
      );
      closeWebSocket(ws, policyClose("authentication_failed"));
      return null;
    }
    // The client credential (32 random bytes, Keychain-held, issued by a
    // one-time pairing) is the phone's identity. It was bound to the
    // desktop's owner at pairing time; a phone account token is optional and
    // only ever tightens the check when it is present.
    const ownerUserId = client.ownerUserId;
    if (
      typeof payload.supabaseAccessToken === "string" &&
      payload.supabaseAccessToken.length > 0
    ) {
      const tokenOwner = await verifySupabaseAccessToken(
        payload.supabaseAccessToken,
        this.env.SUPABASE_URL,
        this.env.SUPABASE_PUBLISHABLE_KEY,
      );
      if (tokenOwner && tokenOwner !== ownerUserId) {
        await this.send(
          ws,
          makeError(request.id, request.operation, "permission_denied"),
        );
        closeWebSocket(ws, policyClose("permission_denied"));
        return null;
      }
    }
    await this.ctx.storage.put<ClientRecord>(`client:${hash}`, {
      ...client,
      lastSeenAt: Date.now(),
    });
    const tunnelV2 = clientRequiresTunnelV2(client);
    const authenticated: ConnectionAttachment = {
      ...attachment,
      role: "client",
      clientId: client.clientId,
      ownerUserId,
      tunnelV2,
    };
    ws.serializeAttachment(authenticated);
    // Claim the logical client before closing an older transport. Its close
    // callback then sees that it no longer owns the session and cannot clear
    // requests belonging to this replacement socket.
    await this.ctx.storage.put(
      this.clientConnectionKey(client.clientId),
      attachment.connectionId,
    );
    for (const existing of this.sockets("client")) {
      if (existing === ws) continue;
      const existingAttachment =
        existing.deserializeAttachment() as ConnectionAttachment | null;
      if (existingAttachment?.clientId === client.clientId) {
        closeWebSocket(existing, RELAY_CLOSE.replaced);
      }
    }
    await this.send(
      ws,
      makeResponse(request, {
        deviceId: attachment.deviceId,
        clientId: client.clientId,
        ...(authenticated.tunnelV2
          ? { tunnelVersion: TUNNEL_PROTOCOL_VERSION }
          : {}),
      }),
    );
    if (!authenticated.tunnelV2) {
      await this.replay(
        ws,
        request.id,
        request.operation,
        readCursor(payload.lastSequence),
      );
    }
    return authenticated;
  }

  private async handleClientTunnelMessage(
    ws: WebSocket,
    attachment: ConnectionAttachment,
    message: TunnelMessage,
  ): Promise<void> {
    if (
      !attachment.tunnelV2 ||
      !attachment.clientId ||
      message.kind !== "tunnel" ||
      !["client_hello", "client_auth", "request", "stream"].includes(
        message.phase,
      )
    ) {
      closeWebSocket(ws, policyClose("invalid_request"));
      return;
    }

    const envelope = message as ClientTunnelEnvelope;
    let activeAttachment = attachment;
    if (startsTunnelEpoch(envelope.phase)) {
      await this.removeTunnelPendingForClient(attachment.clientId);
      activeAttachment = { ...attachment, tunnelEpoch: envelope.epoch };
      ws.serializeAttachment(activeAttachment);
    } else if (!tunnelEpochMatches(attachment.tunnelEpoch, envelope.epoch)) {
      await this.sendTunnel(
        ws,
        makeTunnelError(
          envelope.id,
          envelope.epoch,
          "tunnel_epoch_mismatch",
          false,
        ),
      );
      return;
    }

    const desktop = await this.activeDesktopSocket();
    if (!desktop) {
      await this.sendTunnel(
        ws,
        makeTunnelError(envelope.id, envelope.epoch, "device_offline", true),
      );
      return;
    }

    let pendingKey: string | null = null;
    if (shouldTrackTunnelPending(envelope.phase)) {
      await this.pruneTunnelPending();
      pendingKey = tunnelPendingStorageKey(
        attachment.clientId,
        envelope.epoch,
        envelope.id,
      );
      if (await this.ctx.storage.get<TunnelPending>(pendingKey)) {
        await this.sendTunnel(
          ws,
          makeTunnelError(
            envelope.id,
            envelope.epoch,
            "tunnel_duplicate",
            false,
          ),
        );
        return;
      }
      const pendingIndex =
        (await this.ctx.storage.get<string[]>("tunnelPendingIndex")) ?? [];
      if (pendingIndex.length >= MAX_TUNNEL_PENDING) {
        await this.sendTunnel(
          ws,
          makeTunnelError(
            envelope.id,
            envelope.epoch,
            "tunnel_rate_limited",
            true,
          ),
        );
        return;
      }
      const expectedPhase = expectedTunnelResponsePhase(envelope.phase);
      if (!expectedPhase) return;
      await this.ctx.storage.put<TunnelPending>(pendingKey, {
        clientId: attachment.clientId,
        epoch: envelope.epoch,
        id: envelope.id,
        expectedPhase,
        createdAt: Date.now(),
      });
      pendingIndex.push(pendingKey);
      await this.ctx.storage.put("tunnelPendingIndex", pendingIndex);
    }

    const forwarded = {
      ...envelope,
      clientId: activeAttachment.clientId!,
    };
    if (!(await this.sendTunnel(desktop, forwarded))) {
      if (pendingKey) await this.clearTunnelPending(pendingKey);
      await this.sendTunnel(
        ws,
        makeTunnelError(envelope.id, envelope.epoch, "device_offline", true),
      );
    }
  }

  private async handleDesktopTunnelMessage(
    ws: WebSocket,
    _attachment: ConnectionAttachment,
    message: TunnelMessage,
  ): Promise<void> {
    if (message.kind === "tunnel_control") {
      await this.handleDesktopTunnelControl(ws, message);
      return;
    }
    if (
      message.kind !== "tunnel" ||
      !["server_hello", "server_auth", "response", "event"].includes(
        message.phase,
      ) ||
      !("clientId" in message)
    ) {
      closeWebSocket(ws, policyClose("invalid_request"));
      return;
    }

    const envelope = message as DesktopTunnelEnvelope;
    const target = await this.activeTunnelClient(
      envelope.clientId,
      envelope.epoch,
    );
    if (!target) return;

    if (envelope.phase !== "event") {
      const key = tunnelPendingStorageKey(
        envelope.clientId,
        envelope.epoch,
        envelope.id,
      );
      const pending = await this.ctx.storage.get<TunnelPending>(key);
      if (!pending || !tunnelResponseMatchesPending(pending, envelope)) return;
      await this.clearTunnelPending(key);
    }

    const { clientId: _clientId, ...clientFacing } = envelope;
    await this.sendTunnel(target, clientFacing);
  }

  private async handleDesktopTunnelControl(
    ws: WebSocket,
    control: TunnelControl,
  ): Promise<void> {
    const revoked = await this.revokeClient(control.clientId);
    if (!revoked) {
      await this.sendTunnel(
        ws,
        makeTunnelError(control.id, null, "client_not_found", false),
      );
      return;
    }
    for (const clientSocket of this.sockets("client")) {
      const clientAttachment =
        clientSocket.deserializeAttachment() as ConnectionAttachment | null;
      if (clientAttachment?.clientId === control.clientId) {
        closeWebSocket(clientSocket, RELAY_CLOSE.revoked);
      }
    }
    await this.sendTunnel(ws, {
      version: TUNNEL_PROTOCOL_VERSION,
      kind: "tunnel_control_result",
      action: "revoke_client",
      id: control.id,
      clientId: control.clientId,
      ok: true,
    });
  }

  private async handleDesktopMessage(
    ws: WebSocket,
    _attachment: ConnectionAttachment,
    envelope: WireEnvelope,
  ): Promise<void> {
    if (
      envelope.kind === "request" &&
      envelope.operation === "desktop.pairing.create"
    ) {
      const credential = newCredential();
      const hash = await hashCredential(credential);
      const expiresAt = Date.now() + PAIRING_TTL_MS;
      await this.ctx.storage.put<PairingRecord>(`pairing:${hash}`, {
        expiresAt,
        used: false,
      });
      const index =
        (await this.ctx.storage.get<string[]>("pairingIndex")) ?? [];
      index.push(hash);
      while (index.length > MAX_PAIRINGS) {
        const old = index.shift();
        if (old) await this.ctx.storage.delete(`pairing:${old}`);
      }
      await this.ctx.storage.put("pairingIndex", index);
      await this.send(ws, makeResponse(envelope, { credential, expiresAt }));
      return;
    }
    if (envelope.kind === "event") {
      await this.forwardEvent(envelope);
      return;
    }
    if (envelope.kind === "response" || envelope.kind === "error") {
      await this.forwardResponse(envelope);
      return;
    }
    if (envelope.kind === "request") {
      await this.send(
        ws,
        makeError(envelope.id, envelope.operation, "unsupported_operation"),
      );
    }
  }

  private async handleClientMessage(
    ws: WebSocket,
    attachment: ConnectionAttachment,
    envelope: WireEnvelope,
  ): Promise<void> {
    // A V2-paired credential is permanently scoped to the opaque tunnel. Do
    // not let a reconnect or a forged V1 frame fall through to the legacy
    // plaintext forwarding/replay path, which has no V2 client scope.
    if (attachment.tunnelV2) {
      closeWebSocket(ws, policyClose("invalid_request"));
      return;
    }
    if (envelope.kind !== "request" || !attachment.clientId) {
      closeWebSocket(ws, policyClose("invalid_request"));
      return;
    }
    const desktop = await this.activeDesktopSocket();
    const route = classifyClientOperation(envelope.operation, desktop !== null);
    if (route === "local" && envelope.operation === "ping") {
      await this.send(ws, makeResponse(envelope, { ok: true }));
      return;
    }
    if (route === "local" && envelope.operation === "desktop.status") {
      await this.send(
        ws,
        makeResponse(envelope, await this.desktopStatus(attachment.deviceId)),
      );
      return;
    }
    if (route === "local" && envelope.operation === "clients.list") {
      await this.send(
        ws,
        makeResponse(envelope, await this.clientList(attachment.clientId)),
      );
      return;
    }
    if (route === "local" && envelope.operation === "client.rename") {
      const payload = envelope.payload;
      if (
        !isRecord(payload) ||
        typeof payload.clientId !== "string" ||
        typeof payload.name !== "string"
      ) {
        await this.send(
          ws,
          makeError(envelope.id, envelope.operation, "malformed_payload"),
        );
        return;
      }
      const name = readClientLabel(payload.name, "Device");
      const renamed = await this.renameClient(payload.clientId, name);
      if (!renamed) {
        await this.send(
          ws,
          makeError(envelope.id, envelope.operation, "not_found"),
        );
        return;
      }
      await this.send(ws, makeResponse(envelope, { ok: true, name }));
      return;
    }
    if (route === "local" && envelope.operation === "client.revoke") {
      const payload = envelope.payload;
      if (!isRecord(payload) || typeof payload.clientId !== "string") {
        await this.send(
          ws,
          makeError(envelope.id, envelope.operation, "malformed_payload"),
        );
        return;
      }
      const revoked = await this.revokeClient(payload.clientId);
      if (!revoked) {
        await this.send(
          ws,
          makeError(envelope.id, envelope.operation, "not_found"),
        );
        return;
      }
      await this.send(ws, makeResponse(envelope, { ok: true }));
      for (const clientSocket of this.sockets("client")) {
        const clientAttachment =
          clientSocket.deserializeAttachment() as ConnectionAttachment | null;
        if (clientAttachment?.clientId === payload.clientId) {
          closeWebSocket(clientSocket, RELAY_CLOSE.revoked);
        }
      }
      return;
    }
    if (route === "unsupported") {
      await this.send(
        ws,
        makeError(envelope.id, envelope.operation, "unsupported_operation"),
      );
      return;
    }
    if (!shouldTrackPending(envelope.operation)) {
      if (route === "offline" || !desktop) return;
      await this.send(desktop, envelope);
      return;
    }
    await this.prunePending();
    if (await this.ctx.storage.get<PendingRequest>(`pending:${envelope.id}`)) {
      await this.send(
        ws,
        makeError(envelope.id, envelope.operation, "duplicate_request"),
      );
      return;
    }
    if (route === "offline" || !desktop) {
      await this.send(
        ws,
        makeError(envelope.id, envelope.operation, "device_offline"),
      );
      return;
    }
    const pendingIndex =
      (await this.ctx.storage.get<string[]>("pendingIndex")) ?? [];
    if (pendingIndex.length >= MAX_PENDING) {
      await this.send(
        ws,
        makeError(envelope.id, envelope.operation, "rate_limited"),
      );
      return;
    }
    await this.ctx.storage.put<PendingRequest>(`pending:${envelope.id}`, {
      clientId: attachment.clientId,
      createdAt: Date.now(),
    });
    pendingIndex.push(envelope.id);
    await this.ctx.storage.put("pendingIndex", pendingIndex);
    if (!(await this.send(desktop, envelope))) {
      await this.clearPending(envelope.id);
      await this.send(
        ws,
        makeError(envelope.id, envelope.operation, "device_offline"),
      );
    }
  }

  private async forwardResponse(
    envelope: ResponseEnvelope | ErrorEnvelope,
  ): Promise<void> {
    const pending = await this.ctx.storage.get<PendingRequest>(
      `pending:${envelope.id}`,
    );
    if (!pending) return;
    await this.clearPending(envelope.id);
    const client = await this.activeClientSocket(pending.clientId);
    if (client) await this.send(client, envelope);
  }

  private async forwardEvent(envelope: EventEnvelope): Promise<void> {
    const legacyClients = await this.activeLegacyClientSockets();
    if (isEphemeralEventType(envelope.eventType)) {
      const event: EventEnvelope = { ...envelope, sequence: null };
      for (const client of legacyClients) await this.send(client, event);
      return;
    }
    const now = Date.now();
    const replayExpiresAt =
      await this.ctx.storage.get<number>("replayExpiresAt");
    const nextSequence =
      (await this.ctx.storage.get<number>("nextSequence")) ?? 0;
    const event: EventEnvelope = { ...envelope, sequence: nextSequence + 1 };
    await this.ctx.storage.put("nextSequence", event.sequence);
    const replay =
      replayExpiresAt && replayExpiresAt > now
        ? ((await this.ctx.storage.get<EventEnvelope[]>("replay")) ?? [])
        : [];
    const nextReplayExpiresAt = now + REPLAY_TTL_MS;
    await this.ctx.storage.put(
      "replay",
      boundedReplay(replay, event, REPLAY_CAPACITY),
    );
    await this.ctx.storage.put("replayExpiresAt", nextReplayExpiresAt);
    await this.scheduleMaintenance(now);
    for (const client of legacyClients) await this.send(client, event);
  }

  private async replay(
    ws: WebSocket,
    id: string,
    operation: Operation,
    lastSequence: number,
  ): Promise<void> {
    const replayExpiresAt =
      await this.ctx.storage.get<number>("replayExpiresAt");
    if (replayExpiresAt && replayExpiresAt <= Date.now()) await this.alarm();
    const replay =
      (await this.ctx.storage.get<EventEnvelope[]>("replay")) ?? [];
    if (cursorRequiresResync(replay, lastSequence)) {
      await this.send(ws, makeError(id, operation, "resync_required"));
      return;
    }
    for (const event of replay) {
      if (event.sequence !== null && event.sequence > lastSequence)
        await this.send(ws, event);
    }
  }

  private async desktopStatus(deviceId: string): Promise<{
    online: boolean;
    connectedAt: number | null;
    lastSeenAt: number | null;
    deviceId: string;
    everConnected: boolean;
  }> {
    const online = this.sockets("desktop").length > 0;
    const connectedAt =
      (await this.ctx.storage.get<number>("connectedAt")) ?? null;
    return {
      online,
      connectedAt,
      lastSeenAt:
        (await this.ctx.storage.get<number>("desktopLastSeenAt")) ??
        (await this.ctx.storage.get<number>("lastSeenAt")) ??
        null,
      // Which room the phone is actually in, and whether any desktop has ever
      // authenticated here. A phone paired against a device id the desktop no
      // longer uses sits in an empty room forever; this lets it say so.
      deviceId,
      everConnected: connectedAt !== null,
    };
  }

  private sockets(role: Role): WebSocket[] {
    return this.ctx.getWebSockets().filter((socket) => {
      const attachment =
        socket.deserializeAttachment() as ConnectionAttachment | null;
      return attachment?.role === role;
    });
  }

  private async send(ws: WebSocket, envelope: WireEnvelope): Promise<boolean> {
    let text: string;
    try {
      text = encode(envelope);
    } catch {
      // An envelope the protocol cannot carry is a payload problem, not a
      // broken socket. Closing here took down a healthy phone connection — and
      // every frame still in flight — whenever Desktop answered with more than
      // MAX_MESSAGE_BYTES (a full terminal capture, for instance); the app
      // reconnected, asked again and was closed again, which reads as Online ↔
      // Offline flapping. Fail just this frame instead: resolve the request that
      // asked for it, and drop an oversized event (the client recovers state
      // through its normal requests).
      const fallback = oversizeFallback(envelope);
      if (!fallback) return false;
      try {
        text = encode(fallback);
      } catch {
        return false;
      }
    }
    try {
      // Hibernatable sockets can report CONNECTING/CLOSING after a Worker
      // wake even though send still works. Skipping those made a live
      // desktop look offline to the phone.
      ws.send(text);
      return true;
    } catch {
      closeWebSocket(ws, RELAY_CLOSE.backpressure);
      return false;
    }
  }

  private async sendTunnel(
    ws: WebSocket,
    message: TunnelMessage,
  ): Promise<boolean> {
    let text: string;
    try {
      text = encodeTunnelMessage(message);
    } catch {
      return false;
    }
    try {
      ws.send(text);
      return true;
    } catch {
      closeWebSocket(ws, RELAY_CLOSE.backpressure);
      return false;
    }
  }

  private async rememberClient(
    hash: string,
    record: ClientRecord,
  ): Promise<void> {
    const index = (await this.ctx.storage.get<string[]>("clientIndex")) ?? [];
    if (index.length >= MAX_CLIENTS) {
      const old = index.shift();
      if (old) await this.ctx.storage.delete(`client:${old}`);
    }
    index.push(hash);
    await this.ctx.storage.put("clientIndex", index);
    await this.ctx.storage.put(`client:${hash}`, record);
  }

  private async clientList(currentClientId: string): Promise<
    Array<{
      clientId: string;
      name: string;
      platform: string;
      createdAt: number;
      lastSeenAt: number;
      online: boolean;
      current: boolean;
    }>
  > {
    const index = (await this.ctx.storage.get<string[]>("clientIndex")) ?? [];
    const onlineClientIds = new Set(
      this.sockets("client")
        .map(
          (socket) =>
            socket.deserializeAttachment() as ConnectionAttachment | null,
        )
        .flatMap((attachment) =>
          attachment?.clientId ? [attachment.clientId] : [],
        ),
    );
    const clients = await Promise.all(
      index.map(async (hash) => {
        const record = await this.ctx.storage.get<ClientRecord>(
          `client:${hash}`,
        );
        if (!record) return null;
        return {
          clientId: record.clientId,
          name: record.name || "Authorized device",
          platform: record.platform || "Unknown",
          createdAt: record.createdAt,
          lastSeenAt: record.lastSeenAt ?? record.createdAt,
          online: onlineClientIds.has(record.clientId),
          current: record.clientId === currentClientId,
        };
      }),
    );
    return clients.filter(
      (client): client is NonNullable<typeof client> => client !== null,
    );
  }

  private async renameClient(clientId: string, name: string): Promise<boolean> {
    const index = (await this.ctx.storage.get<string[]>("clientIndex")) ?? [];
    for (const hash of index) {
      const record = await this.ctx.storage.get<ClientRecord>(`client:${hash}`);
      if (record?.clientId !== clientId) continue;
      await this.ctx.storage.put<ClientRecord>(`client:${hash}`, {
        ...record,
        name,
      });
      return true;
    }
    return false;
  }

  private async revokeClient(clientId: string): Promise<boolean> {
    const index = (await this.ctx.storage.get<string[]>("clientIndex")) ?? [];
    let removed = false;
    const keep: string[] = [];
    for (const hash of index) {
      const record = await this.ctx.storage.get<ClientRecord>(`client:${hash}`);
      if (record?.clientId === clientId) {
        await this.ctx.storage.delete(`client:${hash}`);
        removed = true;
      } else if (record) {
        keep.push(hash);
      }
    }
    if (removed) {
      await this.ctx.storage.put("clientIndex", keep);
      await this.ctx.storage.delete(this.clientConnectionKey(clientId));
      await this.removePendingForClient(clientId);
      await this.removeTunnelPendingForClient(clientId);
    }
    return removed;
  }

  private async clearPending(id: string): Promise<void> {
    await this.ctx.storage.delete(`pending:${id}`);
    const index = (await this.ctx.storage.get<string[]>("pendingIndex")) ?? [];
    await this.ctx.storage.put(
      "pendingIndex",
      index.filter((value) => value !== id),
    );
  }

  private async removePendingForClient(clientId: string): Promise<void> {
    const index = (await this.ctx.storage.get<string[]>("pendingIndex")) ?? [];
    for (const id of index) {
      const pending = await this.ctx.storage.get<PendingRequest>(
        `pending:${id}`,
      );
      if (pending?.clientId === clientId)
        await this.ctx.storage.delete(`pending:${id}`);
    }
    const remaining: string[] = [];
    for (const id of index) {
      if (await this.ctx.storage.get<PendingRequest>(`pending:${id}`))
        remaining.push(id);
    }
    await this.ctx.storage.put("pendingIndex", remaining);
  }

  private async prunePending(): Promise<void> {
    const index = (await this.ctx.storage.get<string[]>("pendingIndex")) ?? [];
    const remaining: string[] = [];
    const now = Date.now();
    for (const id of index) {
      const pending = await this.ctx.storage.get<PendingRequest>(
        `pending:${id}`,
      );
      if (!pending) continue;
      if (now - pending.createdAt > PENDING_TTL_MS) {
        await this.ctx.storage.delete(`pending:${id}`);
      } else {
        remaining.push(id);
      }
    }
    if (remaining.length !== index.length)
      await this.ctx.storage.put("pendingIndex", remaining);
  }

  private async clearTunnelPending(key: string): Promise<void> {
    await this.ctx.storage.delete(key);
    const index =
      (await this.ctx.storage.get<string[]>("tunnelPendingIndex")) ?? [];
    await this.ctx.storage.put(
      "tunnelPendingIndex",
      index.filter((value) => value !== key),
    );
  }

  private async removeTunnelPendingForClient(clientId: string): Promise<void> {
    const index =
      (await this.ctx.storage.get<string[]>("tunnelPendingIndex")) ?? [];
    const remaining: string[] = [];
    for (const key of index) {
      const pending = await this.ctx.storage.get<TunnelPending>(key);
      if (!pending) continue;
      if (pending.clientId === clientId) {
        await this.ctx.storage.delete(key);
      } else {
        remaining.push(key);
      }
    }
    await this.ctx.storage.put("tunnelPendingIndex", remaining);
  }

  private async pruneTunnelPending(): Promise<void> {
    const index =
      (await this.ctx.storage.get<string[]>("tunnelPendingIndex")) ?? [];
    const remaining: string[] = [];
    const now = Date.now();
    for (const key of index) {
      const pending = await this.ctx.storage.get<TunnelPending>(key);
      if (!pending) continue;
      if (now - pending.createdAt > PENDING_TTL_MS) {
        await this.ctx.storage.delete(key);
      } else {
        remaining.push(key);
      }
    }
    if (remaining.length !== index.length) {
      await this.ctx.storage.put("tunnelPendingIndex", remaining);
    }
  }

  private async clearAllTunnelPending(): Promise<void> {
    const index =
      (await this.ctx.storage.get<string[]>("tunnelPendingIndex")) ?? [];
    for (const key of index) await this.ctx.storage.delete(key);
    await this.ctx.storage.put("tunnelPendingIndex", []);
  }

  private async resetTunnelClients(): Promise<void> {
    const tunnelClients = this.sockets("client").filter((socket) => {
      const attachment =
        socket.deserializeAttachment() as ConnectionAttachment | null;
      return attachment ? shouldResetTunnelClient(attachment) : false;
    });
    if (tunnelClients.length === 0) return;
    await this.clearAllTunnelPending();
    for (const client of tunnelClients) {
      closeWebSocket(client, TUNNEL_RESET_CLOSE);
    }
  }

  private async activeTunnelClient(
    clientId: string,
    epoch: string,
  ): Promise<WebSocket | null> {
    const currentConnectionId = await this.ctx.storage.get<string>(
      this.clientConnectionKey(clientId),
    );
    if (!currentConnectionId) return null;
    return (
      this.sockets("client").find((socket) => {
        const attachment =
          socket.deserializeAttachment() as ConnectionAttachment | null;
        return attachment
          ? isTunnelTarget(attachment, currentConnectionId, clientId, epoch)
          : false;
      }) ?? null
    );
  }

  private async activeDesktopSocket(): Promise<WebSocket | null> {
    const currentConnectionId = await this.ctx.storage.get<string>(
      "desktopConnectionId",
    );
    if (!currentConnectionId) return null;
    return (
      this.sockets("desktop").find((socket) => {
        const attachment =
          socket.deserializeAttachment() as ConnectionAttachment | null;
        return attachment?.connectionId === currentConnectionId;
      }) ?? null
    );
  }

  private async activeClientSocket(
    clientId: string,
  ): Promise<WebSocket | null> {
    const currentConnectionId = await this.ctx.storage.get<string>(
      this.clientConnectionKey(clientId),
    );
    if (!currentConnectionId) return null;
    return (
      this.sockets("client").find((socket) => {
        const attachment =
          socket.deserializeAttachment() as ConnectionAttachment | null;
        return (
          attachment?.clientId === clientId &&
          attachment.connectionId === currentConnectionId
        );
      }) ?? null
    );
  }

  private async activeLegacyClientSockets(): Promise<WebSocket[]> {
    const active: WebSocket[] = [];
    for (const socket of this.sockets("client")) {
      const attachment =
        socket.deserializeAttachment() as ConnectionAttachment | null;
      if (!attachment?.clientId || attachment.tunnelV2) continue;
      if (await this.ownsLogicalConnection(attachment)) active.push(socket);
    }
    return active;
  }

  private async ownsLogicalConnection(
    attachment: ConnectionAttachment,
  ): Promise<boolean> {
    if (attachment.role === "desktop") {
      return (
        (await this.ctx.storage.get<string>("desktopConnectionId")) ===
        attachment.connectionId
      );
    }
    if (attachment.role === "client" && attachment.clientId) {
      return (
        (await this.ctx.storage.get<string>(
          this.clientConnectionKey(attachment.clientId),
        )) === attachment.connectionId
      );
    }
    return false;
  }

  private clientConnectionKey(clientId: string): string {
    return `clientConnection:${clientId}`;
  }

  private async recordConnectionActivity(
    ws: WebSocket,
    attachment: ConnectionAttachment,
  ): Promise<ConnectionAttachment> {
    const now = Date.now();
    const active: ConnectionAttachment = { ...attachment, lastActivityAt: now };
    ws.serializeAttachment(active);
    if (active.role === "desktop") {
      await this.ctx.storage.put("desktopLastSeenAt", now);
      // Keep the persisted V1 key populated for rolling deployments.
      await this.ctx.storage.put("lastSeenAt", now);
    }
    await this.scheduleMaintenance(now);
    return active;
  }

  private async scheduleMaintenance(
    now = Date.now(),
    ignoreAlreadyStale = false,
  ): Promise<void> {
    const replayExpiresAt =
      (await this.ctx.storage.get<number>("replayExpiresAt")) ?? null;
    const connections = this.ctx
      .getWebSockets()
      .map(
        (socket) =>
          socket.deserializeAttachment() as ConnectionAttachment | null,
      )
      .filter(
        (attachment): attachment is ConnectionAttachment =>
          attachment !== null &&
          (!ignoreAlreadyStale || !connectionIsStale(attachment, now)),
      ) satisfies RelayConnectionActivity[];
    const next = nextMaintenanceDeadline(replayExpiresAt, connections);
    if (next === null) {
      await this.ctx.storage.deleteAlarm();
      return;
    }
    await this.ctx.storage.setAlarm(Math.max(next, now + 1));
  }

  private async allowPairingAttempt(): Promise<boolean> {
    const state = await this.ctx.storage.get<{
      windowStart: number;
      count: number;
    }>("pairingFailures");
    if (!state || Date.now() - state.windowStart >= PAIRING_FAILURE_WINDOW_MS)
      return true;
    return state.count < PAIRING_FAILURE_LIMIT;
  }

  private async recordPairingFailure(): Promise<void> {
    const now = Date.now();
    const state = await this.ctx.storage.get<{
      windowStart: number;
      count: number;
    }>("pairingFailures");
    const next =
      !state || now - state.windowStart >= PAIRING_FAILURE_WINDOW_MS
        ? { windowStart: now, count: 1 }
        : { ...state, count: state.count + 1 };
    await this.ctx.storage.put("pairingFailures", next);
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readCursor(value: unknown): number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0
    ? value
    : 0;
}

function readClientLabel(value: unknown, fallback: string): string {
  if (typeof value !== "string") return fallback;
  const label = value
    .trim()
    .replace(/[\u0000-\u001f\u007f]/g, "")
    .slice(0, 64);
  return label || fallback;
}

function isErrorCode(value: string): value is string {
  return /^[a-z_]+$/.test(value);
}
