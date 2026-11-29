import { useEffect, useMemo, useState, type CSSProperties } from "react";
import "./ProofCheckFindings.css";
import { ProofCheckSetup } from "../components/check/ProofCheckSetup";
import { ProofCheckZeroState } from "../components/check/ProofCheckZeroState";
import { AgentIcon } from "../components/AgentIcon";
import {
  AlertIcon,
  BeakerIcon,
  ChevronIcon,
  ChevronLeftIcon,
  ClipboardIcon,
  CloseIcon,
  EyeIcon,
  FolderIcon,
  RefreshIcon,
  ShieldCheckIcon,
  SparkIcon,
  StopIcon,
  SwarmIcon,
  TrashIcon,
} from "../components/Icons";
import {
  confirmProofCheckWorkspaceRemoval,
  errorMessage,
} from "../lib/api";
import { formatDuration, relativeAge } from "../workspace/evidence";
import {
  SCAN_MODES,
  bugFindings,
  categoryLabel,
  compareScans,
  completionStatusPresentation,
  coveragePct,
  findingAccuracyNote,
  findingCounts,
  findingDisplayTitle,
  findingNeedsReview,
  findingNextAction,
  findingPlainEnglish,
  findingStatusLabel,
  fixHandoffProjectId,
  hypothesisStatusLabel,
  investigationCoveragePct,
  investigationPhaseLabel,
  isRunningWorkspace,
  isScanLive,
  liveScan,
  previousCompleted,
  projectTypeLabel,
  reportableLaunchScore,
  reportSummary,
  scanStatusPresentation,
  scanVerdictPresentation,
  scoreCategoryLabel,
  securityFindings,
  severityCounts,
  severityPresentation,
  stageStateLabel,
  stopReasonLabel,
  surfaceKindLabel,
  surfaceStatusLabel,
  swarmMission,
  triageLabel,
} from "../workspace/proofcheck2";
import { launchable } from "../workspace/agents";
import type { ProofCheckWorkspacesApi } from "../workspace/useProofCheckWorkspaces";
import type {
  ProjectRecord,
  ProjectScan,
  ProofCheckWorkspace,
  RuntimeDetection,
  ScanCategory,
  ScanFinding,
  ScanMode,
  ScanProjectProfile,
  ScanRuntimeTarget,
  ScanSeverity,
  ScanTriage,
} from "../types";

interface ProofCheckProps {
  projects: ProjectRecord[];
  /** The lifted workspace store — the sidebar lists the same records. */
  api: ProofCheckWorkspacesApi;
  /** The workspace whose detail is on screen, if any. */
  selectedId: string | null;
  onSelect: (id: string) => void;
  /** True while the new-workspace setup is open. */
  composing: boolean;
  onComposingChange: (composing: boolean) => void;
  /** Hands selected findings to the ProofSwarm flow as a structured mission. */
  onFixWithSwarm: (projectId: string, mission: string) => void;
  /** Starts a user-selected coding agent in a new Code workspace. */
  runtimes: RuntimeDetection[] | null;
  onOpenAgentSettings: () => void;
  onFixFinding: (
    projectDirectory: string,
    finding: ScanFinding,
    runtimeId: string,
  ) => Promise<void>;
}

/**
 * Seconds for the timestamps `relativeAge` and `formatDuration` count in.
 *
 * `relativeAge` takes *milliseconds* for "now" and *seconds* for the moment
 * being aged, so only the second argument is wrapped. Wrapping both silently
 * pins every timestamp to "just now".
 */
const seconds = (ms: number) => Math.floor(ms / 1000);

function modeLabel(mode: ScanMode): string {
  return SCAN_MODES.find((option) => option.id === mode)?.title ?? mode;
}

/**
 * Names the agent CLI the scan's agent stages ran under. Claude Code is the
 * default; when it was unavailable and FlagForge AI fell back to another
 * authorized CLI the label says so. No runtime at all is reported honestly.
 */
function agentLabel(scan: ProjectScan): string {
  const runtime = scan.agentRuntime;
  if (runtime === null) return "None available";
  if (runtime.fallback) return `${runtime.displayName} (fallback)`;
  return runtime.displayName;
}

/**
 * The quiet facts a header chip row can state about a directory: what kind of
 * project it is, the frameworks that were detected, and the surfaces a check
 * will look at. Capped so a monorepo cannot turn it into a wall.
 */
function workspaceChips(profile: ScanProjectProfile): string[] {
  const chips = [projectTypeLabel(profile.type)];
  for (const framework of profile.frameworks) {
    if (chips.length >= 5 || chips.includes(framework)) continue;
    chips.push(framework);
  }
  const flags: ReadonlyArray<readonly [boolean, string]> = [
    [profile.hasFrontend, "Frontend"],
    [profile.hasBackend, "Backend"],
    [profile.hasDatabase, "Database"],
    [profile.hasApi, "API"],
    [profile.hasAuthentication, "Auth"],
    [profile.isGitRepo, "Git repo"],
  ];
  for (const [on, label] of flags) {
    if (chips.length >= 5) break;
    if (on && !chips.includes(label)) chips.push(label);
  }
  return chips;
}

/** Two letters that stand in for the directory: the first letters of the
 * first two name parts, or the first two letters of a single-part name.
 * Rendered in the masthead tile and echoed, ghosted, in the launch panel. */
function workspaceMonogram(name: string): string {
  const parts = name.split(/[^A-Za-z0-9]+/).filter(Boolean);
  const letters =
    parts.length > 1
      ? `${parts[0][0]}${parts[1][0]}`
      : (parts[0] ?? "?").slice(0, 2);
  return letters.toUpperCase();
}

/**
 * The directory path with its separators dimmed to marks. The path is data
 * so it stays monospace; the slashes are structure, not content, and greying
 * them keeps a long path readable at caption size.
 */
function DirPath({ path }: { path: string }) {
  const segments = path.split("/").filter(Boolean);
  if (segments.length === 0) {
    return <p className="pcheck__subtitle">{path}</p>;
  }
  return (
    <p className="pcheck__subtitle pcheck2__path" title={path}>
      <span className="pcheck2__path-sep" aria-hidden="true">
        /
      </span>
      {segments.map((segment, index) => (
        <span key={index}>
          <span className="pcheck2__path-segment">{segment}</span>
          {index < segments.length - 1 ? (
            <span className="pcheck2__path-sep" aria-hidden="true">
              /
            </span>
          ) : null}
        </span>
      ))}
    </p>
  );
}

/**
 * Counts up once when the launch score first appears.
 *
 * The effect depends on the score alone. Depending on the value it sets makes
 * every frame re-run the effect, and the cleanup then cancels the frame it
 * just scheduled: the count stops on its first tick and the report shows 0.
 */
function ScoreFigure({ score }: { score: number }) {
  const reducedMotion = () =>
    window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const [shown, setShown] = useState(() => (reducedMotion() ? score : 0));
  useEffect(() => {
    if (reducedMotion()) {
      setShown(score);
      return;
    }
    const start = performance.now();
    const duration = 600;
    let frame = requestAnimationFrame(function tick(now: number) {
      const progress = Math.min(1, (now - start) / duration);
      const eased = 1 - (1 - progress) * (1 - progress);
      setShown(Math.round(score * eased));
      if (progress < 1) frame = requestAnimationFrame(tick);
    });
    // A backgrounded or throttled tab never runs an animation frame, and a
    // score stuck on 0 is the worst kind of wrong number. The real value lands
    // regardless of whether it counted.
    const settle = window.setTimeout(() => setShown(score), duration + 80);
    return () => {
      cancelAnimationFrame(frame);
      window.clearTimeout(settle);
    };
  }, [score]);
  return <span className="pcheck__score-figure">{shown}</span>;
}

function StatusPill({ scan }: { scan: ProjectScan }) {
  const shown = scanStatusPresentation(scan);
  return (
    <span className="pcheck__status" data-tone={shown.tone}>
      <span className="pcheck__status-dot" aria-hidden="true" />
      {shown.label}
    </span>
  );
}

export function ProofCheck({
  projects,
  api,
  selectedId,
  onSelect,
  composing,
  onComposingChange,
  onFixWithSwarm,
  runtimes,
  onOpenAgentSettings,
  onFixFinding,
}: ProofCheckProps) {
  // Selection and the setup flow live at the app level, so the sidebar —
  // which lists the same workspaces — can drive both. This page is the
  // detail side of that pair.
  const workspaces = api.workspaces ?? [];
  const selected = workspaces.find((ws) => ws.id === selectedId) ?? null;

  // Land on something: a workspace with a running scan, else the first.
  useEffect(() => {
    if (composing || selectedId !== null || workspaces.length === 0) return;
    const running = workspaces.find(isRunningWorkspace);
    onSelect((running ?? workspaces[0]).id);
  }, [composing, selectedId, workspaces, onSelect]);

  const startNew = () => {
    onComposingChange(true);
    onSelect("");
  };

  return (
    <div className="pcheck">
      <section className="pcheck__main">
        {api.error !== null ? (
          <p className="alert" role="alert">
            <span className="alert__icon">
              <AlertIcon size={14} />
            </span>
            {api.error}
            <button
              type="button"
              className="pcheck__dismiss"
              aria-label="Dismiss error"
              onClick={api.clearError}
            >
              <CloseIcon size={12} />
            </button>
          </p>
        ) : null}

        {composing ? (
          <ProofCheckSetup
            projects={projects}
            api={api}
            onCancel={() => onComposingChange(false)}
            onCreated={(ws) => {
              onComposingChange(false);
              onSelect(ws.id);
            }}
          />
        ) : selected !== null ? (
          <WorkspaceDetail
            // Keyed by workspace, so switching remounts scan selection and any
            // ticked finding boxes — those must never cross workspaces.
            key={selected.id}
            workspace={selected}
            projects={projects}
            api={api}
            onFixWithSwarm={onFixWithSwarm}
            runtimes={runtimes}
            onOpenAgentSettings={onOpenAgentSettings}
            onFixFinding={onFixFinding}
            onDeleted={() => onSelect("")}
          />
        ) : (
          <ProofCheckZeroState onCreateWorkspace={startNew} />
        )}
      </section>
    </div>
  );
}

