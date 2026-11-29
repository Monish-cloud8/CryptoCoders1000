import type {
  ClientTunnelPhase,
  DesktopTunnelEnvelope,
  DesktopTunnelPhase,
} from "./tunnel-protocol";

export type TunnelPending = {
  clientId: string;
  epoch: string;
  id: string;
  expectedPhase: Exclude<DesktopTunnelPhase, "event">;
  createdAt: number;
};

export function shouldTrackTunnelPending(phase: ClientTunnelPhase): boolean {
  return phase !== "stream";
}

export function startsTunnelEpoch(phase: ClientTunnelPhase): boolean {
  return phase === "client_hello";
}

export function shouldResetTunnelClient(attachment: {
  tunnelV2?: boolean;
}): boolean {
  return attachment.tunnelV2 === true;
}

export function expectedTunnelResponsePhase(
  phase: ClientTunnelPhase,
): Exclude<DesktopTunnelPhase, "event"> | null {
  if (phase === "client_hello") return "server_hello";
  if (phase === "client_auth") return "server_auth";
  if (phase === "request") return "response";
  return null;
}

export function tunnelPendingStorageKey(
  clientId: string,
  epoch: string,
  id: string,
): string {
  return `tunnelPending:${encodeURIComponent(clientId)}:${encodeURIComponent(epoch)}:${encodeURIComponent(id)}`;
}

export function tunnelResponseMatchesPending(
  pending: TunnelPending,
  envelope: DesktopTunnelEnvelope,
): boolean {
  return (
    pending.clientId === envelope.clientId &&
    pending.epoch === envelope.epoch &&
    pending.id === envelope.id &&
    pending.expectedPhase === envelope.phase
  );
}

export function tunnelEpochMatches(
  activeEpoch: string | undefined,
  incomingEpoch: string,
): boolean {
  return activeEpoch !== undefined && activeEpoch === incomingEpoch;
}

export function isTunnelTarget(
  attachment: {
    connectionId: string;
    clientId?: string;
    tunnelV2?: boolean;
    tunnelEpoch?: string;
  },
  currentConnectionId: string,
  clientId: string,
  epoch: string,
): boolean {
  return (
    attachment.connectionId === currentConnectionId &&
    attachment.clientId === clientId &&
    attachment.tunnelV2 === true &&
    tunnelEpochMatches(attachment.tunnelEpoch, epoch)
  );
}
