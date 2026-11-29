import { useCallback, useEffect, useState } from "react";
import { Button } from "../Button";
import { AlertIcon, CheckIcon } from "../Icons";
import {
  errorMessage,
  simulatorOpenPrivacySettings,
  simulatorPermissions,
  simulatorRequestPermissions,
} from "../../lib/api";
import type { SimulatorPermissionStatus } from "../../types";

export function SimulatorSettingsPanel() {
  const [status, setStatus] = useState<SimulatorPermissionStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(() => {
    return simulatorPermissions()
      .then((next) => {
        setStatus(next);
        setError(null);
      })
      .catch((cause: unknown) => setError(errorMessage(cause)));
  }, []);

  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => { if (!document.hidden) void refresh(); }, 2500);
    return () => window.clearInterval(timer);
  }, [refresh]);

  return (
    <div className="notif">
      <p className="agents__note">
        The Simulator workspace boots Apple’s iOS Simulator, slims background
        daemons inside that device only, and embeds the screen beside Code.
        Screen Recording captures the Simulator window. Accessibility forwards
        taps and keys. Xcode and an iOS runtime provide CoreSimulator.
        FlagForge AI never modifies host launchd or Apple’s shared runtime.
        Daemon lists and measurement method are derived from SimSlim (MIT,
        Copyright 2026 Interlap).
      </p>
      {error ? <p className="agents__note">{error}</p> : null}
      <div className="notif__card">
        <div className="agents__perm-info">
          {status?.screenRecording ? <CheckIcon size={16} /> : <AlertIcon size={16} />}
          Screen Recording {status?.screenRecording ? "✓" : "—"}
          <Button
            variant="secondary"
            compact
            onClick={() => void simulatorOpenPrivacySettings("screenRecording")}
          >
            Open Settings
          </Button>
        </div>
        <div className="agents__perm-info">
          {status?.accessibility ? <CheckIcon size={16} /> : <AlertIcon size={16} />}
          Accessibility {status?.accessibility ? "✓" : "—"}
          <Button
            variant="secondary"
            compact
            onClick={() => void simulatorOpenPrivacySettings("accessibility")}
          >
            Open Settings
          </Button>
        </div>
        <div className="agents__perm-info">
          {status?.xcode ? <CheckIcon size={16} /> : <AlertIcon size={16} />}
          Xcode {status?.xcode ? "✓" : "—"}
        </div>
        <div className="agents__perm-info">
          {status?.iosRuntime ? <CheckIcon size={16} /> : <AlertIcon size={16} />}
          iOS Runtime {status?.iosRuntime ? "✓" : "—"}
        </div>
        <Button
          compact
          disabled={busy}
          onClick={() => {
            setBusy(true);
            void simulatorRequestPermissions()
              .then(setStatus)
              .catch((cause: unknown) => setError(errorMessage(cause)))
              .finally(() => setBusy(false));
          }}
        >
          Request permissions
        </Button>
      </div>
    </div>
  );
}
