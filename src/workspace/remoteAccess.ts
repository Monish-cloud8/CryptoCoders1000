import type {
  RemotePairingOfferV2,
  RemotePairingQrPayload,
  RemoteAccessSnapshot,
} from "../types";

export type RemotePairingMode = "direct" | "relay";

export interface RemotePairingReadiness {
  canPair: boolean;
  modes: RemotePairingMode[];
  reason: string | null;
}

/**
 * Pairing readiness is transport-agnostic. A healthy Direct listener and a
 * healthy Relay session are independent ways to create a secure V2 offer.
 */
export function remotePairingReadiness(
  snapshot: Pick<
    RemoteAccessSnapshot,
    | "enabled"
    | "configured"
    | "directPairingAvailable"
    | "relayPairingAvailable"
    | "directError"
    | "relayError"
  >,
): RemotePairingReadiness {
  if (!snapshot.enabled || !snapshot.configured) {
    return { canPair: false, modes: [], reason: "Remote Access is off." };
  }

  const modes: RemotePairingMode[] = [];
  if (snapshot.directPairingAvailable) modes.push("direct");
  if (snapshot.relayPairingAvailable) modes.push("relay");
  if (modes.length > 0) return { canPair: true, modes, reason: null };

  const reasons = [
    snapshot.directError ? `Local connection unavailable: ${snapshot.directError}` : "Local connection unavailable",
    snapshot.relayError ? `Relay unavailable: ${snapshot.relayError}` : "Relay unavailable",
  ];
  return { canPair: false, modes, reason: reasons.join(" · ") };
}

export function buildRemotePairingQrPayload(
  offer: RemotePairingOfferV2,
): RemotePairingQrPayload | null {
  if (
    offer.type !== "proofstack.remote.pair" ||
    offer.version !== 2 ||
    offer.desktopId.trim() === "" ||
    offer.secureDeviceId.trim() === "" ||
    offer.secureCredential.trim() === "" ||
    offer.serverPublicKey.trim() === "" ||
    !Number.isFinite(offer.expiresAt) ||
    offer.expiresAt <= 0
  ) {
    return null;
  }

  const endpoint = offer.relay.endpoint ?? "";
  if (offer.relay.enabled && endpoint.trim() === "") return null;
  if (!offer.relay.enabled && offer.directCandidates.length === 0) return null;

  return {
    type: offer.type,
    version: offer.version,
    desktopId: offer.desktopId,
    ...(offer.desktopName ? { desktopName: offer.desktopName } : {}),
    secureDeviceId: offer.secureDeviceId,
    secureCredential: offer.secureCredential,
    directCandidates: [...offer.directCandidates],
    relay: {
      enabled: offer.relay.enabled,
      endpoint,
      ...(offer.relay.pairingCredential
        ? { pairingCredential: offer.relay.pairingCredential }
        : {}),
    },
    serverPublicKey: offer.serverPublicKey,
    ...(offer.serverFingerprint
      ? { serverFingerprint: offer.serverFingerprint }
      : {}),
    protocolVersion: offer.protocolVersion,
    minCompatibleVersion: offer.minCompatibleVersion,
    secureChannelVersion: offer.secureChannelVersion,
    expiresAt: offer.expiresAt,
  };
}

/**
 * The simulator's manual form uses the legacy outer relay pairing operation.
 * Do not hand it the V2 secure-device bootstrap credential: that secret is
 * only valid for the secure-channel QR flow.
 */
export function manualPairingCredential(
  payload: RemotePairingQrPayload,
): string | null {
  const credential = payload.relay.pairingCredential;
  return credential && credential.trim() !== "" ? credential : null;
}

export function pairingCountdownSeconds(expiresAt: number, now: number): number {
  return Math.max(0, Math.ceil((expiresAt - now) / 1000));
}