/* --- one workspace: its home, or a scan it holds --- */

function WorkspaceDetail({
  workspace,
  projects,
  api,
  onFixWithSwarm,
  runtimes,
  onOpenAgentSettings,
  onFixFinding,
  onDeleted,
}: {
  workspace: ProofCheckWorkspace;
  projects: ProjectRecord[];
  api: ProofCheckWorkspacesApi;
  onFixWithSwarm: (projectId: string, mission: string) => void;
  runtimes: RuntimeDetection[] | null;
  onOpenAgentSettings: () => void;
  onFixFinding: (
    projectDirectory: string,
    finding: ScanFinding,
    runtimeId: string,
  ) => Promise<void>;
  onDeleted: () => void;
}) {
  const live = liveScan(workspace);
  const liveId = live?.id ?? null;
  const [selectedScanId, setSelectedScanId] = useState<string | null>(null);
  const [picking, setPicking] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  // A live scan is auto-opened once when it first appears; a manual "back"
  // then stays on the history rather than snapping to the running scan.
  const [followed, setFollowed] = useState<ReadonlySet<string>>(new Set());

  useEffect(() => {
    if (liveId === null || selectedScanId !== null || followed.has(liveId)) {
      return;
    }
    setSelectedScanId(liveId);
    setFollowed((prev) => new Set(prev).add(liveId));
  }, [liveId, selectedScanId, followed]);

  const selectedScan =
    workspace.scans.find((scan) => scan.id === selectedScanId) ?? null;

  const startScan = async (
    mode: ScanMode,
    allowProjectCommands: boolean,
    runtimeTarget: ScanRuntimeTarget | null,
  ) => {
    const scan = await api.startScan(
      workspace.id,
      mode,
      allowProjectCommands,
      runtimeTarget,
    );
    if (scan === null) return;
    setPicking(false);
    setSelectedScanId(scan.id);
    setFollowed((prev) => new Set(prev).add(scan.id));
  };

  const remove = async () => {
    const confirmed = await confirmProofCheckWorkspaceRemoval(workspace.name);
    if (!confirmed) return;
    const removed = await api.remove(workspace.id);
    if (removed) onDeleted();
  };

  const recheckDirectory = async () => {
    if (refreshing) return;
    setRefreshing(true);
    try {
      await api.refreshWorkspace(workspace.id);
    } finally {
      setRefreshing(false);
    }
  };

  return (
    <div className="pcheck__run">
      <header className="pcheck__head">
        <div className="pcheck2__head-identity">
          <span className="pcheck2__monogram" aria-hidden="true">
            {workspaceMonogram(workspace.name)}
          </span>
          <div className="pcheck2__head-text">
            <p className="pcheck2__kicker">ProofCheck · Workspace</p>
            <h2 className="pcheck__title">{workspace.name}</h2>
            <DirPath path={workspace.projectDir} />
            <div className="pcheck2__chips">
              {workspaceChips(workspace.profile).map((chip) => (
                <span key={chip} className="pcheck2__chip">
                  {chip}
                </span>
              ))}
            </div>
          </div>
        </div>
        <div className="pcheck__head-actions">
          <button
            type="button"
            className="pane-btn pcheck2__refresh-btn"
            aria-busy={refreshing}
            disabled={refreshing}
            title="Re-scan the directory and refresh its project profile."
            onClick={() => void recheckDirectory()}
          >
            <RefreshIcon size={15} />
            {refreshing ? "Checking directory…" : "Re-check directory"}
          </button>
          <button
            type="button"
            className="pane-btn"
            aria-label="Delete workspace"
            onClick={() => void remove()}
          >
            <TrashIcon size={12} />
          </button>
        </div>
      </header>

      {!workspace.folderAccessible ? (
        <p className="alert" role="alert">
          <span className="alert__icon">
            <AlertIcon size={14} />
          </span>
          The project directory can’t be reached — it may have been moved,
          renamed, or unmounted. Use “Re-check directory” once it is back.
        </p>
      ) : null}

      {selectedScan !== null ? (
        <ScanView
          key={selectedScan.id}
          workspace={workspace}
          scan={selectedScan}
          projects={projects}
          api={api}
          onFixWithSwarm={onFixWithSwarm}
          runtimes={runtimes}
          onOpenAgentSettings={onOpenAgentSettings}
          onFixFinding={onFixFinding}
          onBack={() => setSelectedScanId(null)}
        />
      ) : (
        <>
          <section className="pcheck2__launch" aria-label="Run a check">
            {/* The blueprint grid and giant ghost monogram live behind the
                copy in their own layer, so neither touches the text above. */}
            <div className="pcheck2__launch-deco" aria-hidden="true" />
            <span className="pcheck2__launch-ghost" aria-hidden="true">
              {workspaceMonogram(workspace.name)}
            </span>
            <div className="pcheck2__launch-main">
              <div className="pcheck2__launch-copy">
                <p className="pcheck2__kicker">
                  {live !== null ? "Check in progress" : "Readiness pass"}
                </p>
                <h3 className="pcheck2__launch-title">
                  {live !== null
                    ? `Scan #${live.number} is running`
                    : "Check for launch"}
                </h3>
                <p className="pcheck__hint">
                  A launch-readiness and security pass over this directory, run
                  by your own agent CLI.
                </p>
              </div>
              {live !== null ? (
                <button
                  type="button"
                  className="btn btn--primary pcheck2__launch-btn"
                  onClick={() => setSelectedScanId(live.id)}
                >
                  View running scan
                  <span className="pcheck2__launch-arrow" aria-hidden="true">
                    <ChevronIcon size={12} />
                  </span>
                </button>
              ) : (
                <button
                  type="button"
                  className="btn btn--primary pcheck2__launch-btn"
                  onClick={() => setPicking(true)}
                >
                  <BeakerIcon size={14} />
                  Check for launch
                  <span className="pcheck2__launch-arrow" aria-hidden="true">
                    <ChevronIcon size={12} />
                  </span>
                </button>
              )}
            </div>
            <ul className="pcheck2__assure" aria-label="How a check runs">
              <li data-tone="ok">
                <ShieldCheckIcon size={13} />
                Read-only — nothing here is ever modified
              </li>
              <li>
                <BeakerIcon size={13} />
                Run by your own agent CLI
              </li>
              <li>
                <EyeIcon size={13} />
                Every finding links to its evidence
              </li>
            </ul>
          </section>

          {picking && live === null ? (
            <ModePicker
              onStart={startScan}
              onCancel={() => setPicking(false)}
            />
          ) : null}

          {workspace.scans.length === 0 ? (
            <ReportIntro />
          ) : (
            <ScanHistory workspace={workspace} onOpen={setSelectedScanId} />
          )}
        </>
      )}
    </div>
  );
}

/* --- what a check reports, before the first scan exists --- */

/**
 * The three things a completed check hands back. This replaces an empty-state
 * box: rather than describing emptiness, it teaches what the report will
 * contain, so the first scan lands somewhere already oriented.
 */
function ReportIntro() {
  return (
    <section className="pcheck2__intro" aria-label="What a check reports">
      <div className="pcheck2__intro-cell">
        <span className="pcheck2__intro-icon pcheck2__intro-icon--score">
          <SparkIcon size={18} />
        </span>
        <span className="pcheck2__intro-label">Launch score</span>
        <span className="pcheck2__intro-text">
          A weighted 0–100 readiness read across build, tests, dependencies,
          and config.
        </span>
      </div>
      <div className="pcheck2__intro-cell">
        <span className="pcheck2__intro-icon pcheck2__intro-icon--security">
          <ShieldCheckIcon size={18} />
        </span>
        <span className="pcheck2__intro-label">Security findings</span>
        <span className="pcheck2__intro-text">
          Evidence-backed issues you can triage, or hand to ProofSwarm to fix.
        </span>
      </div>
      <div className="pcheck2__intro-cell">
        <span className="pcheck2__intro-icon pcheck2__intro-icon--coverage">
          <EyeIcon size={18} />
        </span>
        <span className="pcheck2__intro-label">Coverage map</span>
        <span className="pcheck2__intro-text">
          What was discovered versus what was inspected — stated honestly.
        </span>
      </div>
    </section>
  );
}

/* --- the mode picker --- */

