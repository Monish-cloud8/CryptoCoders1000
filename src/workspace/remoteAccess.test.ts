import assert from "node:assert/strict";
import { test } from "node:test";
import type { RemotePairingOfferV2 } from "../types.ts";
import {
  buildRemotePairingQrPayload,
  manualPairingCredential,
  pairingCountdownSeconds,
  remotePairingReadiness,
} from "./remoteAccess.ts";

const offer: RemotePairingOfferV2 = {
  type: "proofstack.remote.pair",
  version: 2,
  desktopId: "desktop_00000000-0000-4000-8000-000000000000",
  desktopName: "Studio Mac",
  secureDeviceId: "phone-device-id",
  secureCredential: "one-time-secure-bootstrap",
  directCandidates: ["ws://192.0.2.5:6768"],
  relay: {
    enabled: true,
    endpoint: "wss://relay.example",
    pairingCredential: "outer-relay-pairing",
  },
  serverPublicKey: "desktop-public-key",
  serverFingerprint: "a".repeat(64),
  protocolVersion: 1,
  minCompatibleVersion: 1,
  secureChannelVersion: 1,
  expiresAt: 1_700_000_000_000,
};

test("builds the exact v2 mobile QR schema from the canonical desktop offer", () => {
  assert.deepEqual(buildRemotePairingQrPayload(offer), {
    type: "proofstack.remote.pair",
    version: 2,
    desktopId: "desktop_00000000-0000-4000-8000-000000000000",
    desktopName: "Studio Mac",
    secureDeviceId: "phone-device-id",
    secureCredential: "one-time-secure-bootstrap",
    directCandidates: ["ws://192.0.2.5:6768"],
    relay: {
      enabled: true,
      endpoint: "wss://relay.example",
      pairingCredential: "outer-relay-pairing",
    },
    serverPublicKey: "desktop-public-key",
    serverFingerprint: "a".repeat(64),
    protocolVersion: 1,
    minCompatibleVersion: 1,
    secureChannelVersion: 1,
    expiresAt: 1_700_000_000_000,
  });
});

test("uses the outer relay credential for simulator manual pairing", () => {
  const payload = buildRemotePairingQrPayload(offer);
  assert.ok(payload);
  assert.equal(manualPairingCredential(payload), "outer-relay-pairing");
  assert.notEqual(manualPairingCredential(payload), payload.secureCredential);
});

test("does not advertise a manual credential for a direct-only offer", () => {
  const payload = buildRemotePairingQrPayload({
    ...offer,
    relay: { enabled: false, endpoint: null, pairingCredential: null },
  });
  assert.ok(payload);
  assert.equal(manualPairingCredential(payload), null);
});

test("normalizes a direct-only offer to the iOS relay object shape", () => {
  assert.deepEqual(
    buildRemotePairingQrPayload({
      ...offer,
      desktopName: null,
      relay: { enabled: false, endpoint: null, pairingCredential: null },
      serverFingerprint: null,
    }),
    {
      type: "proofstack.remote.pair",
      version: 2,
      desktopId: offer.desktopId,
      secureDeviceId: offer.secureDeviceId,
      secureCredential: offer.secureCredential,
      directCandidates: offer.directCandidates,
      relay: { enabled: false, endpoint: "" },
      serverPublicKey: offer.serverPublicKey,
      protocolVersion: 1,
      minCompatibleVersion: 1,
      secureChannelVersion: 1,
      expiresAt: offer.expiresAt,
    },
  );
});

test("normalizes a relay-only offer without inventing a Direct candidate", () => {
  assert.deepEqual(
    buildRemotePairingQrPayload({
      ...offer,
      directCandidates: [],
      relay: {
        enabled: true,
        endpoint: "wss://relay.example",
        pairingCredential: "outer-relay-pairing",
      },
    }),
    {
      ...offer,
      directCandidates: [],
      relay: {
        enabled: true,
        endpoint: "wss://relay.example",
        pairingCredential: "outer-relay-pairing",
      },
    },
  );
});

test("rejects a V2 offer with neither transport", () => {
  assert.equal(
    buildRemotePairingQrPayload({
      ...offer,
      directCandidates: [],
      relay: { enabled: false, endpoint: null, pairingCredential: null },
    }),
    null,
  );
});

test("rejects an enabled relay without an endpoint", () => {
  assert.equal(
    buildRemotePairingQrPayload({
      ...offer,
      relay: { enabled: true, endpoint: null, pairingCredential: null },
    }),
    null,
  );
});

test("pairing countdown reaches zero at the offer expiration time", () => {
  assert.equal(pairingCountdownSeconds(6_500, 1_000), 6);
  assert.equal(pairingCountdownSeconds(1_000, 1_000), 0);
  assert.equal(pairingCountdownSeconds(900, 1_000), 0);
});

function readiness(
  directPairingAvailable: boolean,
  relayPairingAvailable: boolean,
) {
  return remotePairingReadiness({
    enabled: true,
    configured: true,
    directPairingAvailable,
    relayPairingAvailable,
    directError: directPairingAvailable ? null : "Direct unavailable",
    relayError: relayPairingAvailable ? null : "Relay unavailable",
  });
}

test("pairing readiness accepts Direct + Relay", () => {
  assert.deepEqual(readiness(true, true), {
    canPair: true,
    modes: ["direct", "relay"],
    reason: null,
  });
});

test("pairing readiness accepts Direct-only", () => {
  assert.deepEqual(readiness(true, false), {
    canPair: true,
    modes: ["direct"],
    reason: null,
  });
});

test("pairing readiness accepts Relay-only", () => {
  assert.deepEqual(readiness(false, true), {
    canPair: true,
    modes: ["relay"],
    reason: null,
  });
});

test("pairing readiness explains when both transports are unavailable", () => {
  const result = readiness(false, false);
  assert.equal(result.canPair, false);
  assert.deepEqual(result.modes, []);
  assert.match(result.reason ?? "", /Local connection unavailable/);
  assert.match(result.reason ?? "", /Relay unavailable/);
});
