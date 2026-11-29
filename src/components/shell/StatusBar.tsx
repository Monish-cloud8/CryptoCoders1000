import {
  Fragment,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type RefObject,
} from "react";
import { AgentIcon } from "../AgentIcon";
import { AlertIcon, ChipIcon, RefreshIcon, TaskIcon, TerminalIcon } from "../Icons";
import {
  errorMessage,
  onProviderAccountsChanged,
  onUsageUpdate,
  sessionResources,
  stopAllSessions,
} from "../../lib/api";
import { UsagePopover } from "./UsagePopover";
import {
  meterTone,
  meterWidth,
  readUsage,
  usageProvidersFor,
  usageReading,
  withReading,
  type UsageProvider,
  type UsageReading,
} from "../../workspace/usage";
import type {
  ResourceReport,
  RuntimeDetection,
  RuntimeSessionRecord,
} from "../../types";
import type { UnlistenFn } from "@tauri-apps/api/event";

/** Poll cadences. Open means a popover the user is reading; collapsed is idle. */
const POLL_OPEN_MS = 2_000;
const POLL_COLLAPSED_MS = 10_000;
/**
 * How often the usage cluster re-reads on its own.
 *
 * A backstop, not the mechanism: new readings are pushed as their providers
 * record them. This tick is what keeps the relative text — "resets in 3h 5m",
 * "read 2m ago" — from ageing in place between them.
 */
const USAGE_POLL_MS = 60_000;
/** How long Kill All stays undoable. */
const UNDO_MS = 5_000;

/** Bytes as the status bar says them: "719.5 MB", "1.2 GB". */
export function formatBytes(bytes: number): string {
  if (bytes <= 0) return "0 MB";
  const mb = bytes / 1024 / 1024;
  if (mb < 1) return "<1 MB";
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}

/**
 * Polls the resource sampler, faster while its popover is open.
 *
 * Never throws into render and never blanks on a failed poll: a status bar that
 * flickers to empty every time one sample is late is a status bar people stop
 * believing. The last good report stays until a better one arrives.
 */