function ModePicker({
  onStart,
  onCancel,
}: {
  onStart: (
    mode: ScanMode,
    allowProjectCommands: boolean,
    runtimeTarget: ScanRuntimeTarget | null,
  ) => Promise<void>;
  onCancel: () => void;
}) {
  const [mode, setMode] = useState<ScanMode>("full");
  const [allowProjectCommands, setAllowProjectCommands] = useState(false);
  const [authorizeRuntime, setAuthorizeRuntime] = useState(false);
  const [runtimePort, setRuntimePort] = useState("");
  const [starting, setStarting] = useState(false);

  const start = async () => {
    if (starting) return;
    setStarting(true);
    try {
      const port = Number.parseInt(runtimePort, 10);
      const runtimeTarget =
        authorizeRuntime && Number.isInteger(port) && port > 0 && port <= 65535
          ? { scheme: "http", host: "127.0.0.1", port }
          : null;
      await onStart(mode, allowProjectCommands, runtimeTarget);
    } finally {
      setStarting(false);
    }
  };

  const chosen = SCAN_MODES.find((option) => option.id === mode);

  return (
    <section className="pcheck2__picker" aria-label="Choose scan depth">
      <div className="pcheck__presets" role="radiogroup" aria-label="Scan mode">
        {SCAN_MODES.map((option) => (
          <button
            key={option.id}
            type="button"
            role="radio"
            aria-checked={mode === option.id}
            className="pcheck__preset"
            data-selected={mode === option.id}
            onClick={() => setMode(option.id)}
          >
            <span className="pcheck2__mode-head">
              <span className="pcheck__preset-title">{option.title}</span>
              {option.recommended ? (
                <span className="pcheck2__badge">Recommended</span>
              ) : null}
            </span>
            <span className="pcheck__preset-text">{option.description}</span>
            <span className="pcheck__preset-meta">{option.agents}</span>
          </button>
        ))}
      </div>
      <label className="pcheck2__execution-choice">
        <input type="checkbox" checked={allowProjectCommands} onChange={(event) => setAllowProjectCommands(event.target.checked)} />
        <span>Run this project's build and tests<br /><small>Runs code from this folder with your account's permissions and may create or change files. Leave off for source and dependency review only.</small></span>
      </label>
      <label className="pcheck2__execution-choice">
        <input
          type="checkbox"
          checked={authorizeRuntime}
          onChange={(event) => setAuthorizeRuntime(event.target.checked)}
        />
        <span>
          Authorize local runtime testing
          <br />
          <small>
            ProofCheck will send harmless requests only to 127.0.0.1 on the
            port you provide. It will not start a server or execute project
            commands automatically.
          </small>
        </span>
      </label>
      {authorizeRuntime ? (
        <label className="pcheck2__execution-choice">
          <span>Local port</span>
          <input
            type="number"
            min={1}
            max={65535}
            inputMode="numeric"
            placeholder="3000"
            value={runtimePort}
            onChange={(event) => setRuntimePort(event.target.value)}
            aria-label="Authorized local runtime port"
          />
        </label>
      ) : null}
      <div className="pcheck__cta">
        <button
          type="button"
          className="btn btn--primary"
          disabled={starting}
          onClick={() => void start()}
        >
          {starting ? "Starting…" : `Start ${chosen?.title ?? "check"}`}
        </button>
        <button type="button" className="btn btn--ghost" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </section>
  );
}

/* --- scan history --- */

