import { useEffect, useRef, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import packageJson from "../../package.json";
import { Button } from "../components/Button";
import { Mark } from "../components/Mark";
import { AlertIcon, ArrowUpIcon, CheckIcon, PackageIcon, RefreshIcon, ShieldCheckIcon } from "../components/Icons";
import { ReleaseNotes, VersionDetails } from "../components/updates/UpdateDetails";
import {
  checkForAppUpdate, installAppUpdate, isTauriDesktop, relaunchUpdatedApp,
  type AppUpdateProgress, type AvailableAppUpdate,
} from "../workspace/updater";

type UpdateStatus = "idle" | "checking" | "current" | "available" | "installed" | "error";

export function Updates() {
  const desktop = isTauriDesktop();
  const mounted = useRef(false);
  const busy = useRef(false);
  const updateRef = useRef<AvailableAppUpdate | null>(null);
  const [version, setVersion] = useState(packageJson.version);
  const [status, setStatus] = useState<UpdateStatus>("idle");
  const [update, setUpdate] = useState<AvailableAppUpdate | null>(null);
  const [lastChecked, setLastChecked] = useState<number | null>(null);
  const [progress, setProgress] = useState<AppUpdateProgress | null>(null);
  const [installing, setInstalling] = useState(false);
  const [restarting, setRestarting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    mounted.current = true;
    if (desktop) {
      void getVersion().then((value) => {
        if (mounted.current) setVersion(value);
      }).catch(() => { /* The bundled version remains available offline. */ });
    }
    return () => {
      mounted.current = false;
      // An active install owns its resource until it completes.
      if (!busy.current) {
        void updateRef.current?.close().catch(() => {});
        updateRef.current = null;
      }
    };
  }, [desktop]);

  const handleCheck = async () => {
    if (!desktop || busy.current) return;
    busy.current = true;
    const previous = updateRef.current;
    updateRef.current = null;
    void previous?.close().catch(() => {});
    setStatus("checking");
    setUpdate(null);
    setProgress(null);
    setError(null);
    try {
      const next = await checkForAppUpdate({ fullNotes: true });
      if (!mounted.current) {
        void next?.close().catch(() => {});
        return;
      }
      setLastChecked(Date.now());
      updateRef.current = next;
      setUpdate(next);
      if (next !== null) setVersion(next.currentVersion);
      setStatus(next === null ? "current" : "available");
    } catch {
      if (mounted.current) {
        setStatus("error");
        setError("The update service could not be reached. Check your connection and try again.");
      }
    } finally {
      busy.current = false;
    }
  };

  const handleInstall = async () => {
    if (update === null || busy.current) return;
    busy.current = true;
    setInstalling(true);
    setError(null);
    setProgress({ downloadedBytes: 0, contentLength: null });
    try {
      await installAppUpdate(update, (next) => {
        if (mounted.current) setProgress(next);
      });
      if (mounted.current) setStatus("installed");
    } catch {
      if (mounted.current) setError("The update could not be installed. Try downloading it again.");
    } finally {
      busy.current = false;
      if (mounted.current) {
        setInstalling(false);
      } else {
        void update.close().catch(() => {});
        updateRef.current = null;
      }
    }
  };

  const handleRestart = async () => {
    if (busy.current) return;
    busy.current = true;
    setRestarting(true);
    setError(null);
    try {
      await relaunchUpdatedApp();
    } catch {
      if (mounted.current) setError("Restart FlagForge AI manually to finish applying the update.");
    } finally {
      busy.current = false;
      if (mounted.current) setRestarting(false);
      else {
        void updateRef.current?.close().catch(() => {});
        updateRef.current = null;
      }
    }
  };

  const percent = progress?.contentLength && progress.contentLength > 0
    ? Math.max(0, Math.min(100, Math.floor(progress.downloadedBytes / progress.contentLength * 100)))
    : undefined;
  const title = !desktop ? "Updates happen in the desktop app"
    : installing ? "Installing your update"
    : status === "checking" ? "Checking for updates…"
    : status === "current" ? "You’re up to date"
    : status === "available" ? "A new version is available"
    : status === "installed" ? "Ready to restart"
    : status === "error" ? "Unable to check for updates"
    : "Keep your workspace up to date";
  const description = !desktop ? "Open FlagForge AI on your computer to check for and install the latest version."
    : installing ? "FlagForge AI will restart automatically when installation is complete."
    : status === "checking" ? "Looking for the latest version of FlagForge AI."
    : status === "current" ? "You’re running the latest version of FlagForge AI."
    : status === "available" ? `Version ${update?.version} is ready. Review what’s new below before installing.`
    : status === "installed" ? "Your update is installed. Restart FlagForge AI to finish."
    : status === "error" ? "Your installed version is still available to use."
    : "Check for the latest improvements and fixes for FlagForge AI.";

  return (
    <div className="updates">
      <header className="updates__header">
        <h1>Updates</h1>
        <p>The latest for your workspace.</p>
      </header>

      <section className="updates__panel" aria-label="FlagForge AI software update">
        <div className="updates__identity">
          <Mark size={72} variant="container" thinking={status === "checking" || installing} />
          <div className="updates__product">
            <h2>FlagForge AI</h2>
            <p>Your workspace for AI agents.</p>
          </div>
          <VersionDetails version={version} preview={!desktop} />
        </div>

        <div className="updates__status" data-state={status}>
          <div className="updates__status-copy" role="status" aria-live="polite" aria-atomic="true">
            <h3>
              {status === "current" ? <CheckIcon size={18} /> : null}
              {title}
            </h3>
            <p>{description}</p>
          </div>
          {error !== null ? <p className="updates__error" role="alert"><AlertIcon size={16} />{error}</p> : null}
          {installing ? (
            <div className="updates__progress">
              <div><span>{percent === 100 ? "Finishing installation…" : "Downloading update…"}</span><span>{percent === undefined ? "" : `${percent}%`}</span></div>
              <progress max={100} value={percent} aria-label="Update download" />
            </div>
          ) : null}
          <div className="updates__actions">
            {status === "available" ? (
              <Button className="updates__primary" icon={<PackageIcon size={16} />} loading={installing} onClick={() => void handleInstall()}>
                {installing ? "Installing update…" : "Download and install"}
              </Button>
            ) : status === "installed" ? (
              <Button className="updates__primary" icon={<ArrowUpIcon size={16} />} loading={restarting} onClick={() => void handleRestart()}>
                {restarting ? "Restarting…" : "Restart FlagForge AI"}
              </Button>
            ) : (
              <Button className="updates__primary" icon={<RefreshIcon size={16} />} loading={status === "checking"} disabled={!desktop} onClick={() => void handleCheck()}>
                {status === "checking" ? "Checking for updates…" : "Check for updates"}
              </Button>
            )}
            {status === "available" ? <Button variant="ghost" disabled={installing} onClick={() => void handleCheck()}>Check again</Button> : null}
            <span className="updates__checked">
              {!desktop ? "Desktop app required" : lastChecked === null ? "Not checked yet" : `Last checked at ${new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" }).format(lastChecked)}`}
            </span>
          </div>
          {status === "available" && !installing ? <p className="updates__restart-note">Save your work first. FlagForge AI restarts after installation.</p> : null}
        </div>
        <div className="updates__verification"><ShieldCheckIcon size={15} /><span>Every update is verified before installation.</span></div>
      </section>

      <ReleaseNotes update={update} checking={status === "checking"} current={status === "current"} preview={!desktop} failed={status === "error"} />

      <details className="updates__help">
        <summary>How updates work</summary>
        <ol>
          <li><strong>Check for updates.</strong> FlagForge AI looks for a newer release.</li>
          <li><strong>Review what changed.</strong> Read the release notes before installing.</li>
          <li><strong>Download and restart.</strong> The app verifies the update, installs it, and relaunches.</li>
        </ol>
      </details>
    </div>
  );
}
