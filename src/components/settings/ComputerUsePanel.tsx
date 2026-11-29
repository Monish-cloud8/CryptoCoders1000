import { useCallback, useEffect, useState } from "react";
import { Button } from "../Button";
import { AlertIcon, CheckIcon, MonitorIcon, ShieldCheckIcon } from "../Icons";
import {
  computerUseOpenSettings,
  computerUseRequestPermissions,
  computerUseSetAllowRemote,
  computerUseSetEnabled,
  computerUseStatus,
  errorMessage,
} from "../../lib/api";
import {
  COMPUTER_USE_ENABLE_LABEL,
  COMPUTER_USE_LEDE,
  COMPUTER_USE_REMOTE_LABEL,
  permissionLabel,
  statusLabel,
} from "../../workspace/computerUse";
import type { ComputerUseStatus } from "../../types";

export function ComputerUsePanel() {
  const [status, setStatus] = useState<ComputerUseStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(() => {
    return computerUseStatus()
      .then((next) => {
        setStatus(next);
        setError(null);
      })
      .catch((cause: unknown) => setError(errorMessage(cause)));
  }, []);

  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => { if (!document.hidden) void refresh(); }, 2500);
    const onFocus = () => void refresh();
    window.addEventListener("focus", onFocus);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", onFocus);
    };
  }, [refresh]);

  const toggleEnabled = useCallback(async () => {
    if (status === null) return;
    setBusy(true);
    setError(null);
    try {
      setStatus(await computerUseSetEnabled(!status.enabled));
    } catch (cause: unknown) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }, [status]);

  const toggleRemote = useCallback(async () => {
    if (status === null) return;
    setBusy(true);
    setError(null);
    try {
      setStatus(await computerUseSetAllowRemote(!status.allowRemoteComputerUse));
    } catch (cause: unknown) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }, [status]);

  const requestPermissions = useCallback(async () => {
    setBusy(true);
    setError(null);
    try {
      setStatus(await computerUseRequestPermissions());
    } catch (cause: unknown) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }, []);

  const openPane = useCallback(async (kind: "accessibility" | "screenRecording") => {
    setError(null);
    try {
      await computerUseOpenSettings(kind);
    } catch (cause: unknown) {
      setError(errorMessage(cause));
    }
  }, []);

  const granted = (ok: boolean) => (ok ? "granted" : "missing");
  const statusState = status?.ready
    ? "ready"
    : status?.enabled
      ? "blocked"
      : "off";

  return (
    <div className="notif">
      <p className="agents__note">{COMPUTER_USE_LEDE}</p>

      <div className="notif__card">
        <div className="notif__section">
          <div className="notif__header-row">
            <div className="notif__icon-box" aria-hidden="true">
              <MonitorIcon size={18} />
            </div>
            <div className="notif__text-block">
              <h3 className="notif__title">{COMPUTER_USE_ENABLE_LABEL}</h3>
              <p className="notif__desc">
                Directed agents can open apps, click, type, and read the screen
                through FlagForge AI. Nothing runs until this is on and both
                permissions are granted.
              </p>
            </div>
            <button
              type="button"
              className="notif__switch"
              role="switch"
              aria-label={COMPUTER_USE_ENABLE_LABEL}
              aria-checked={status?.enabled === true}
              disabled={status === null || busy}
              onClick={() => void toggleEnabled()}
            >
              <span className="notif__switch-track">
                <span className="notif__switch-thumb" />
              </span>
            </button>
          </div>
        </div>

        <div className="notif__section">
          <div className="notif__header-row">
            <div className="notif__icon-box" aria-hidden="true">
              <ShieldCheckIcon size={18} />
            </div>
            <div className="notif__text-block">
              <h3 className="notif__title">macOS permissions</h3>
              <p className="notif__desc">
                Accessibility and Screen Recording must be granted to FlagForge AI,
                not to a helper CLI.
              </p>
            </div>
            <Button
              variant="secondary"
              compact
              disabled={busy}
              onClick={() => void requestPermissions()}
            >
              Request permissions
            </Button>
          </div>

          <div className="agents__perm-info" data-permission="accessibility">
            <div className="agents__perm-icon" aria-hidden="true">
              {status?.accessibility ? <CheckIcon size={16} /> : <AlertIcon size={16} />}
            </div>
            <div className="agents__perm-text">
              <p className="agents__perm-title">Accessibility</p>
              <p className="agents__perm-desc" data-state={granted(status?.accessibility === true)}>
                {status === null ? "Checking…" : permissionLabel(status.accessibility)}
              </p>
            </div>
            <Button
              variant="ghost"
              compact
              onClick={() => void openPane("accessibility")}
            >
              Open System Settings
            </Button>
          </div>

          <div className="agents__perm-info" data-permission="screen-recording">
            <div className="agents__perm-icon" aria-hidden="true">
              {status?.screenRecording ? <CheckIcon size={16} /> : <AlertIcon size={16} />}
            </div>
            <div className="agents__perm-text">
              <p className="agents__perm-title">Screen Recording</p>
              <p className="agents__perm-desc" data-state={granted(status?.screenRecording === true)}>
                {status === null ? "Checking…" : permissionLabel(status.screenRecording)}
              </p>
            </div>
            <Button
              variant="ghost"
              compact
              onClick={() => void openPane("screenRecording")}
            >
              Open System Settings
            </Button>
          </div>
        </div>

        <div className="notif__section" data-disabled={status?.enabled !== true}>
          <div className="notif__header-row">
            <div className="notif__icon-box" aria-hidden="true">
              <ShieldCheckIcon size={18} />
            </div>
            <div className="notif__text-block">
              <h3 className="notif__title">Remote computer use</h3>
              <p className="notif__desc">{COMPUTER_USE_REMOTE_LABEL}</p>
            </div>
            <button
              type="button"
              className="notif__switch"
              role="switch"
              aria-label={COMPUTER_USE_REMOTE_LABEL}
              aria-checked={status?.allowRemoteComputerUse === true}
              disabled={status === null || busy || status.enabled !== true}
              onClick={() => void toggleRemote()}
            >
              <span className="notif__switch-track">
                <span className="notif__switch-thumb" />
              </span>
            </button>
          </div>
        </div>
      </div>

      {error ? (
        <div className="alert alert--error" role="alert">
          <p>{error}</p>
        </div>
      ) : null}

      <div className="notif__hint">
        <p className="notif__hint-text" data-state={statusState} role="status">
          {status === null
            ? "Reading computer use status…"
            : status.ready
              ? "Ready — agents can operate this Mac."
              : status.reason ?? statusLabel(status)}
        </p>
      </div>
    </div>
  );
}
