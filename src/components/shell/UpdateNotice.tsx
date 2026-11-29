import { useEffect, useRef, useState } from "react";
import { Button } from "../Button";
import { PackageIcon } from "../Icons";
import {
  checkForAppUpdate,
  installAppUpdate,
  relaunchUpdatedApp,
  type AppUpdateProgress,
  type AvailableAppUpdate,
} from "../../workspace/updater";

const CHECK_DELAY_MS = 4_000;
const CHECK_INTERVAL_MS = 30 * 60 * 1_000;

function updateError(): string {
  return "The update could not be installed. Try again from the next launch.";
}

function progressLabel(progress: AppUpdateProgress): string {
  if (progress.contentLength === null || progress.contentLength <= 0) {
    return "Downloading update…";
  }
  const percent = Math.min(
    100,
    Math.round((progress.downloadedBytes / progress.contentLength) * 100),
  );
  return `Downloading update… ${percent}%`;
}

export function UpdateNotice() {
  const [update, setUpdate] = useState<AvailableAppUpdate | null>(null);
  const [dismissed, setDismissed] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [installed, setInstalled] = useState(false);
  const [progress, setProgress] = useState<AppUpdateProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const updateRef = useRef<AvailableAppUpdate | null>(null);
  const closedUpdate = useRef(false);
  const checkInFlight = useRef(false);

  useEffect(() => {
    let active = true;

    const acceptUpdate = (next: AvailableAppUpdate) => {
      const current = updateRef.current;
      if (current?.version === next.version) {
        // The updater object owns resources, so close duplicate checks while
        // keeping the existing notice and its install action alive.
        void next.close();
        return;
      }
      if (current !== null && !closedUpdate.current) {
        closedUpdate.current = true;
        void current.close();
      }
      updateRef.current = next;
      closedUpdate.current = false;
      setDismissed(false);
      setInstalled(false);
      setError(null);
      setUpdate(next);
    };

    const check = async () => {
      if (!active || checkInFlight.current) return;
      checkInFlight.current = true;
      try {
        const next = await checkForAppUpdate();
        if (!active) {
          if (next !== null) void next.close();
          return;
        }
        if (next !== null) acceptUpdate(next);
      } catch {
        // A missing feed or a development build should never block the app.
      } finally {
        checkInFlight.current = false;
      }
    };

    const timer = window.setTimeout(() => {
      void check();
    }, CHECK_DELAY_MS);
    const interval = window.setInterval(() => {
      void check();
    }, CHECK_INTERVAL_MS);
    const onFocus = () => {
      void check();
    };
    const onVisibilityChange = () => {
      if (document.visibilityState === "visible") void check();
    };

    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibilityChange);

    return () => {
      active = false;
      window.clearTimeout(timer);
      window.clearInterval(interval);
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibilityChange);

      const current = updateRef.current;
      if (current !== null && !closedUpdate.current) {
        closedUpdate.current = true;
        void current.close();
      }
    };
  }, []);

  const closeCurrentUpdate = () => {
    const current = updateRef.current;
    if (current === null || closedUpdate.current) return;
    closedUpdate.current = true;
    void current.close();
  };

  if (update === null || dismissed) return null;

  const install = async () => {
    setInstalling(true);
    setError(null);
    try {
      const relaunched = await installAppUpdate(update, setProgress);
      if (!relaunched) setInstalled(true);
    } catch {
      setError(updateError());
    } finally {
      setInstalling(false);
    }
  };

  const dismiss = () => {
    setDismissed(true);
    closeCurrentUpdate();
  };

  const restart = async () => {
    try {
      await relaunchUpdatedApp();
    } catch {
      setError("Restart FlagForge AI manually to finish applying the update.");
    }
  };

  return (
    <aside className="update-notice update-notice--sidebar" role="status" aria-live="polite">
      <button
        type="button"
        className="update-notice__dismiss"
        onClick={dismiss}
        aria-label="Dismiss update notification"
      >
        ×
      </button>
      <div className="update-notice__header">
        <span className="update-notice__icon" aria-hidden="true">
          <PackageIcon size={15} />
        </span>
        <div className="update-notice__heading">
          <p className="update-notice__eyebrow">New update available</p>
          <h2 className="update-notice__title">
            FlagForge AI <span>v{update.version}</span>
          </h2>
        </div>
      </div>
      <p className="update-notice__copy">
        {installed
          ? "Installed — restart to finish updating."
          : "Download now to get the latest FlagForge AI improvements."}
      </p>
      {error !== null ? (
        <p className="update-notice__error" role="alert">
          {error}
        </p>
      ) : null}
      {progress !== null && installing ? (
        <p className="update-notice__progress">{progressLabel(progress)}</p>
      ) : null}
      <div className="update-notice__actions">
        {installed ? (
          <Button className="update-notice__download" onClick={() => void restart()}>
            Restart now
          </Button>
        ) : (
          <Button
            className="update-notice__download"
            icon={<PackageIcon size={14} />}
            loading={installing}
            onClick={() => void install()}
          >
            Download now
          </Button>
        )}
        {!installed ? (
          <Button
            compact
            variant="ghost"
            onClick={dismiss}
            disabled={installing}
          >
            Later
          </Button>
        ) : null}
      </div>
    </aside>
  );
}