function useSessionResources(open: boolean): ResourceReport | null {
  const [report, setReport] = useState<ResourceReport | null>(null);

  useEffect(() => {
    let cancelled = false;
    let timer: number | null = null;

    const poll = async () => {
      try {
        const next = await sessionResources();
        if (!cancelled) setReport(next);
      } catch {
        // Keep the last good report. The next tick may well succeed, and a
        // status bar is not worth an error banner.
      }
      if (!cancelled) {
        timer = window.setTimeout(
          () => void poll(),
          open ? POLL_OPEN_MS : POLL_COLLAPSED_MS,
        );
      }
    };

    void poll();
    return () => {
      cancelled = true;
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [open]);

  return report;
}

/**
 * Keeps provider quotas current: pushed as they change, re-read as a backstop.
 *
 * The push is what makes the meter worth looking at. Both readable providers
 * write their quota as they work — Claude Code every turn, Codex every request
 * — so the number moves *because* of what the person is watching happen, and a
 * meter that finds out on the next minute boundary is wrong at exactly the
 * moment someone is reading it to decide what to start next.
 */
function useUsage(
  providers: UsageProvider[],
): { readings: UsageReading[]; refresh: () => void } {
  const [readings, setReadings] = useState<UsageReading[]>([]);
  const requestId = useRef(0);

  const refresh = useCallback(() => {
    const request = ++requestId.current;
    if (providers.length === 0) {
      setReadings([]);
      return;
    }
    void readUsage(providers).then((next) => {
      if (request === requestId.current) setReadings(next);
    });
  }, [providers]);

  useEffect(() => {
    refresh();
    if (providers.length === 0) return;
    const timer = window.setInterval(() => { if (!document.hidden) refresh(); }, USAGE_POLL_MS);
    // Coming back to the window is the moment the number is most likely stale.
    window.addEventListener("focus", refresh);

    // One provider at a time, merged in place: a Claude turn moves the Claude
    // meter and must not disturb the others beside it.
    let unlisten: UnlistenFn | null = null;
    let unlistenAccounts: UnlistenFn | null = null;
    let cancelled = false;
    void onProviderAccountsChanged(() => {
      if (cancelled) return;
      setReadings([]);
      refresh();
    })
      .then((stop) => {
        if (cancelled) stop();
        else unlistenAccounts = stop;
      })
      .catch(() => {});
    void onUsageUpdate(({ providerId, sample }) => {
      if (cancelled) return;
      if (!providers.some((provider) => provider.id === providerId)) return;
      const next = usageReading(providerId, sample);
      if (next !== null) {
        setReadings((current) => withReading(current, next));
      }
    })
      .then((stop) => {
        // The listener may well be registered after this effect was torn down,
        // in which case the only thing to do with it is stop it.
        if (cancelled) stop();
        else unlisten = stop;
      })
      // A bar without the push still polls. It is not worth an error anywhere.
      .catch(() => {});

    return () => {
      cancelled = true;
      ++requestId.current;
      unlisten?.();
      unlistenAccounts?.();
      window.clearInterval(timer);
      window.removeEventListener("focus", refresh);
    };
  }, [refresh, providers]);

  return { readings, refresh };
}

/** Closes a popover on click-away or Escape, the way every one here does. */
function useDismiss(
  open: boolean,
  anchor: RefObject<HTMLDivElement | null>,
  close: () => void,
) {
  useEffect(() => {
    if (!open) return;
    const onDown = (event: MouseEvent) => {
      if (!anchor.current?.contains(event.target as Node)) close();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open, anchor, close]);
}

/** The whole story for one provider, told as its tooltip. */
function usageTitle(
  provider: UsageProvider,
  reading: UsageReading | undefined,
): string {
  if (reading === undefined || reading.windows.length === 0) {
    return `${provider.label} — ${reading?.unavailable ?? "No usage data yet."}`;
  }
  const parts = reading.windows.map(
    (window) =>
      `${window.label} ${window.percentUsed.toFixed(0)}% used${
        window.resetsIn ? `, resets in ${window.resetsIn}` : ""
      }`,
  );
  // When there *is* a number the tooltip dates it, because a quota read from a
  // file is only as fresh as the last time that CLI ran.
  return `${provider.label} — ${parts.join("; ")}${
    reading.capturedAgo ? ` · read ${reading.capturedAgo}` : ""
  }`;
}

type StatusBarProps = {
  /**
   * Sessions this window happens to know about, used *only* to put a name
   * against a row.
   *
   * Deliberately not the source of the count. The renderer only holds records
   * for the workspace it is showing, while the sampler reports every live
   * process in the app — so counting these would report "2 terminals" with six
   * running elsewhere. A session with no record here still gets a row; it just
   * gets a generic label.
   */
  sessions: RuntimeSessionRecord[];
  /** Tasks in flight, shown beside the terminal count. */
  activeTasks: number;
  onKillSession: (sessionId: string) => void;
  /** Restarts what Kill All stopped. Null when there is nothing to restore. */
  onUndoKillAll: (() => void) | null;
  /** Where the usage panel's "Manage Agents…" goes. */
  onOpenSettings: () => void;
  /**
   * Detected CLIs for this machine. Null until the first detection finishes.
   * The usage cluster lists only the ones that are actually installed.
   */
  runtimes: RuntimeDetection[] | null;
};

/**
 * The 28px band under everything: quotas on the left, machine on the right.
 *
 * Both clusters answer questions that otherwise cost a context switch — "how
 * much of my Claude window is left" and "what is eating my laptop" — which is
 * the whole argument for spending a permanent 28px on them.
 */
export function StatusBar({
  sessions,
  activeTasks,
  onKillSession,
  onUndoKillAll,
  onOpenSettings,
  runtimes,
}: StatusBarProps) {
  const [open, setOpen] = useState(false);
  const [usageOpen, setUsageOpen] = useState(false);
  const report = useSessionResources(open);
  const providers = useMemo(() => usageProvidersFor(runtimes), [runtimes]);
  const { readings, refresh } = useUsage(providers);
  const usagePending = runtimes === null;
  const [undoAt, setUndoAt] = useState<number | null>(null);
  const [killError, setKillError] = useState<string | null>(null);
  const popover = useRef<HTMLDivElement>(null);
  const usageAnchor = useRef<HTMLDivElement>(null);

  const closeRes = useCallback(() => setOpen(false), []);
  const closeUsage = useCallback(() => setUsageOpen(false), []);
  useDismiss(open, popover, closeRes);
  useDismiss(usageOpen, usageAnchor, closeUsage);

  // The undo window closes on its own.
  useEffect(() => {
    if (undoAt === null) return;
    const timer = window.setTimeout(() => setUndoAt(null), UNDO_MS);
    return () => window.clearTimeout(timer);
  }, [undoAt]);

  const byId = new Map(sessions.map((session) => [session.id, session]));
  const live = report?.sessions ?? [];
  // The sampler is the authority: it sees every live process in the app, not
  // just the workspace on screen.
  const terminalCount = live.length;

  /**
   * Kill All: one click, then an undo window.
   *
   * Deliberately not arm-then-confirm. Two clicks add friction at exactly the
   * moment someone is trying to stop something that is running away, which is
   * the one moment friction is least welcome. The stop happens now; the undo is
   * how a misclick is repaired.
   */
  const killAll = async () => {
    setKillError(null);
    try {
      await stopAllSessions();
      setOpen(false);
      setUndoAt(Date.now());
    } catch (cause: unknown) {
      setKillError(errorMessage(cause));
    }
  };

  return (
    <footer className="sbar">
      {/* --- usage cluster (bottom left) --- */}
      <div className="sbar__usage" ref={usageAnchor}>
        {/* One button for the whole cluster: any of these numbers is a reason
            to open the same panel, so the click target is the reading itself
            rather than a smaller thing beside it. */}
        <button
          type="button"
          className="sbar__usage-btn"
          onClick={() => setUsageOpen((current) => !current)}
          aria-expanded={usageOpen}
          aria-haspopup="dialog"
          title="Provider usage"
        >
          {providers.length === 0 ? (
            <span className="sbar__seg">
              <span className="sbar__meter-text">
                {usagePending ? "Checking providers…" : "No CLIs detected"}
              </span>
            </span>
          ) : (
            providers.map((provider) => {
              const reading = readings.find((r) => r.providerId === provider.id);
              const windows = reading?.windows ?? [];
              return (
              // The reason a number is missing is the tooltip, so an absent
              // meter is never just an absence. Never fabricate the number.
              <span
                className="sbar__seg"
                key={provider.id}
                title={usageTitle(provider, reading)}
              >
                <span className="sbar__glyph" aria-hidden="true">
                  <AgentIcon iconKey={provider.iconKey} size={11} colored />
                </span>
                {windows.length === 0 ? (
                  <>
                    <span className="sbar__seg-alert" aria-hidden="true">
                      <AlertIcon size={10} />
                    </span>
                    <span className="sbar__meter-text">
                      {reading?.hint ?? "No usage data"}
                    </span>
                  </>
                ) : (
                  <>
                    {/* The bar draws the first window — the session-length one
                        when the provider has it — and the text says them all. */}
                    <span className="sbar__bar" aria-hidden="true">
                      <span
                        className="sbar__bar-fill"
                        data-tone={meterTone(windows[0].percentUsed)}
                        style={{ width: `${meterWidth(windows[0].percentUsed)}%` }}
                      />
                    </span>
                    {windows.map((window, index) => (
                      <Fragment key={window.key}>
                        {index > 0 ? (
                          <span className="sbar__dot" aria-hidden="true">
                            ·
                          </span>
                        ) : null}
                        <span className="sbar__meter-text">
                          {`${window.percentUsed.toFixed(0)}% used${
                            window.named
                              ? ` ${window.label}`
                              : window.resetsIn
                                ? ` ${window.resetsIn}`
                                : ""
                          }`}
                        </span>
                      </Fragment>
                    ))}
                  </>
                )}
              </span>
              );
            })
          )}
        </button>

        <button
          type="button"
          className="sbar__refresh"
          onClick={refresh}
          title="Re-read provider usage"
          aria-label="Re-read provider usage"
        >
          <RefreshIcon size={11} />
        </button>

        {usageOpen ? (
          <UsagePopover
            providers={providers}
            readings={readings}
            pending={usagePending}
            onRefresh={refresh}
            onManageAgents={() => {
              setUsageOpen(false);
              onOpenSettings();
            }}
          />
        ) : null}
      </div>

      {/* Undo lives centre-stage for its five seconds, then goes. */}
      {undoAt !== null && onUndoKillAll !== null ? (
        <div className="sbar__undo" role="status">
          <span>Terminals stopped.</span>
          <button
            type="button"
            className="sbar__undo-btn"
            onClick={() => {
              onUndoKillAll();
              setUndoAt(null);
            }}
          >
            Undo
          </button>
        </div>
      ) : null}

      {killError !== null ? (
        <p className="sbar__error" role="alert">
          {killError}
        </p>
      ) : null}

      {/* --- resources --- */}
      <div className="sbar__res" ref={popover}>
        <button
          type="button"
          className="sbar__res-btn"
          onClick={() => setOpen((current) => !current)}
          aria-expanded={open}
          title="Terminal resources"
        >
          <span className="sbar__res-item">
            {formatBytes(report?.totalMemoryBytes ?? 0)}
          </span>
          <span className="sbar__res-item">
            <TerminalIcon size={11} />
            {terminalCount}
          </span>
          <span className="sbar__res-item">
            <TaskIcon size={11} />
            {activeTasks}
          </span>
        </button>

        {open ? (
          <div className="sbar__pop" role="dialog" aria-label="Terminal resources">
            <header className="sbar__pop-head">
              <ChipIcon size={13} />
              <span>{(report?.totalCpuPercent ?? 0).toFixed(1)}% CPU</span>
              <span className="sbar__pop-spacer" />
              <span>{formatBytes(report?.totalMemoryBytes ?? 0)}</span>
            </header>

            {live.length === 0 ? (
              <p className="sbar__pop-empty">No terminals are running.</p>
            ) : (
              <ul className="sbar__pop-list">
                {live.map((sample) => {
                  const session = byId.get(sample.sessionId);
                  return (
                    <li className="sbar__pop-row" key={sample.sessionId}>
                      <span className="sbar__pop-glyph" aria-hidden="true">
                        <AgentIcon
                          iconKey={session?.runtimeId ?? "terminal"}
                          size={13}
                          colored
                        />
                      </span>
                      <span className="sbar__pop-name">
                        {session?.runtimeName ?? "Terminal"}
                      </span>
                      <span className="sbar__pop-num">
                        {sample.cpuPercent.toFixed(1)}%
                      </span>
                      <span className="sbar__pop-num">
                        {formatBytes(sample.memoryBytes)}
                      </span>
                      <button
                        type="button"
                        className="sbar__pop-kill"
                        onClick={() => onKillSession(sample.sessionId)}
                        title="Stop this terminal"
                        aria-label={`Stop ${session?.runtimeName ?? "terminal"}`}
                      >
                        ✕
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}

            <button
              type="button"
              className="sbar__pop-killall"
              onClick={() => void killAll()}
              disabled={live.length === 0}
            >
              Kill All Terminals
            </button>
          </div>
        ) : null}
      </div>
    </footer>
  );
}
