import { useCallback, useEffect, useRef, useState } from "react";
import * as QRCode from "qrcode";
import { Button } from "../components/Button";
import { CloseIcon, ShieldCheckIcon } from "../components/Icons";
import {
  createRemotePairingV2,
  disableRemoteAccess,
  enableRemoteAccess,
  errorMessage,
  providerSettings,
  remoteAccessStatus,
  removeProviderCredential,
  revokeRemotePairedDevice,
  saveProviderCredential,
} from "../lib/api";
import type {
  CredentialStatus,
  RemoteAccessSnapshot,
  RemotePairingQrPayload,
} from "../types";
import {
  buildRemotePairingQrPayload,
  manualPairingCredential,
  pairingCountdownSeconds,
  remotePairingReadiness,
} from "../workspace/remoteAccess";

type Pairing = {
  payload: RemotePairingQrPayload;
  expiresAt: number;
};

function formatCountdown(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  const remainder = seconds % 60;
  return `${minutes}:${remainder.toString().padStart(2, "0")}`;
}

function formatTimestamp(timestampMs: number | null): string {
  if (timestampMs === null) return "Never";
  return new Date(timestampMs).toLocaleString();
}

export function RemoteAccess() {
  const [status, setStatus] = useState<RemoteAccessSnapshot | null>(null);
  const [statusLoading, setStatusLoading] = useState(true);
  const [statusError, setStatusError] = useState<string | null>(null);
  const [toggleBusy, setToggleBusy] = useState(false);
  const [revokingDeviceId, setRevokingDeviceId] = useState<string | null>(null);
  const [deviceError, setDeviceError] = useState<string | null>(null);
  const [pairingOpen, setPairingOpen] = useState(false);
  const [pairingLoading, setPairingLoading] = useState(false);
  const [pairingError, setPairingError] = useState<string | null>(null);
  const [pairing, setPairing] = useState<Pairing | null>(null);
  const [copiedPairingField, setCopiedPairingField] = useState<string | null>(null);
  const [expired, setExpired] = useState(false);
  const [remainingSeconds, setRemainingSeconds] = useState<number | null>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const statusRequestRef = useRef(0);
  const [openaiStatus, setOpenaiStatus] = useState<CredentialStatus | null>(null);
  const [openaiKey, setOpenaiKey] = useState("");
  const [openaiBusy, setOpenaiBusy] = useState(false);
  const [openaiError, setOpenaiError] = useState<string | null>(null);

  const closePairing = useCallback(() => {
    setPairingOpen(false);
    setPairingLoading(false);
    setPairingError(null);
    setPairing(null);
    setCopiedPairingField(null);
    setExpired(false);
  }, []);

  const copyPairingField = useCallback(async (label: string, value: string) => {
    if (!navigator.clipboard) {
      setPairingError("Clipboard access is unavailable. Use the QR scanner instead.");
      return;
    }
    try {
      await navigator.clipboard.writeText(value);
      setCopiedPairingField(label);
    } catch {
      setPairingError("The pairing value could not be copied. Use the QR scanner instead.");
    }
  }, []);

  const refreshStatus = useCallback((initial = false) => {
    if (initial) setStatusLoading(true);
    const requestID = ++statusRequestRef.current;
    return remoteAccessStatus()
      .then((next) => {
        if (requestID !== statusRequestRef.current) return;
        setStatus(next);
        setStatusError(null);
        if (!next.enabled) {
          setPairingOpen(false);
          setPairing(null);
          setExpired(false);
        }
      })
      .catch((cause: unknown) => {
        if (requestID !== statusRequestRef.current) return;
        setStatusError(errorMessage(cause));
      })
      .finally(() => {
        if (initial) setStatusLoading(false);
      });
  }, []);

  useEffect(() => {
    void refreshStatus(true);
    const timer = window.setInterval(() => { if (!document.hidden) void refreshStatus(); }, 2000);
    return () => window.clearInterval(timer);
  }, [refreshStatus]);

  useEffect(() => {
    providerSettings()
      .then((items) => {
        setOpenaiStatus(
          items.find((item) => item.providerId === "openai") ?? null,
        );
      })
      .catch(() => {
        setOpenaiStatus(null);
      });
  }, []);

  useEffect(() => {
    if (pairing === null) {
      setRemainingSeconds(null);
      return;
    }

    const updateCountdown = () => {
      const next = Math.max(
        0,
        pairingCountdownSeconds(pairing.expiresAt, Date.now()),
      );
      setRemainingSeconds(next);
      if (next === 0) {
        setPairing(null);
        setExpired(true);
      }
    };

    updateCountdown();
    const timer = window.setInterval(updateCountdown, 1000);
    return () => window.clearInterval(timer);
  }, [pairing]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (canvas === null || pairing === null) return;

    let active = true;
    const cssSize = 280;
    const pixelSize = Math.ceil(cssSize * (window.devicePixelRatio || 1));
    void QRCode.toCanvas(canvas, JSON.stringify(pairing.payload), {
      width: pixelSize,
      margin: 3,
      errorCorrectionLevel: "M",
      color: { dark: "#121214", light: "#ffffff" },
    }).catch(() => {
      if (active) setPairingError("The pairing code could not be rendered.");
    });
    return () => {
      active = false;
    };
  }, [pairing]);

  useEffect(() => {
    if (!pairingOpen) return;
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") closePairing();
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => window.removeEventListener("keydown", closeOnEscape);
  }, [closePairing, pairingOpen]);

  const generatePairing = useCallback(async () => {
    setPairingOpen(true);
    setPairingLoading(true);
    setPairingError(null);
    setPairing(null);
    setCopiedPairingField(null);
    setExpired(false);

    if (status?.enabled !== true) {
      setPairingError("Enable Remote Access before pairing a device.");
      setPairingLoading(false);
      return;
    }
    const readiness = remotePairingReadiness(status);
    if (!readiness.canPair) {
      setPairingError(readiness.reason ?? "No secure pairing transport is available.");
      setPairingLoading(false);
      return;
    }
    if (status.deviceId === null) {
      setPairingError("Remote Access is not configured yet.");
      setPairingLoading(false);
      return;
    }

    try {
      const offer = await createRemotePairingV2();
      if (
        !Number.isFinite(offer.expiresAt) ||
        offer.expiresAt <= Date.now()
      ) {
        throw new Error("The pairing offer is already expired.");
      }
      const payload = buildRemotePairingQrPayload(offer);
      if (payload === null) throw new Error("The desktop returned an invalid pairing offer.");
      setPairing({ expiresAt: offer.expiresAt, payload });
    } catch (cause: unknown) {
      setPairingError(errorMessage(cause));
    } finally {
      setPairingLoading(false);
    }
  }, [status]);

  const toggleRemoteAccess = useCallback(async () => {
    if (status === null) return;
    setToggleBusy(true);
    setStatusError(null);
    statusRequestRef.current += 1;
    try {
      const next = status.enabled
        ? await disableRemoteAccess()
        : await enableRemoteAccess(status.relayUrl ?? undefined);
      statusRequestRef.current += 1;
      setStatus(next);
      if (!next.enabled) closePairing();
    } catch (cause: unknown) {
      setStatusError(errorMessage(cause));
    } finally {
      setToggleBusy(false);
    }
  }, [closePairing, status]);

  const revokeDevice = useCallback(async (deviceId: string) => {
    setRevokingDeviceId(deviceId);
    setDeviceError(null);
    try {
      const result = await revokeRemotePairedDevice(deviceId);
      if (!result.revoked) throw new Error("This device could not be revoked.");
      await refreshStatus();
    } catch (cause: unknown) {
      setDeviceError(errorMessage(cause));
    } finally {
      setRevokingDeviceId(null);
    }
  }, [refreshStatus]);

  const readiness = status
    ? remotePairingReadiness(status)
    : { canPair: false, modes: [], reason: null };
  const localConnectionState = status?.localReady ? "connected" : "offline";
  const localConnectionLabel = statusLoading && status === null
    ? "Connecting"
    : status?.localReady
      ? "Local connection ready"
      : status?.enabled && status.directListenerReady
        ? "Local address unavailable"
        : status?.enabled
          ? "Local connection unavailable"
          : "Remote access off";
  const relayConnectionState = status?.relayOnline ? "connected" : "offline";
  const relayConnectionLabel = status?.relayOnline ? "Relay connected" : "Relay unavailable";
  const canPair = readiness.canPair;
  const pairingAvailabilityLabel = readiness.canPair
    ? `Pairing available over ${readiness.modes.map((mode) => mode === "direct" ? "Local connection" : "Relay").join(" and ")}.`
    : status?.enabled
      ? readiness.reason ?? "Pairing unavailable."
      : "Enable Remote Access to pair a device.";
  const activePairedDevices = status?.pairedDevices?.filter(
    (device) => device.activatedAtMs !== null && device.revokedAtMs === null,
  ) ?? [];
  const openaiConfigured = openaiStatus?.configured === true;

  const saveOpenaiKey = () => {
    const secret = openaiKey.trim();
    if (!secret) {
      setOpenaiError("Paste an OpenAI API key first.");
      return;
    }
    setOpenaiBusy(true);
    setOpenaiError(null);
    saveProviderCredential("openai", secret)
      .then((next) => {
        setOpenaiStatus(next);
        setOpenaiKey("");
      })
      .catch((cause: unknown) => setOpenaiError(errorMessage(cause)))
      .finally(() => setOpenaiBusy(false));
  };

  const removeOpenaiKey = () => {
    setOpenaiBusy(true);
    setOpenaiError(null);
    removeProviderCredential("openai")
      .then((next) => {
        setOpenaiStatus(next);
        setOpenaiKey("");
      })
      .catch((cause: unknown) => setOpenaiError(errorMessage(cause)))
      .finally(() => setOpenaiBusy(false));
  };

  return (
    <div className="remote">
      <div className="remote__card">
        <section className="remote__section">
          <div className="remote__setting-row">
            <div className="remote__text-block">
              <h3 className="remote__heading">FlagForge AI Remote Access</h3>
              <p className="remote__copy">
                Connect the iPhone companion app to this computer over the local network. Relay availability is shown separately for remote access away from this network.
              </p>
            </div>
            <button
              type="button"
              className="remote__switch"
              role="switch"
              aria-checked={status?.enabled === true}
              disabled={status === null || toggleBusy}
              onClick={() => void toggleRemoteAccess()}
            >
              <span className="remote__switch-track">
                <span className="remote__switch-thumb" />
              </span>
            </button>
          </div>
          <div className="remote__status-bar">
            <div className="remote__status" data-state={localConnectionState}>
              <span className="remote__status-dot" aria-hidden="true" />
              <span>{localConnectionLabel}</span>
            </div>
            {status?.enabled ? (
              <div className="remote__status" data-state={relayConnectionState}>
                <span className="remote__status-dot" aria-hidden="true" />
                <span>{relayConnectionLabel}</span>
              </div>
            ) : null}
            {status?.deviceId ? (
              <span className="remote__device-id">
                Device ID: <code>{status.deviceId.slice(0, 12)}…</code>
              </span>
            ) : null}
          </div>
          {statusError ? (
            <p className="alert alert--error" role="alert">
              {statusError}
            </p>
          ) : null}
        </section>

        <section className="remote__section">
          <h3 className="remote__heading">GPT-Live OpenAI key</h3>
          <p className="remote__copy">
            The iPhone never stores this key. FlagForge AI Desktop uses it to
            open GPT-Live 1 for the Voice tab.
          </p>
          <p className="remote__copy">
            {openaiConfigured
              ? `Key saved${openaiStatus?.lastFourCharacters ? ` ····${openaiStatus.lastFourCharacters}` : ""}.`
              : "No OpenAI key saved yet. Paste a key from platform.openai.com."}
          </p>
          <div className="remote__key-row">
            <input
              type="password"
              className="remote__key-input"
              value={openaiKey}
              autoComplete="off"
              spellCheck={false}
              placeholder={
                openaiConfigured
                  ? "Enter a new key to replace the saved one"
                  : "sk-…"
              }
              aria-label="OpenAI API key for GPT-Live"
              onChange={(event) => setOpenaiKey(event.currentTarget.value)}
            />
            <Button
              compact
              disabled={openaiBusy || openaiKey.trim().length === 0}
              loading={openaiBusy}
              onClick={saveOpenaiKey}
            >
              Save key
            </Button>
            {openaiConfigured ? (
              <Button
                compact
                variant="ghost"
                disabled={openaiBusy}
                onClick={removeOpenaiKey}
              >
                Remove
              </Button>
            ) : null}
          </div>
          {openaiError ? (
            <p className="alert alert--error" role="alert">
              {openaiError}
            </p>
          ) : null}
        </section>

        <section className="remote__section remote__section--mobile">
          <div className="remote__mobile-row">
            <div className="remote__mobile-icon" aria-hidden="true">
              <ShieldCheckIcon size={20} />
            </div>
            <div className="remote__mobile-body">
              <h3 className="remote__heading">Pair Mobile Device</h3>
              <p className="remote__copy">
                Scan a secure, single-use QR code from the iPhone companion app on iOS to pair this computer.
              </p>
              <p className="remote__copy">{pairingAvailabilityLabel}</p>
            </div>
            <Button
              compact
              disabled={!canPair}
              loading={pairingLoading}
              onClick={() => void generatePairing()}
            >
              Pair New Device
            </Button>
          </div>
        </section>

        <section className="remote__section">
          <h3 className="remote__heading">Paired Devices</h3>
          {activePairedDevices.length === 0 ? (
            <p className="remote__copy">No active paired devices.</p>
          ) : (
            activePairedDevices.map((device) => (
              <div className="remote__mobile-row" key={device.deviceId}>
                <div className="remote__mobile-body">
                  <p className="remote__copy">
                    <strong>{device.name}</strong>
                    {device.platform ? ` · ${device.platform}` : ""}
                  </p>
                  <p className="remote__copy">
                    Last seen: {formatTimestamp(device.lastSeenAtMs)}
                    {device.lastTransport ? ` · ${device.lastTransport}` : ""}
                  </p>
                </div>
                <Button
                  compact
                  variant="ghost"
                  disabled={revokingDeviceId !== null}
                  loading={revokingDeviceId === device.deviceId}
                  onClick={() => void revokeDevice(device.deviceId)}
                >
                  Revoke
                </Button>
              </div>
            ))
          )}
          {deviceError ? (
            <p className="alert alert--error" role="alert">
              {deviceError}
            </p>
          ) : null}
        </section>

        <details className="remote__section">
          <summary className="remote__heading">Advanced diagnostics</summary>
          <p className="remote__copy">
            Local port: {status?.directPort ?? "—"} · Connected devices: {status?.connectedCount ?? 0}
          </p>
          <p className="remote__copy">
            Protocol: {status?.protocolVersion ?? "—"} · Secure channel: {status?.channelVersion ?? "—"}
          </p>
          {status?.identityFingerprint ? (
            <p className="remote__copy">
              Desktop fingerprint: <code>{status.identityFingerprint}</code>
            </p>
          ) : null}
          {status?.localEndpoints?.length ? (
            <div className="remote__copy">
              Local endpoints:
              <ul>
                {status.localEndpoints?.map((endpoint) => (
                  <li key={endpoint}><code>{endpoint}</code></li>
                ))}
              </ul>
            </div>
          ) : null}
          {status?.relayError ? (
            <p className="remote__copy">Relay: {status.relayError}</p>
          ) : null}
          {status?.directError ? (
            <p className="remote__copy">Local: {status.directError}</p>
          ) : null}
          {status?.diagnostics?.length ? (
            <ul className="remote__copy">
              {status.diagnostics?.map((event, index) => (
                <li key={`${event.timestampMs}-${event.code}-${index}`}>
                  {formatTimestamp(event.timestampMs)} · {event.code}
                  {event.deviceId ? ` · device ${event.deviceId}` : ""}
                  {event.remoteAddr ? ` · ${event.remoteAddr}` : ""}
                  {event.detail ? ` · ${event.detail}` : ""}
                </li>
              ))}
            </ul>
          ) : (
            <p className="remote__copy">No connection events recorded.</p>
          )}
        </details>
      </div>

      {pairingOpen ? (
        <div
          className="remote__modal-backdrop"
          role="presentation"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget) closePairing();
          }}
        >
          <section
            className="remote__modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="pair-proofstack-mobile"
          >
            <div className="remote__modal-head">
              <div>
                <p className="remote__eyebrow">Secure Pairing</p>
                <h2 id="pair-proofstack-mobile" className="remote__modal-title">
                  Pair iPhone companion app
                </h2>
              </div>
              <button
                type="button"
                className="remote__modal-close"
                aria-label="Close pairing dialog"
                onClick={closePairing}
              >
                <CloseIcon size={16} />
              </button>
            </div>

            <p className="remote__modal-lede">
              Open the iPhone companion app on your iPhone and tap <strong>Scan Desktop QR</strong>.
            </p>

            <div className="remote__qr-shell">
              {pairingLoading ? (
                <div className="remote__qr-placeholder">Generating cryptographically secure token…</div>
              ) : pairing !== null ? (
                <canvas
                  ref={canvasRef}
                  className="remote__qr"
                  role="img"
                  aria-label="iPhone companion app pairing QR code"
                />
              ) : expired ? (
                <div className="remote__qr-placeholder remote__qr-placeholder--expired">
                  Pairing token expired
                </div>
              ) : (
                <div className="remote__qr-placeholder">Pairing token unavailable</div>
              )}
            </div>

            {pairing !== null && remainingSeconds !== null ? (
              <p className="remote__expires">
                Code expires in <strong>{formatCountdown(remainingSeconds)}</strong>
              </p>
            ) : expired ? (
              <p className="remote__expires remote__expires--expired">
                Pairing code has expired. Generate a new code to continue.
              </p>
            ) : null}

            {pairing !== null ? (
              <>
                <p className="remote__copy">
                  Using a simulator? Copy each value into Connection → Enter a pairing code instead. Manual pairing uses the one-time relay credential, not the secure QR bootstrap secret.
                </p>
                <div className="remote__modal-actions" aria-label="Simulator pairing values">
                  <Button
                    variant="secondary"
                    onClick={() => void copyPairingField("Desktop ID", pairing.payload.desktopId)}
                  >
                    Copy Desktop ID
                  </Button>
                  <Button
                    variant="secondary"
                    disabled={manualPairingCredential(pairing.payload) === null}
                    onClick={() => {
                      const credential = manualPairingCredential(pairing.payload);
                      if (credential !== null) {
                        void copyPairingField("Pairing credential", credential);
                      }
                    }}
                  >
                    Copy pairing credential
                  </Button>
                </div>
                {copiedPairingField ? (
                  <p className="remote__expires" role="status">
                    {copiedPairingField} copied to the clipboard.
                  </p>
                ) : null}
              </>
            ) : null}

            {pairingError ? (
              <p className="alert alert--error" role="alert">
                {pairingError}
              </p>
            ) : null}

            <div className="remote__modal-actions">
              <Button
                variant="secondary"
                disabled={pairingLoading}
                loading={pairingLoading}
                onClick={() => void generatePairing()}
              >
                Generate New Code
              </Button>
              <Button variant="ghost" onClick={closePairing}>
                Done
              </Button>
            </div>
          </section>
        </div>
      ) : null}
    </div>
  );
}