function ScanHistory({
  workspace,
  onOpen,
}: {
  workspace: ProofCheckWorkspace;
  onOpen: (scanId: string) => void;
}) {
  // With no scans the intro trio above answers instead; an empty list
  // heading would only describe the absence.
  if (workspace.scans.length === 0) return null;
  // Rows claim their own order visually (the "Latest" tag and the stagger
  // index), so the count and the most recent run are stated once, up in the
  // heading row, rather than repeated on every row.
  const latestAt = workspace.scans.reduce(
    (latest, scan) => Math.max(latest, scan.startedAt),
    0,
  );
  return (
    <section className="pcheck2__history" aria-label="Scan history">
      <div className="pcheck2__history-head">
        <h3 className="pcheck__section-title">Scan history</h3>
        <p className="pcheck2__history-meta">
          {workspace.scans.length}{" "}
          {workspace.scans.length === 1 ? "run" : "runs"}
          {latestAt > 0
            ? ` · latest ${relativeAge(Date.now(), seconds(latestAt))}`
            : ""}
        </p>
      </div>
      <ul className="pcheck2__scans">
        {workspace.scans.map((scan, index) => {
          const score = reportableLaunchScore(scan);
          return (
            <li key={scan.id} style={{ "--i": index } as CSSProperties}>
              <button
                type="button"
                className="pcheck2__scan-row"
                onClick={() => onOpen(scan.id)}
              >
                <span className="pcheck2__scan-name">
                  Scan #{scan.number}
                  {isScanLive(scan) ? (
                    <span className="pcheck__row-live" aria-hidden="true" />
                  ) : index === 0 ? (
                    <span className="pcheck2__latest">Latest</span>
                  ) : null}
                </span>
                <span className="pcheck2__scan-mode">{modeLabel(scan.mode)}</span>
                <StatusPill scan={scan} />
                <span className="pcheck2__scan-meta">
                  {score !== null ? (
                    <span className="pcheck2__scan-score" title="Launch score">
                      {score}
                      <em>/100</em>
                    </span>
                  ) : null}
                  {relativeAge(Date.now(), seconds(scan.startedAt))}
                </span>
                <ChevronIcon size={12} />
              </button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/* --- one scan: live, report, or a stopped run --- */

function ScanView({
  workspace,
  scan,
  projects,
  api,
  onFixWithSwarm,
  runtimes,
  onOpenAgentSettings,
  onFixFinding,
  onBack,
}: {
  workspace: ProofCheckWorkspace;
  scan: ProjectScan;
  projects: ProjectRecord[];
  api: ProofCheckWorkspacesApi;
  onFixWithSwarm: (projectId: string, mission: string) => void;
  runtimes: RuntimeDetection[] | null;
  onOpenAgentSettings: () => void;
  onFixFinding: (
    projectDirectory: string,
    finding: ScanFinding,
    runtimeId: string,
  ) => Promise<void>;
  onBack: () => void;
}) {
  const live = isScanLive(scan);
  const [cancelRequested, setCancelRequested] = useState(false);

  useEffect(() => {
    if (!live) setCancelRequested(false);
  }, [live]);

  const requestCancel = async () => {
    if (cancelRequested || !live) return;
    setCancelRequested(true);
    const accepted = await api.cancelScan(scan.id);
    if (!accepted) setCancelRequested(false);
  };

  return (
    <div className="pcheck2__scan">
      <div className="pcheck2__scan-head">
        <button type="button" className="pcheck2__back" onClick={onBack}>
          <ChevronLeftIcon size={12} />
          All scans
        </button>
        <h3 className="pcheck2__scan-title">
          Scan #{scan.number} · {modeLabel(scan.mode)}
        </h3>
        <StatusPill scan={scan} />
        {live ? (
          <div className="pcheck2__scan-actions">
            <button
              type="button"
              className="pane-btn pcheck2__cancel-btn"
              data-pending={cancelRequested}
              aria-busy={cancelRequested}
              aria-label={cancelRequested ? "Stopping scan" : "Cancel scan"}
              title="Stop the current check. Findings collected so far are preserved."
              disabled={cancelRequested}
              onClick={() => void requestCancel()}
            >
              <StopIcon size={15} />
              {cancelRequested ? "Stopping scan…" : "Cancel scan"}
            </button>
            <span
              className="pcheck2__cancel-feedback"
              data-pending={cancelRequested}
              role="status"
            >
              {cancelRequested
                ? "Stop requested — finishing the current step."
                : "Stops this check and keeps findings collected so far."}
            </span>
          </div>
        ) : null}
      </div>

      <span className="pcheck2__sr" role="status" aria-live="polite">
        {scanStatusPresentation(scan).label}
      </span>

      {scan.status === "failed" ? (
        <p className="alert" role="alert">
          <span className="alert__icon">
            <AlertIcon size={14} />
          </span>
          {scan.failureReason ?? "The scan failed before it could finish."}
        </p>
      ) : null}

      {live ? (
        <ScanProgress scan={scan} live />
      ) : scan.status === "complete" ? (
        <ScanReport
          workspace={workspace}
          scan={scan}
          projects={projects}
          api={api}
          onFixWithSwarm={onFixWithSwarm}
          runtimes={runtimes}
          onOpenAgentSettings={onOpenAgentSettings}
          onFixFinding={onFixFinding}
        />
      ) : (
        <>
          <ScanProgress scan={scan} live={false} />
          {scan.findings.length > 0 ? (
            <FindingsPanel
              workspace={workspace}
              scan={scan}
              projects={projects}
              api={api}
              onFixWithSwarm={onFixWithSwarm}
              runtimes={runtimes}
              onOpenAgentSettings={onOpenAgentSettings}
              onFixFinding={onFixFinding}
            />
          ) : null}
        </>
      )}
    </div>
  );
}

/* --- the alive progress view, shared by live and stopped scans --- */

function ScanProgress({
  scan,
  live,
}: {
  scan: ProjectScan;
  live: boolean;
}) {
  const counts = severityCounts(scan.findings);
  const issues =
    counts.critical + counts.high + counts.medium + counts.low + counts.info;
  return (
    <div className="pcheck__live">
      <div className="pcheck__live-score" aria-live="polite">
        <p>
          {live
            ? "Scoring after the check completes."
            : scan.status === "cancelled"
              ? "Cancelled. Findings collected before the stop are preserved below."
              : "The scan ended before it finished."}
        </p>
        <dl className="pcheck__facts">
          <div>
            <dt>Source files inventoried</dt>
            <dd>{scan.filesAnalyzed > 5_000 ? `At least ${scan.filesAnalyzed}` : scan.filesAnalyzed}</dd>
          </div>
          <div>
            <dt>Static source files inspected</dt>
            <dd>{scan.coverage.find((row) => row.label === "Static source checks")?.inspected ?? "Not run"}</dd>
          </div>
          <div>
            <dt>Dependencies checked</dt>
            <dd>{scan.dependenciesChecked}</dd>
          </div>
          <div>
            <dt>Findings so far</dt>
            <dd>{scan.findings.length}</dd>
          </div>
        </dl>
      </div>

      <div className="pcheck__columns">
        <section aria-label="Scan stages">
          <h3 className="pcheck__section-title">Stages</h3>
          <ul className="pcheck2__stages">
            {scan.stages.map((stage) => (
              <li
                key={stage.id}
                className="pcheck2__stage"
                data-state={stage.state}
              >
                <span
                  className="pcheck2__stage-glyph"
                  data-state={stage.state}
                  aria-hidden="true"
                />
                <span className="pcheck2__stage-label">{stage.label}</span>
                <span className="pcheck2__stage-state">
                  {stageStateLabel(stage.state)}
                  {stage.findings > 0 ? ` · ${stage.findings}` : ""}
                </span>
                {stage.state !== "complete" && stage.activity.length > 0 ? (
                  <span className="pcheck2__stage-activity">
                    {stage.activity}
                  </span>
                ) : null}
              </li>
            ))}
          </ul>
        </section>

        <section aria-label="Scan timeline">
          <h3 className="pcheck__section-title">Timeline</h3>
          <ol className="pcheck__timeline">
            {scan.timeline.map((event, index) => (
              <li key={`${event.at}-${index}`} data-kind={event.kind}>
                <span className="pcheck__timeline-msg">{event.message}</span>
                <span className="pcheck__timeline-age">
                  {relativeAge(Date.now(), seconds(event.at))}
                </span>
              </li>
            ))}
          </ol>
        </section>
      </div>

      {live ? (
        <p className="pcheck__hint" role="status">
          {issues > 0
            ? `${issues} issue${issues === 1 ? "" : "s"} so far.`
            : "No risk-weighted issues so far — the check continues."}
        </p>
      ) : null}
    </div>
  );
}

/* --- the report --- */

type ReportTab = "findings" | "security" | "coverage" | "investigation" | "details";

const REPORT_TABS: Array<{ id: ReportTab; label: string }> = [
  { id: "findings", label: "Findings" },
  { id: "security", label: "Security" },
  { id: "coverage", label: "Coverage" },
  { id: "investigation", label: "Investigation" },
  { id: "details", label: "Details" },
];

function ScanReport({
  workspace,
  scan,
  projects,
  api,
  onFixWithSwarm,
  runtimes,
  onOpenAgentSettings,
  onFixFinding,
}: {
  workspace: ProofCheckWorkspace;
  scan: ProjectScan;
  projects: ProjectRecord[];
  api: ProofCheckWorkspacesApi;
  onFixWithSwarm: (projectId: string, mission: string) => void;
  runtimes: RuntimeDetection[] | null;
  onOpenAgentSettings: () => void;
  onFixFinding: (
    projectDirectory: string,
    finding: ScanFinding,
    runtimeId: string,
  ) => Promise<void>;
}) {
  const [tab, setTab] = useState<ReportTab>("findings");
  const [whyOpen, setWhyOpen] = useState(false);

  const breakdown = scan.breakdown;
  const launchScore = reportableLaunchScore(scan);
  const verdict = breakdown !== null ? scanVerdictPresentation(scan) : null;
  const counts = severityCounts(scan.findings);
  const comparison = useMemo(
    () => compareScans(previousCompleted(workspace, scan), scan),
    [workspace, scan],
  );
  const securityCount = securityFindings(scan.findings).length;

  return (
    <div className="pcheck__report">
      <section
        className="pcheck2__status-card"
        data-tone={completionStatusPresentation(scan).tone}
        role="status"
        aria-label="Check result"
      >
        <div className="pcheck2__status-card-top">
          <span className="pcheck2__status-eyebrow">
            {completionStatusPresentation(scan).label}
          </span>
          {verdict !== null ? (
            <span
              className="pcheck2__verdict-chip"
              data-tone={verdict.tone}
            >
              {verdict.label}
            </span>
          ) : null}
        </div>
        {reportSummary(scan) !== null ? (
          <p className="pcheck2__status-summary">{reportSummary(scan)}</p>
        ) : null}
        {scan.toolsUnavailable.length > 0 ? (
          <p className="pcheck2__status-meta">
            Missing tools: {scan.toolsUnavailable.join(", ")} — install them
            and re-check for full coverage.
          </p>
        ) : null}
      </section>

      <section
        className="pcheck__score pcheck2__scores"
        aria-label="Scores"
      >
        <div className="pcheck2__score-cell">
          <span className="pcheck2__score-caption">
            {launchScore === null ? "Launch score · unavailable" : "Launch score"}
          </span>
          <div className="pcheck__score-block">
            {launchScore !== null ? (
              <>
                <ScoreFigure score={launchScore} />
                <span className="pcheck__score-denominator">/100</span>
              </>
            ) : (
              <span className="pcheck__score-figure pcheck2__score-empty">—</span>
            )}
          </div>
        </div>
        <div className="pcheck2__score-cell">
          <span className="pcheck2__score-caption">
            {launchScore === null ? "Security · unavailable" : "Security score"}
          </span>
          <div className="pcheck__score-block">
            {launchScore !== null && breakdown?.securityScore != null ? (
              <>
                <span className="pcheck2__score-second">
                  {breakdown.securityScore}
                </span>
                <span className="pcheck__score-denominator">/100</span>
              </>
            ) : (
              <span className="pcheck2__score-second pcheck2__score-empty">—</span>
            )}
          </div>
        </div>
        <div className="pcheck2__score-cell">
          <span className="pcheck2__score-caption">Coverage</span>
          <div className="pcheck__score-block">
            <span className="pcheck2__score-second">
              {breakdown?.coveragePct ?? "—"}
            </span>
            {breakdown?.coveragePct != null ? (
              <span className="pcheck__score-denominator">%</span>
            ) : null}
          </div>
        </div>
        <div className="pcheck__score-verdict">
          {comparison !== null &&
          comparison.previousScore !== null &&
          launchScore !== null ? (
            <p className="pcheck__delta">
              {comparison.previousScore} → {launchScore} since the
              previous scan: {comparison.fixed.length} fixed,{" "}
              {comparison.newIssues.length} new,{" "}
              {comparison.regressions.length} regressed.
            </p>
          ) : null}
          {launchScore !== null ? (
            <button
              type="button"
              className="pcheck__why"
              aria-expanded={whyOpen}
              onClick={() => setWhyOpen((current) => !current)}
            >
              Why this score?
              <ChevronIcon size={11} />
            </button>
          ) : null}
        </div>
      </section>

      <p className="pcheck2__footnote">
        Scores reflect completed checks only — not a guarantee. Saved reports
        use the rules from when they ran.
      </p>

      {whyOpen && breakdown !== null && launchScore !== null ? (
        <div className="pcheck__breakdown">
          <p className="pcheck2__footnote">
            Weighted mean of evaluated categories. “Not tested” means the check
            didn’t run.
          </p>
          <div className="pcheck__categories">
            {breakdown.categories.map((category) => (
              <div
                key={category.category}
                className="pcheck__category"
                data-evaluated={category.score !== null}
              >
                <span className="pcheck__category-name">
                  {scoreCategoryLabel(category.category)}
                </span>
                <span className="pcheck__category-score">
                  {category.score ?? "not tested"}
                </span>
                <span className="pcheck__category-weight">
                  {category.weightPct}% weight
                </span>
              </div>
            ))}
          </div>
        </div>
      ) : null}

      <div
        className="pcheck__counts pcheck2__severity-row"
        aria-label="Findings by severity"
      >
        <span className="pcheck2__severity-label">Findings</span>
        <span data-tone="bad">{counts.critical} Critical</span>
        <span data-tone="bad">{counts.high} High</span>
        <span data-tone="warn">{counts.medium} Medium</span>
        <span data-tone="mute">{counts.low} Low</span>
        {counts.info > 0 ? <span data-tone="mute">{counts.info} Info</span> : null}
      </div>

      <nav
        className="pcheck2__tabs"
        role="tablist"
        aria-label="Report views"
        onKeyDown={(event) => {
          if (
            event.key !== "ArrowLeft" &&
            event.key !== "ArrowRight" &&
            event.key !== "Home" &&
            event.key !== "End"
          ) {
            return;
          }
          event.preventDefault();
          const index = REPORT_TABS.findIndex((entry) => entry.id === tab);
          const next =
            event.key === "Home"
              ? 0
              : event.key === "End"
                ? REPORT_TABS.length - 1
                : (index +
                    (event.key === "ArrowRight" ? 1 : -1) +
                    REPORT_TABS.length) %
                  REPORT_TABS.length;
          const target = REPORT_TABS[next];
          setTab(target.id);
          document.getElementById(`pcheck2-tab-${target.id}`)?.focus();
        }}
      >
        {REPORT_TABS.map((entry) => (
          <button
            key={entry.id}
            type="button"
            role="tab"
            id={`pcheck2-tab-${entry.id}`}
            aria-selected={tab === entry.id}
            tabIndex={tab === entry.id ? 0 : -1}
            data-active={tab === entry.id}
            onClick={() => setTab(entry.id)}
          >
            {entry.label}
            {entry.id === "findings" && scan.findings.length > 0 ? (
              <span className="pcheck2__tab-count">{scan.findings.length}</span>
            ) : null}
            {entry.id === "security" && securityCount > 0 ? (
              <span className="pcheck2__tab-count">{securityCount}</span>
            ) : null}
          </button>
        ))}
      </nav>

      {tab === "findings" ? (
        <FindingsPanel
          workspace={workspace}
          scan={scan}
          projects={projects}
          api={api}
          onFixWithSwarm={onFixWithSwarm}
          runtimes={runtimes}
          onOpenAgentSettings={onOpenAgentSettings}
          onFixFinding={onFixFinding}
        />
      ) : tab === "security" ? (
        <SecurityPanel scan={scan} />
      ) : tab === "coverage" ? (
        <CoveragePanel scan={scan} />
      ) : tab === "investigation" ? (
        <InvestigationPanel scan={scan} />
      ) : (
        <DetailsPanel scan={scan} />
      )}

      {scan.finalReview !== null ? (
        <section className="pcheck__review" aria-label="Final ProofCheck review">
          <h3 className="pcheck__section-title">
            <ShieldCheckIcon size={14} />
            Final ProofCheck Review
          </h3>
          <p>{scan.finalReview}</p>
        </section>
      ) : null}
    </div>
  );
}

/* --- findings tab, with triage, selection and the swarm handoff --- */

const SEVERITY_FILTERS: Array<{ label: string; value: ScanSeverity | null }> = [
  { label: "All", value: null },
  { label: "Critical", value: "critical" },
  { label: "High", value: "high" },
  { label: "Medium", value: "medium" },
  { label: "Low", value: "low" },
  { label: "Info", value: "info" },
  { label: "Unknown", value: "unknown" },
];

function FindingsPanel({
  workspace,
  scan,
  projects,
  api,
  onFixWithSwarm,
  runtimes,
  onOpenAgentSettings,
  onFixFinding,
}: {
  workspace: ProofCheckWorkspace;
  scan: ProjectScan;
  projects: ProjectRecord[];
  api: ProofCheckWorkspacesApi;
  onFixWithSwarm: (projectId: string, mission: string) => void;
  runtimes: RuntimeDetection[] | null;
  onOpenAgentSettings: () => void;
  onFixFinding: (
    projectDirectory: string,
    finding: ScanFinding,
    runtimeId: string,
  ) => Promise<void>;
}) {
  const [severity, setSeverity] = useState<ScanSeverity | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  const [checked, setChecked] = useState<ReadonlySet<string>>(new Set());

  // Bugs first, then security findings; each keeps its own order.
  const ordered = useMemo(
    () => [...bugFindings(scan.findings), ...securityFindings(scan.findings)],
    [scan.findings],
  );
  const shown =
    severity === null
      ? ordered
      : ordered.filter((finding) => finding.severity === severity);

  const projectId = fixHandoffProjectId(workspace, projects);
  const selectedFindings = shown.filter((finding) => checked.has(finding.id));
  const scored = scan.findings.filter(findingCounts);
  const reviewOnly = scan.findings.filter(findingNeedsReview).length;

  if (scan.findings.length === 0) {
    return (
      <div className="empty">
        <span className="empty__icon">
          <ShieldCheckIcon size={18} />
        </span>
        <p className="empty__title">No findings recorded</p>
        <p className="empty__description">
          Review which checks completed and what they covered before relying on
          this result. A scan cannot prove the project is bug-free.
        </p>
      </div>
    );
  }

  return (
    <section className="pcheck__findings" aria-label="Findings">
      <div className="pcheck2__findings-intro">
        <div className="pcheck2__findings-intro-copy">
          <span className="pcheck2__findings-kicker">Evidence review</span>
          <h3>Issues to review</h3>
          <p>Pattern matches, not proof of exploitability.</p>
        </div>
        <div className="pcheck2__findings-totals" aria-label="Finding totals">
          <strong>{scan.findings.length}</strong>
          <span>{scan.findings.length === 1 ? "finding" : "findings"}</span>
          {reviewOnly > 0 ? (
            <small>
              <span
                className="pcheck2__review-dot"
                aria-hidden="true"
              />
              {reviewOnly} need review
            </small>
          ) : null}
        </div>
      </div>
      <div className="pcheck__filters pcheck2__filters">
        <div
          className="pcheck__chips"
          role="group"
          aria-label="Severity filter"
        >
          {SEVERITY_FILTERS.map((option) => (
            <button
              key={option.label}
              type="button"
              className="pcheck__chip"
              data-active={severity === option.value}
              aria-pressed={severity === option.value}
              onClick={() => setSeverity(option.value)}
            >
              {option.label}
              <span className="pcheck2__chip-count" aria-hidden="true">
                {option.value === null
                  ? ordered.length
                  : ordered.filter((finding) => finding.severity === option.value).length}
              </span>
            </button>
          ))}
        </div>
        <span className="pcheck2__filter-count" role="status">
          Showing {shown.length} of {scan.findings.length}
        </span>
      </div>

      {shown.length === 0 ? (
        <p className="pcheck__hint" role="status">
          No findings match this filter. {scan.findings.length} in total.
        </p>
      ) : null}

      <ul className="pcheck__issues">
        {shown.map((finding) => (
          <FindingCard
            key={finding.id}
            finding={finding}
            workspace={workspace}
            scan={scan}
            api={api}
            runtimes={runtimes}
            onOpenAgentSettings={onOpenAgentSettings}
            onFixFinding={onFixFinding}
            open={openId === finding.id}
            onToggleOpen={() =>
              setOpenId((current) =>
                current === finding.id ? null : finding.id,
              )
            }
            selectable={projectId !== null}
            checked={checked.has(finding.id)}
            onToggleCheck={(on) =>
              setChecked((current) => {
                const next = new Set(current);
                if (on) next.add(finding.id);
                else next.delete(finding.id);
                return next;
              })
            }
          />
        ))}
      </ul>

      <div className="pcheck__fix">
        {projectId === null ? (
          <>
            <button type="button" className="pane-btn" disabled>
              <SwarmIcon size={12} />
              Fix with ProofSwarm
            </button>
            <span className="pcheck__hint">
              Open this folder as a project to enable ProofSwarm fixes.
            </span>
          </>
        ) : (
          <>
            <button
              type="button"
              className="pane-btn pane-btn--accent"
              disabled={selectedFindings.length === 0}
              onClick={() =>
                onFixWithSwarm(projectId, swarmMission(scan, selectedFindings))
              }
            >
              <SwarmIcon size={12} />
              Fix selected with ProofSwarm ({selectedFindings.length})
            </button>
            <button
              type="button"
              className="pane-btn"
              disabled={scored.length === 0}
              onClick={() =>
                onFixWithSwarm(projectId, swarmMission(scan, scored))
              }
            >
              Fix all scored ({scored.length})
            </button>
          </>
        )}
      </div>
    </section>
  );
}

const TRIAGE_OPTIONS: Array<{ label: string; value: ScanTriage }> = [
  { label: "Open", value: "open" },
  { label: "False positive", value: "falsePositive" },
  { label: "Accepted risk", value: "acceptedRisk" },
  { label: "Fixed", value: "fixed" },
];

function FindingCard({
  finding,
  workspace,
  scan,
  api,
  runtimes,
  onOpenAgentSettings,
  onFixFinding,
  open,
  onToggleOpen,
  selectable,
  checked,
  onToggleCheck,
}: {
  finding: ScanFinding;
  workspace: ProofCheckWorkspace;
  scan: ProjectScan;
  api: ProofCheckWorkspacesApi;
  runtimes: RuntimeDetection[] | null;
  onOpenAgentSettings: () => void;
  onFixFinding: (
    projectDirectory: string,
    finding: ScanFinding,
    runtimeId: string,
  ) => Promise<void>;
  open: boolean;
  onToggleOpen: () => void;
  selectable: boolean;
  checked: boolean;
  onToggleCheck: (on: boolean) => void;
}) {
  const [fixOpen, setFixOpen] = useState(false);
  const [selectedRuntimeId, setSelectedRuntimeId] = useState("");
  const [fixing, setFixing] = useState(false);
  const [fixError, setFixError] = useState<string | null>(null);
  const severity = severityPresentation(finding.severity);
  const displayTitle = findingDisplayTitle(finding);
  const availableAgents = useMemo(
    () =>
      (runtimes ?? [])
        .filter(
          (runtime) =>
            runtime.kind !== "shell" &&
            runtime.capabilities.interactivePty &&
            launchable(runtime),
        )
        .sort((left, right) => left.displayName.localeCompare(right.displayName)),
    [runtimes],
  );
  const selectedAgent = availableAgents.find(
    (runtime) => runtime.runtimeId === selectedRuntimeId,
  );
  const canFixInDirectory =
    workspace.folderAccessible && workspace.projectDir.trim().length > 0;
  const location =
    finding.file !== null
      ? `${finding.file}${finding.startLine !== null ? `:${finding.startLine}` : ""}`
      : null;
  const hasRefs =
    finding.cweId !== null ||
    finding.owaspCategory !== null ||
    finding.cveIds.length > 0;
  const domKey = `${finding.id || finding.code}-${finding.file ?? "project"}-${finding.startLine ?? "unknown"}`
    .replace(/[^a-zA-Z0-9_-]/g, "-");
  const detailId = `pcheck-finding-detail-${domKey}`;
  const toggleId = `${detailId}-toggle`;
  const accuracyNote = findingAccuracyNote(finding);

  return (
    <li className="pcheck__issue pcheck2__issue" data-open={open}>
      <div className="pcheck__issue-row">
        {selectable ? (
          <input
            type="checkbox"
            aria-label={`Select ${displayTitle}`}
            checked={checked}
            onChange={(event) => onToggleCheck(event.target.checked)}
          />
        ) : null}
        <button
          type="button"
          className="pcheck__issue-open"
          aria-expanded={open}
          aria-controls={detailId}
          id={toggleId}
          onClick={onToggleOpen}
        >
          <span
            className="pcheck__status pcheck__status--flat"
            data-tone={severity.tone}
          >
            {severity.label}
          </span>
          <span className="pcheck2__row-main">
            <span className="pcheck2__row-top">
              <span className="pcheck__issue-title">{displayTitle}</span>
              {finding.knownExploited ? (
                <span className="pcheck2__kev">Known exploited</span>
              ) : null}
            </span>
            <span className="pcheck2__row-bottom">
              {location !== null ? (
                <span className="pcheck__issue-page">{location}</span>
              ) : null}
              <span
                className="pcheck2__finding-status pcheck2__row-status"
                title="Evidence classification, not a measured probability"
              >
                <span
                  className="pcheck2__status-dot"
                  data-tone={severity.tone}
                  aria-hidden="true"
                />
                {findingStatusLabel(finding.status)}
              </span>
            </span>
          </span>
          <span className="pcheck2__row-toggle" aria-hidden="true">
            <ChevronIcon size={14} />
          </span>
        </button>
      </div>
      {open ? (
        <div
          id={detailId}
          className="pcheck__issue-body pcheck2__detail"
          role="region"
          aria-labelledby={toggleId}
        >
          <div
            className="pcheck2__finding-summary pcheck2__overview"
            aria-label="Finding overview"
          >
            <div className="pcheck2__finding-summary-cell" data-tone={severity.tone}>
              <span>
                <ShieldCheckIcon size={14} /> Risk
              </span>
              <strong>{severity.label}</strong>
            </div>
            <div className="pcheck2__finding-summary-cell">
              <span>
                <EyeIcon size={14} /> Evidence
              </span>
              <strong>{findingStatusLabel(finding.status)}</strong>
            </div>
            <div className="pcheck2__finding-summary-cell pcheck2__finding-summary-cell--location">
              <span>
                <FolderIcon size={14} /> Location
              </span>
              <code title={location ?? undefined}>
                {location ?? "No file location"}
              </code>
            </div>
            <div className="pcheck2__finding-summary-cell">
              <span>
                <ClipboardIcon size={14} /> Category
              </span>
              <strong className="pcheck2__category-value">
                {categoryLabel(finding.category)}
              </strong>
              {finding.detectedBy.length > 0 ? (
                <small title={finding.detectedBy}>
                  via {finding.detectedBy}
                </small>
              ) : null}
            </div>
          </div>

          <div className="pcheck2__analysis">
            <section
              className="pcheck2__finding-explanation pcheck2__step"
              aria-labelledby={`${detailId}-meaning`}
            >
              <h4 id={`${detailId}-meaning`}>
                <EyeIcon size={15} />
                What this means
              </h4>
              <p>{findingPlainEnglish(finding)}</p>
            </section>

            <section
              className="pcheck2__finding-limitation pcheck2__step"
              data-tone={
                finding.status === "confirmed" || finding.status === "highConfidence"
                  ? "ok"
                  : "warn"
              }
              aria-label="Evidence limits"
            >
              <strong>
                <AlertIcon size={15} />
                {finding.status === "confirmed" || finding.status === "highConfidence"
                  ? "What the scan established"
                  : "What this doesn’t prove"}
              </strong>
              <p>{accuracyNote}</p>
            </section>
          </div>

          <details className="pcheck2__technical">
            <summary>
              <span>
                <ClipboardIcon size={15} /> Technical details
              </span>
              <ChevronIcon size={14} />
            </summary>
            <p>{finding.description}</p>
          </details>

          <section
            className="pcheck2__finding-next pcheck2__step"
            aria-labelledby={`${detailId}-next`}
          >
            <h4 id={`${detailId}-next`}>
              <ShieldCheckIcon size={15} />
              What to do next
            </h4>
            <p>{findingNextAction(finding)}</p>
            {hasRefs ? (
              <p className="pcheck2__refs" aria-label="References">
                {finding.cweId !== null ? <span>{finding.cweId}</span> : null}
                {finding.owaspCategory !== null ? (
                  <span>{finding.owaspCategory}</span>
                ) : null}
                {finding.cveIds.map((cve) => (
                  <span key={cve}>{cve}</span>
                ))}
              </p>
            ) : null}
          </section>

          {finding.affectedComponent !== null ||
          finding.fixedVersion !== null ||
          finding.dependencyScope !== null ||
          finding.advisorySource !== null ? (
            <p className="pcheck2__footnote">
              {finding.affectedComponent !== null
                ? `Affected: ${finding.affectedComponent}`
                : ""}
              {finding.fixedVersion !== null
                ? `${finding.affectedComponent !== null ? " · " : ""}Fixed in ${finding.fixedVersion}`
                : ""}
              {finding.advisorySource !== null
                ? `${finding.affectedComponent !== null || finding.fixedVersion !== null ? " · " : ""}Advisory: ${finding.advisorySource}`
                : ""}
              {finding.dependencyScope !== null
                ? `${finding.affectedComponent !== null || finding.fixedVersion !== null || finding.advisorySource !== null ? " · " : ""}Dependency scope: ${finding.dependencyScope}`
                : ""}
            </p>
          ) : null}

          {finding.verification !== null ? (
            <p className="pcheck2__footnote">
              <strong>Verification:</strong> {finding.verification.rationale}
            </p>
          ) : null}

          {finding.evidence.length > 0 ? (
            <details className="pcheck2__technical">
              <summary>
                <span>
                  <EyeIcon size={15} /> Evidence checked
                  <span className="pcheck2__evidence-count">
                    {finding.evidence.length} {finding.evidence.length === 1 ? "excerpt" : "excerpts"}
                  </span>
                </span>
                <ChevronIcon size={14} />
              </summary>
              <p className="pcheck2__evidence-note">
                Sensitive values are redacted — excerpts show why the pattern
                matched, not the secret itself.
              </p>
              {finding.evidence.map((item, index) => (
                <pre className="pcheck__evidence" key={index}>
                  <span className="pcheck__evidence-kind">
                    {item.kind} · {item.source}
                  </span>
                  {item.detail}
                </pre>
              ))}
            </details>
          ) : null}

          <div
            className="pcheck2__fix pcheck2__step"
            data-open={fixOpen}
            role="group"
            aria-label="Fix finding"
          >
            <div className="pcheck2__fix-head">
              <h4>
                <SparkIcon size={15} />
                Fix with an agent
              </h4>
              <p className="pcheck2__fix-sub">
                Opens a Code workspace in this folder with a review-first
                prompt.
              </p>
            </div>
            {!fixOpen ? (
              <div className="pcheck2__fix-cta-row">
                <button
                  type="button"
                  className="pane-btn pane-btn--accent"
                  disabled={!canFixInDirectory}
                  title={
                    canFixInDirectory
                      ? "Choose a coding agent to inspect and fix this finding."
                      : "This folder is unavailable. Re-check the ProofCheck directory before starting a fix."
                  }
                  onClick={() => {
                    setFixError(null);
                    setFixOpen(true);
                  }}
                >
                  <SparkIcon size={12} />
                  Review with an agent
                </button>
                <code className="pcheck2__fix-path pcheck2__fix-path--inline" title={workspace.projectDir}>
                  <FolderIcon size={13} />
                  {workspace.projectDir.split("/").slice(-2).join("/")}
                </code>
              </div>
            ) : (
              <>
                <p className="pcheck2__fix-note">
                  The agent inspects surrounding code first and leaves false
                  alarms unchanged. You approve any permission requests.
                </p>
                {runtimes === null ? (
                  <p className="pcheck2__agent-state" role="status">
                    Checking available coding agents…
                  </p>
                ) : availableAgents.length === 0 ? (
                  <div className="pcheck2__agent-state" role="status">
                    <span>
                      No launchable agent detected. Install one, then refresh
                      detection.
                    </span>
                    <button
                      type="button"
                      className="pane-btn"
                      onClick={onOpenAgentSettings}
                    >
                      Open agent settings
                    </button>
                  </div>
                ) : (
                  <fieldset
                    className="pcheck2__agent-picker"
                    disabled={fixing}
                    aria-describedby={`fix-agent-help-${domKey}`}
                  >
                    <legend>Choose a coding agent</legend>
                    {availableAgents.map((runtime) => (
                      <label
                        key={runtime.runtimeId}
                        className="pcheck2__agent-choice"
                        data-selected={selectedRuntimeId === runtime.runtimeId}
                      >
                        <input
                          type="radio"
                          name={`fix-agent-${domKey}`}
                          value={runtime.runtimeId}
                          checked={selectedRuntimeId === runtime.runtimeId}
                          onChange={() => {
                            setFixError(null);
                            setSelectedRuntimeId(runtime.runtimeId);
                          }}
                        />
                        <AgentIcon iconKey={runtime.iconKey} size={19} />
                        <span className="pcheck2__agent-choice-copy">
                          <strong>{runtime.displayName}</strong>
                          <small>
                            {runtime.readiness === "ready"
                              ? "Ready to launch"
                              : "Sign-in checked at start"}
                          </small>
                        </span>
                      </label>
                    ))}
                  </fieldset>
                )}
                {selectedAgent !== undefined ? (
                  <p className="pcheck2__agent-handoff">
                    Will start <strong>{selectedAgent.displayName}</strong> in
                    this folder and send the review prompt.
                  </p>
                ) : null}
                {fixError !== null ? (
                  <p className="pcheck2__fix-error" role="alert">
                    {fixError}
                  </p>
                ) : null}
                <div className="pcheck2__fix-actions">
                  <button
                    type="button"
                    className="pane-btn pane-btn--accent"
                    disabled={
                      fixing ||
                      !canFixInDirectory ||
                      selectedAgent === undefined
                    }
                    aria-busy={fixing}
                    onClick={() => {
                      if (
                        !canFixInDirectory ||
                        selectedAgent === undefined ||
                        fixing
                      ) {
                        return;
                      }
                      setFixing(true);
                      setFixError(null);
                      void onFixFinding(
                        workspace.projectDir,
                        finding,
                        selectedAgent.runtimeId,
                      )
                        .then(() => setFixOpen(false))
                        .catch((cause: unknown) =>
                          setFixError(errorMessage(cause)),
                        )
                        .finally(() => setFixing(false));
                    }}
                  >
                    <SparkIcon size={12} />
                    {fixing
                      ? "Opening Code…"
                      : selectedAgent === undefined
                        ? "Choose an agent to continue"
                        : `Start with ${selectedAgent.displayName}`}
                  </button>
                  <button
                    type="button"
                    className="pane-btn"
                    disabled={fixing}
                    onClick={() => setFixOpen(false)}
                  >
                    Cancel
                  </button>
                </div>
                <span className="pcheck2__footnote" id={`fix-agent-help-${domKey}`}>
                  Review proposed changes, then re-run ProofCheck to confirm.
                </span>
              </>
            )}
          </div>

          <div
            className="pcheck2__triage pcheck2__step"
            role="group"
            aria-label="Triage"
          >
            <span className="pcheck2__triage-label">
              Decision <span className="pcheck2__decision-current">{triageLabel(finding.triage)}</span>
            </span>
            <div className="pcheck2__triage-btns">
              {TRIAGE_OPTIONS.map((option) => (
                <button
                  key={option.value}
                  type="button"
                  className="pcheck2__triage-btn"
                  data-active={finding.triage === option.value}
                  aria-pressed={finding.triage === option.value}
                  onClick={() =>
                    void api.triage(
                      workspace.id,
                      scan.id,
                      finding.id,
                      option.value,
                    )
                  }
                >
                  {option.label}
                </button>
              ))}
            </div>
          </div>
        </div>
      ) : null}
    </li>
  );
}

/* --- security tab --- */

const SECURITY_ORDER: ScanCategory[] = [
  "dependency",
  "secret",
  "authentication",
  "authorization",
  "staticSecurity",
  "infrastructure",
  "supplyChain",
  "aiSecurity",
];

function SecurityPanel({ scan }: { scan: ProjectScan }) {
  const findings = securityFindings(scan.findings);
  const counts = severityCounts(findings);
  const scoredCount = findings.filter(findingCounts).length;
  const reviewOnlyCount = findings.filter(findingNeedsReview).length;
  const securityScore = scan.breakdown?.securityScore ?? null;

  return (
    <section className="pcheck2__security" aria-label="Security">
      <div className="pcheck2__sec-head">
        <span className="pcheck2__score-second">{securityScore ?? "—"}</span>
        {securityScore !== null && (
          <span className="pcheck__score-denominator">/100 security</span>
        )}
      </div>

      {findings.length === 0 ? (
        <>
          <p className="pcheck2__honest">
            No vulnerabilities detected within the completed analysis.
          </p>
          <p className="pcheck__hint">
            Security testing can show the presence of vulnerabilities, never
            their absence — this reflects only the checks that ran.
          </p>
          {scan.toolsUnavailable.length > 0 || scan.checksSkipped.length > 0 ? (
            <dl className="pcheck__facts pcheck__facts--tight">
              {scan.toolsUnavailable.length > 0 ? (
                <div>
                  <dt>Tools unavailable</dt>
                  <dd>{scan.toolsUnavailable.join(", ")}</dd>
                </div>
              ) : null}
              {scan.checksSkipped.length > 0 ? (
                <div>
                  <dt>Checks skipped</dt>
                  <dd>{scan.checksSkipped.join(", ")}</dd>
                </div>
              ) : null}
            </dl>
          ) : null}
        </>
      ) : (
        <>
          <p className="pcheck2__honest">
            {scoredCount} risk-weighted security finding(s)
            {reviewOnlyCount > 0
              ? `; ${reviewOnlyCount} additional finding(s) still need review.`
              : "."}
          </p>
          <div className="pcheck__counts">
            <span data-tone="bad">{counts.critical} Critical</span>
            <span data-tone="bad">{counts.high} High</span>
            <span data-tone="warn">{counts.medium} Medium</span>
            <span data-tone="mute">{counts.low} Low</span>
            {counts.unknown > 0 ? (
              <span data-tone="mute">{counts.unknown} Unknown severity</span>
            ) : null}
          </div>
          {SECURITY_ORDER.map((category) => {
            const group = findings.filter(
              (finding) => finding.category === category,
            );
            if (group.length === 0) return null;
            return (
              <div key={category} className="pcheck2__sec-group">
                <h4 className="pcheck2__sec-title">
                  {categoryLabel(category)}
                  <span className="pcheck2__sec-count">{group.length}</span>
                </h4>
                <ul className="pcheck2__sec-list">
                  {group.map((finding) => {
                    const sev = severityPresentation(finding.severity);
                    return (
                      <li key={finding.id} className="pcheck2__sec-item">
                        <span
                          className="pcheck__status pcheck__status--flat"
                          data-tone={sev.tone}
                        >
                          {sev.label}
                        </span>
                        <span className="pcheck2__finding-status">
                          {findingStatusLabel(finding.status)}
                        </span>
                        <span className="pcheck2__sec-name">
                          {finding.title}
                        </span>
                        {finding.knownExploited ? (
                          <span className="pcheck2__kev">Known exploited</span>
                        ) : null}
                        {finding.cweId !== null ? (
                          <span className="pcheck2__sec-ref">
                            {finding.cweId}
                          </span>
                        ) : null}
                      </li>
                    );
                  })}
                </ul>
              </div>
            );
          })}
        </>
      )}
    </section>
  );
}

/* --- coverage tab --- */

function CoveragePanel({ scan }: { scan: ProjectScan }) {
  return (
    <section className="pcheck2__coverage" aria-label="Coverage">
      <div className="pcheck2__coverage-summary">
        <strong>{scan.breakdown?.coveragePct ?? "—"}{scan.breakdown?.coveragePct != null ? "%" : ""}</strong>
        <span>{completionStatusPresentation(scan).label}</span>
      </div>
      {scan.coverage.length > 0 ? (
        <ul className="pcheck2__cov-list">
          {scan.coverage.map((row, index) => {
            const pct = coveragePct(row);
            return (
              <li key={`${row.label}-${index}`} className="pcheck2__cov-row">
                <span className="pcheck2__cov-label">{row.label}</span>
                <span className="pcheck2__cov-nums">
                  {row.inspected} / {row.discovered}
                </span>
                <span className="pcheck2__cov-bar" aria-hidden="true">
                  <span
                    className="pcheck2__cov-fill"
                    style={{ width: `${pct ?? 0}%` }}
                  />
                </span>
                <span className="pcheck2__cov-pct">
                  {pct === null ? "N/A" : `${pct}%`}
                </span>
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="pcheck__hint">No coverage rows were recorded for this scan.</p>
      )}
      <dl className="pcheck__facts pcheck__facts--tight">
        <div>
          <dt>Runtime testing</dt>
          <dd>{scan.runtimeTarget === null ? "Not authorized" : `${scan.runtimeTarget.scheme}://${scan.runtimeTarget.host}:${scan.runtimeTarget.port} · ${scan.routesTested} route(s)`}</dd>
        </div>
        <div>
          <dt>Analysis graph</dt>
          <dd>{scan.analysisSymbols} symbols · {scan.analysisEdges} cross-file edges</dd>
        </div>
        <div>
          <dt>Unavailable</dt>
          <dd>{scan.toolsUnavailable.length > 0 ? scan.toolsUnavailable.join(", ") : "None recorded"}</dd>
        </div>
        {scan.runtimeTarget === null && scan.runtimeCandidates.length > 0 ? (
          <div>
            <dt>Detected runtime candidates</dt>
            <dd>{scan.runtimeCandidates.map((candidate) => `${candidate.command} (${candidate.source})`).join(", ")}</dd>
          </div>
        ) : null}
      </dl>
      <p className="pcheck__hint">
        Coverage is what was discovered versus what was inspected — not a
        guarantee that the inspected parts are free of issues.
      </p>
    </section>
  );
}

/* --- investigation tab --- */

/**
 * What the autonomous adversarial engine actually did: the attack-surface
 * model it built, the hypotheses it formed and settled, the investigations it
 * ran, and why it stopped. This is investigation coverage — it never claims
 * the app is "secure", only that this surface was looked at this deeply.
 */
function InvestigationPanel({ scan }: { scan: ProjectScan }) {
  const investigation = scan.investigation;
  if (investigation === null) {
    return (
      <p className="pcheck__hint">
        This scan did not run the autonomous investigation (Quick mode, or the
        investigation stage did not run).
      </p>
    );
  }
  const coveragePct = investigationCoveragePct(investigation);
  const counts = {
    surfacesDiscovered: investigation.surface.nodes.length,
    surfacesInvestigated: investigation.surface.nodes.filter((node) =>
      node.status === "investigated" ||
      node.status === "deeplyInvestigated" ||
      node.status === "runtimeValidated",
    ).length,
    surfacesDeep: investigation.surface.nodes.filter(
      (node) =>
        node.status === "deeplyInvestigated" ||
        node.status === "runtimeValidated",
    ).length,
    surfacesRuntimeValidated: investigation.surface.nodes.filter(
      (node) => node.status === "runtimeValidated",
    ).length,
    surfacesUnresolved: investigation.surface.nodes.filter(
      (node) => node.status === "unresolved",
    ).length,
    hypothesesTotal: investigation.hypotheses.length,
    hypothesesConfirmed: investigation.hypotheses.filter(
      (h) => h.status === "confirmed",
    ).length,
    hypothesesRejected: investigation.hypotheses.filter(
      (h) => h.status === "rejected",
    ).length,
    hypothesesUnresolved: investigation.hypotheses.filter(
      (h) => h.status === "unresolved",
    ).length,
    investigationsRun: investigation.investigationsRun,
    branches: investigation.branches.length,
    toolCalls: investigation.audit.calls.length,
    toolRefusals: investigation.audit.calls.filter((call) => !call.allowed).length,
  };

  return (
    <section className="pcheck2__investigation" aria-label="Investigation">
      <div className="pcheck2__inv-head">
        <span className="pcheck2__inv-phase">
          {investigationPhaseLabel(investigation.phase)}
        </span>
        {investigation.stopReason !== null ? (
          <span className="pcheck2__inv-stop">
            {stopReasonLabel(investigation.stopReason)}
          </span>
        ) : null}
        <span className="pcheck2__inv-coverage">
          {coveragePct !== null ? `${coveragePct}% of surfaces investigated` : "—"}
        </span>
      </div>

      <dl className="pcheck__facts pcheck__facts--tight">
        <div>
          <dt>Attack surface</dt>
          <dd>
            {counts.surfacesInvestigated} / {counts.surfacesDiscovered} investigated
          </dd>
        </div>
        <div>
          <dt>Deeply investigated</dt>
          <dd>{counts.surfacesDeep}</dd>
        </div>
        <div>
          <dt>Runtime validated</dt>
          <dd>{counts.surfacesRuntimeValidated}</dd>
        </div>
        <div>
          <dt>Unresolved</dt>
          <dd>{counts.surfacesUnresolved}</dd>
        </div>
        <div>
          <dt>Hypotheses</dt>
          <dd>
            {counts.hypothesesTotal} total · {counts.hypothesesConfirmed} confirmed ·{" "}
            {counts.hypothesesRejected} rejected · {counts.hypothesesUnresolved} unresolved
          </dd>
        </div>
        <div>
          <dt>Investigations</dt>
          <dd>{counts.investigationsRun} run · {counts.branches} branches</dd>
        </div>
        <div>
          <dt>Tool calls</dt>
          <dd>
            {counts.toolCalls} executed · {counts.toolRefusals} refused (out of scope)
          </dd>
        </div>
      </dl>

      <p className="pcheck__hint">
        These numbers describe investigation coverage, never proof of security:
        an investigated surface can still hide issues, and an unresolved one
        simply was not settled.
      </p>

      <p className="pcheck__label">Attack-surface model</p>
      <ul className="pcheck2__inv-surfaces">
        {investigation.surface.nodes.map((node) => (
          <li key={node.id} className="pcheck2__inv-surface" data-status={node.status}>
            <span className="pcheck2__inv-surface-kind">
              {surfaceKindLabel(node.kind)}
            </span>
            <span className="pcheck2__inv-surface-status">
              {surfaceStatusLabel(node.status)}
            </span>
            {node.evidence.length > 0 ? (
              <span className="pcheck2__inv-surface-ev">{node.evidence[0]}</span>
            ) : null}
          </li>
        ))}
      </ul>

      <p className="pcheck__label">Hypotheses</p>
      <ul className="pcheck2__inv-hypotheses">
        {investigation.hypotheses.map((hypothesis) => (
          <li key={hypothesis.id} className="pcheck2__inv-hypothesis">
            <span className="pcheck2__inv-hypothesis-id">{hypothesis.id}</span>
            <span className="pcheck2__inv-hypothesis-state" data-state={hypothesis.status}>
              {hypothesisStatusLabel(hypothesis.status)}
            </span>
            <span className="pcheck2__inv-hypothesis-text">{hypothesis.statement}</span>
          </li>
        ))}
      </ul>

      {investigation.investigations.length > 0 ? (
        <>
          <p className="pcheck__label">Investigations run</p>
          <ul className="pcheck2__inv-runs">
            {investigation.investigations.map((record) => (
              <li key={record.id} className="pcheck2__inv-run">
                <span className="pcheck2__inv-run-id">{record.id}</span>
                <span className="pcheck2__inv-run-hyp">{record.hypothesisId}</span>
                <span className="pcheck2__inv-run-agent">{record.agent}</span>
                <span
                  className="pcheck2__inv-run-outcome"
                  data-outcome={record.outcome}
                >
                  {record.outcome}
                </span>
                {record.findings.length > 0 ? (
                  <span className="pcheck2__inv-run-findings">
                    {record.findings.length} evidence-backed finding{record.findings.length === 1 ? "" : "s"}
                  </span>
                ) : null}
                {record.failure !== null ? (
                  <span className="pcheck2__inv-run-failure">{record.failure}</span>
                ) : null}
              </li>
            ))}
          </ul>
        </>
      ) : null}

      {investigation.branches.length > 0 ? (
        <>
          <p className="pcheck__label">Investigation branches</p>
          <ul className="pcheck2__inv-branches">
            {investigation.branches.map((branch) => (
              <li key={branch.id} className="pcheck2__inv-branch">
                <span className="pcheck2__inv-branch-id">{branch.id}</span>
                <span className="pcheck2__inv-branch-text">{branch.description}</span>
              </li>
            ))}
          </ul>
        </>
      ) : null}

      {investigation.audit.calls.length > 0 ? (
        <>
          <p className="pcheck__label">Tool audit log</p>
          <ul className="pcheck2__inv-audit">
            {investigation.audit.calls.slice(-12).map((call, index) => (
              <li key={`${call.at}-${index}`} className="pcheck2__inv-audit-row">
                <span
                  className="pcheck2__inv-audit-allowed"
                  data-allowed={call.allowed}
                >
                  {call.allowed ? "allowed" : "refused"}
                </span>
                <span className="pcheck2__inv-audit-tool">{call.tool}</span>
                <span className="pcheck2__inv-audit-arg">{call.argument}</span>
              </li>
            ))}
          </ul>
        </>
      ) : null}
    </section>
  );
}

/* --- details tab --- */

function commandCheckStatusLabel(
  status: ProjectScan["commandChecks"][number]["status"],
): string {
  switch (status) {
    case "passed":
      return "Passed";
    case "failed":
      return "Failed (non-zero exit)";
    case "notRun":
      return "Not run";
    case "notApplicable":
      return "Not applicable";
    case "blocked":
      return "Blocked by scan policy";
    case "toolUnavailable":
      return "Tool unavailable";
    case "commandFailed":
      return "Could not establish completion";
    case "invalidOutput":
      return "Invalid/incomplete machine-readable output";
    case "timedOut":
      return "Timed out";
    case "cancelled":
      return "Cancelled";
  }
}

function DetailsPanel({ scan }: { scan: ProjectScan }) {
  const duration =
    scan.finishedAt !== null
      ? formatDuration(seconds(scan.finishedAt - scan.startedAt))
      : "—";
  const stages = scan.stages.map((stage) => stage.label).join(", ");
  const discovery = scan.profile.discovery;
  const discoveryPartial =
    discovery.hitEntryLimit ||
    discovery.errors.length > 0 ||
    discovery.skippedPaths.length > 0 ||
    discovery.malformedManifests.length > 0;
  return (
    <section className="pcheck2__details" aria-label="Scan details">
      <dl className="pcheck__facts">
        <div>
          <dt>Mode</dt>
          <dd>{modeLabel(scan.mode)}</dd>
        </div>
        <div>
          <dt>Source files inventoried</dt>
          <dd>{scan.filesAnalyzed > 5_000 ? `At least ${scan.filesAnalyzed}` : scan.filesAnalyzed}</dd>
        </div>
        <div>
          <dt>Static source files inspected</dt>
          <dd>{scan.coverage.find((row) => row.label === "Static source checks")?.inspected ?? "Not run"}</dd>
        </div>
        <div>
          <dt>Dependencies checked</dt>
          <dd>{scan.dependenciesChecked}</dd>
        </div>
        <div>
          <dt>Routes tested</dt>
          <dd>{scan.routesTested}</dd>
        </div>
        <div>
          <dt>Duration</dt>
          <dd>{duration}</dd>
        </div>
        <div>
          <dt>Agent</dt>
          <dd>{agentLabel(scan)}</dd>
        </div>
      </dl>

      {stages.length > 0 ? (
        <div className="pcheck2__detail-block">
          <p className="pcheck__label">Agents &amp; stages</p>
          <p className="pcheck__hint">{stages}</p>
        </div>
      ) : null}
      <div className="pcheck2__detail-block">
        <p className="pcheck__label">Repository discovery evidence</p>
        <dl className="pcheck__facts pcheck__facts--tight">
          <div>
            <dt>Entries inspected</dt>
            <dd>{discovery.entriesInspected}</dd>
          </div>
          <div>
            <dt>Discovery completeness</dt>
            <dd>{discoveryPartial ? "Partial — readiness cannot be positive" : "Complete within declared exclusions"}</dd>
          </div>
          <div>
            <dt>Intentionally ignored paths</dt>
            <dd>{discovery.ignoredPaths.length}</dd>
          </div>
          <div>
            <dt>Unexpected skipped paths</dt>
            <dd>{discovery.skippedPaths.length}</dd>
          </div>
          <div>
            <dt>Read errors</dt>
            <dd>{discovery.errors.length}</dd>
          </div>
          <div>
            <dt>Malformed manifests</dt>
            <dd>{discovery.malformedManifests.length}</dd>
          </div>
        </dl>
        {discoveryPartial ? (
          <p className="pcheck__hint">
            ProofCheck does not treat a partial repository walk as evidence that
            the uninspected portion is clean.
          </p>
        ) : null}
      </div>
      {scan.commandChecks.length > 0 ? (
        <div className="pcheck2__detail-block">
          <p className="pcheck__label">Execution evidence</p>
          <dl className="pcheck__facts pcheck__facts--tight">
            {scan.commandChecks.map((check, index) => (
              <div key={`${check.label}-${index}`}>
                <dt>{check.label}</dt>
                <dd>
                  {commandCheckStatusLabel(check.status)}
                  {check.exitCode !== null ? ` · exit ${check.exitCode}` : ""}
                  {check.signal !== null ? ` · signal ${check.signal}` : ""}
                  {` · ${check.durationMs} ms`}
                </dd>
              </div>
            ))}
          </dl>
          <p className="pcheck__hint">
            Build/test commands pass only on an explicit zero exit. Security
            scanners may use exit 1 for a completed scan with findings, so their
            machine-readable report is validated separately. Missing tools,
            blocked runs, timeouts, cancellations, abnormal exits, and malformed
            output remain separate states and are never converted into passes.
          </p>
        </div>
      ) : null}
      {scan.checksSkipped.length > 0 ? (
        <div className="pcheck2__detail-block">
          <p className="pcheck__label">Checks skipped</p>
          <p className="pcheck__hint">{scan.checksSkipped.join(", ")}</p>
        </div>
      ) : null}
      {scan.toolsUnavailable.length > 0 ? (
        <div className="pcheck2__detail-block">
          <p className="pcheck__label">Tools unavailable</p>
          <p className="pcheck__hint">{scan.toolsUnavailable.join(", ")}</p>
        </div>
      ) : null}

      <p
        className="pcheck2__proof"
        data-tone={scan.repoModified ? "warn" : "ok"}
      >
        {scan.repoModified
          ? "Warning: files in the repository changed during this scan."
          : "No Git status change detected. This does not prove file contents were unchanged."}
      </p>
    </section>
  );
}
