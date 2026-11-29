import { useEffect, useMemo, useState } from "react";
import {
  AlertIcon,
  CheckIcon,
  ChevronIcon,
  CloseIcon,
  GitBranchIcon,
  PlusIcon,
  SparkIcon,
  StopIcon,
  TrashIcon,
} from "../components/Icons";
import { AgentIcon } from "../components/AgentIcon";
import {
  automationRunProof,
  confirmAutomationRemoval,
  errorMessage,
  resolveSkillInvocation,
  stackState,
} from "../lib/api";
import { formatDuration, relativeAge } from "../workspace/evidence";
import {
  AUTOMATION_TEMPLATES,
  SCHEDULE_PRESETS,
  describeSchedule,
  isRunLive,
  liveRunFor,
  presetIdFor,
  runStatusPresentation,
  runsFor,
  type AutomationTemplate,
} from "../workspace/automations";
import { useAutomations } from "../workspace/useAutomations";
import type {
  AutomationDraftInput,
  AutomationProof,
  AutomationRecord,
  AutomationRunRecord,
  AutomationStats,
  ProjectRecord,
  RuntimeDetection,
} from "../types";

interface RoutinesProps {
  projects: ProjectRecord[];
  runtimes: RuntimeDetection[] | null;
}

const GRACE_OPTIONS: Array<{ label: string; ms: number }> = [
  { label: "1 hour", ms: 60 * 60 * 1000 },
  { label: "6 hours", ms: 6 * 60 * 60 * 1000 },
  { label: "12 hours", ms: 12 * 60 * 60 * 1000 },
  { label: "24 hours", ms: 24 * 60 * 60 * 1000 },
];

const PRECHECK_TIMEOUTS: Array<{ label: string; ms: number }> = [
  { label: "30 sec", ms: 30_000 },
  { label: "1 min", ms: 60_000 },
  { label: "5 min", ms: 5 * 60_000 },
];

const RUNTIME_LIMITS: Array<{ label: string; ms: number }> = [
  { label: "10 minutes", ms: 10 * 60_000 },
  { label: "30 minutes", ms: 30 * 60_000 },
  { label: "60 minutes", ms: 60 * 60_000 },
];

/** Seconds for `relativeAge`, which counts in them. */
const seconds = (ms: number) => Math.floor(ms / 1000);

function StatusPill({ run }: { run: AutomationRunRecord }) {
  const shown = runStatusPresentation(run.status);
  return (
    <span className="auto__status" data-tone={shown.tone}>
      <span className="auto__status-dot" aria-hidden="true" />
      {shown.label}
    </span>
  );
}

export function Routines({ projects, runtimes }: RoutinesProps) {
  const api = useAutomations();
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [tab, setTab] = useState<"overview" | "runs">("overview");
  const [openRunId, setOpenRunId] = useState<string | null>(null);
  const [editorOpen, setEditorOpen] = useState(false);
  const [editorTemplate, setEditorTemplate] =
    useState<AutomationTemplate | null>(null);
  const [editing, setEditing] = useState<AutomationRecord | null>(null);

  const automations = api.automations ?? [];
  const selected =
    automations.find((entry) => entry.id === selectedId) ??
    automations[0] ??
    null;
  const selectedRuns = useMemo(
    () => (selected === null ? [] : runsFor(api.runs, selected.id)),
    [api.runs, selected],
  );
  const liveRun = selected === null ? null : liveRunFor(api.runs, selected.id);

  // A live or freshly finished run is what you came to watch: follow it.
  useEffect(() => {
    if (liveRun !== null && tab === "runs" && openRunId === null) {
      setOpenRunId(liveRun.id);
    }
  }, [liveRun, tab, openRunId]);

  const openEditor = (template: AutomationTemplate | null) => {
    setEditing(null);
    setEditorTemplate(template);
    setEditorOpen(true);
  };

  return (
    <div className="auto">
      <aside className="auto__rail" aria-label="Automations">
        {automations.length > 0 ? (
          <>
            <p className="auto__rail-label">Automations</p>
            <ul className="auto__list">
              {automations.map((entry) => {
                const live = liveRunFor(api.runs, entry.id);
                return (
                  <li key={entry.id}>
                    <button
                      type="button"
                      className="auto__row"
                      data-selected={selected?.id === entry.id}
                      data-disabled={!entry.enabled}
                      onClick={() => {
                        setSelectedId(entry.id);
                        setOpenRunId(null);
                      }}
                    >
                      <span className="auto__row-name">{entry.name}</span>
                      <span className="auto__row-meta">
                        {live !== null
                          ? runStatusPresentation(live.status).label
                          : describeSchedule(entry.schedule)}
                      </span>
                      {live !== null ? (
                        <span className="auto__row-live" aria-hidden="true" />
                      ) : null}
                    </button>
                  </li>
                );
              })}
            </ul>
          </>
        ) : null}

        <p className="auto__rail-label">Start from a template</p>
        <ul className="auto__templates">
          {AUTOMATION_TEMPLATES.map((template) => (
            <li key={template.id}>
              <button
                type="button"
                className="auto__template"
                onClick={() => openEditor(template)}
              >
                <span className="auto__template-category">
                  {template.category}
                </span>
                <span className="auto__template-title">{template.title}</span>
                <span className="auto__template-text">
                  {template.description}
                </span>
              </button>
            </li>
          ))}
        </ul>
        <button
          type="button"
          className="auto__add"
          onClick={() => openEditor(null)}
        >
          <PlusIcon size={13} />
          Add new
        </button>
      </aside>

      <section className="auto__main">
        {api.error !== null ? (
          <p className="alert" role="alert">
            <span className="alert__icon">
              <AlertIcon size={14} />
            </span>
            {api.error}
            <button
              type="button"
              className="auto__dismiss"
              aria-label="Dismiss error"
              onClick={api.clearError}
            >
              <CloseIcon size={12} />
            </button>
          </p>
        ) : null}

        <nav
          className="auto__tabs"
          role="tablist"
          aria-label="Automation views"
          // The repo's tablist contract: arrows move focus and selection
          // together, so the keyboard never lands on a tab it did not open.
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
            const next =
              event.key === "Home"
                ? "overview"
                : event.key === "End"
                  ? "runs"
                  : tab === "overview"
                    ? "runs"
                    : "overview";
            setTab(next);
            document.getElementById(`auto-tab-${next}`)?.focus();
          }}
        >
          <button
            type="button"
            role="tab"
            id="auto-tab-overview"
            aria-selected={tab === "overview"}
            tabIndex={tab === "overview" ? 0 : -1}
            data-active={tab === "overview"}
            onClick={() => setTab("overview")}
          >
            Overview
          </button>
          <button
            type="button"
            role="tab"
            id="auto-tab-runs"
            aria-selected={tab === "runs"}
            tabIndex={tab === "runs" ? 0 : -1}
            data-active={tab === "runs"}
            onClick={() => setTab("runs")}
          >
            Runs
            <span className="auto__tab-count">{selectedRuns.length}</span>
          </button>
        </nav>

        {selected === null ? (
          <div className="auto__void">
            <div className="empty">
              <span className="empty__icon">
                <SparkIcon size={18} />
              </span>
              <p className="empty__title">Automations</p>
              <p className="empty__description">
                Let FlagForge AI handle repetitive engineering work on a schedule
                — and prove the results afterward.
              </p>
              <button
                type="button"
                className="pane-btn pane-btn--accent"
                onClick={() => openEditor(null)}
              >
                <PlusIcon size={13} />
                Create automation
              </button>
            </div>
          </div>
        ) : tab === "overview" ? (
          <Overview
            automation={selected}
            project={
              projects.find((entry) => entry.id === selected.projectId) ?? null
            }
            runtimes={runtimes}
            stats={api.stats[selected.id] ?? null}
            liveRun={liveRun}
            onRunNow={() => {
              void api.runNow(selected.id).then((run) => {
                if (run !== null) {
                  setTab("runs");
                  setOpenRunId(run.id);
                }
              });
            }}
            onToggleEnabled={() =>
              void api.setEnabled(selected.id, !selected.enabled)
            }
            onEdit={() => {
              setEditing(selected);
              setEditorTemplate(null);
              setEditorOpen(true);
            }}
            onDelete={() => {
              void confirmAutomationRemoval(selected.name).then((confirmed) => {
                if (!confirmed) return;
                void api.remove(selected.id).then((removed) => {
                  if (removed) setSelectedId(null);
                });
              });
            }}
          />
        ) : (
          <Runs
            runs={selectedRuns}
            openRunId={openRunId}
            onOpenRun={(id) =>
              setOpenRunId((current) => (current === id ? null : id))
            }
            onCancel={(id) => void api.cancelRun(id)}
            onApprove={(id) => void api.approveRun(id)}
            onDiscard={(id) => void api.discardRun(id)}
          />
        )}
      </section>

      {editorOpen ? (
        <AutomationEditor
          projects={projects}
          runtimes={runtimes}
          template={editorTemplate}
          editing={editing}
          onPickTemplate={setEditorTemplate}
          onCancel={() => setEditorOpen(false)}
          onSave={async (draft) => {
            const saved =
              editing === null
                ? await api.create(draft)
                : await api.update(editing.id, draft);
            if (saved !== null) {
              setEditorOpen(false);
              setSelectedId(saved.id);
              setTab("overview");
            }
          }}
        />
      ) : null}
    </div>
  );
}

/* --- overview --- */

interface OverviewProps {
  automation: AutomationRecord;
  project: ProjectRecord | null;
  runtimes: RuntimeDetection[] | null;
  stats: AutomationStats | null;
  liveRun: AutomationRunRecord | null;
  onRunNow: () => void;
  onToggleEnabled: () => void;
  onEdit: () => void;
  onDelete: () => void;
}

function Overview({
  automation,
  project,
  runtimes,
  stats,
  liveRun,
  onRunNow,
  onToggleEnabled,
  onEdit,
  onDelete,
}: OverviewProps) {
  const now = Date.now();
  const runtime =
    runtimes?.find((entry) => entry.runtimeId === automation.runtimeId) ?? null;
  const successRate =
    stats !== null && stats.totalRuns > 0
      ? Math.round((stats.passedRuns / stats.totalRuns) * 100)
      : null;
  return (
    <div className="auto__overview">
      <header className="auto__head">
        <div className="auto__head-copy">
          <h1 className="auto__title">{automation.name}</h1>
          <p className="auto__lede">
            {describeSchedule(automation.schedule)}
            {automation.nextRunAt !== null && automation.enabled
              ? ` · next ${new Date(automation.nextRunAt).toLocaleString()}`
              : ""}
            {automation.lastRunAt !== null
              ? ` · last ${relativeAge(now, seconds(automation.lastRunAt))}`
              : ""}
          </p>
        </div>
        <div className="auto__head-actions">
          <button
            type="button"
            className="wbar__btn"
            aria-pressed={automation.enabled}
            onClick={onToggleEnabled}
          >
            {automation.enabled ? "Enabled" : "Disabled"}
          </button>
          <button type="button" className="wbar__btn" onClick={onEdit}>
            Edit
          </button>
          <button
            type="button"
            className="wbar__btn auto__danger"
            onClick={onDelete}
          >
            <TrashIcon size={13} />
            Delete
          </button>
          <button
            type="button"
            className="pane-btn pane-btn--accent"
            disabled={liveRun !== null}
            onClick={onRunNow}
          >
            {liveRun !== null ? "Running…" : "Run now"}
          </button>
        </div>
      </header>

      <dl className="auto__facts">
        <div className="auto__fact">
          <dt>Project</dt>
          <dd>{project?.name ?? "(missing project)"}</dd>
        </div>
        <div className="auto__fact">
          <dt>Agent</dt>
          <dd className="auto__fact-agent">
            <AgentIcon iconKey={runtime?.iconKey ?? "custom"} size={14} colored />
            {runtime?.displayName ?? automation.runtimeId}
          </dd>
        </div>
        <div className="auto__fact">
          <dt>Retries</dt>
          <dd>{automation.maxRetries}</dd>
        </div>
        <div className="auto__fact">
          <dt>Session</dt>
          <dd>{automation.sessionMode === "reuse" ? "Reuse" : "Fresh"}</dd>
        </div>
        {automation.precheck !== null ? (
          <div className="auto__fact">
            <dt>Precheck</dt>
            <dd className="auto__mono">{automation.precheck}</dd>
          </div>
        ) : null}
      </dl>

      <VerificationSummary projectId={automation.projectId} />

      <div className="auto__stats">
        <div className="auto__stat">
          <p className="auto__stat-value">{stats?.totalRuns ?? 0}</p>
          <p className="auto__stat-label">Runs</p>
        </div>
        <div className="auto__stat">
          <p className="auto__stat-value">
            {successRate === null ? "—" : `${successRate}%`}
          </p>
          <p className="auto__stat-label">Verified</p>
        </div>
        <div className="auto__stat">
          <p className="auto__stat-value">
            {stats?.averageDurationMs != null
              ? formatDuration(seconds(stats.averageDurationMs))
              : "—"}
          </p>
          <p className="auto__stat-label">Avg duration</p>
        </div>
        <div className="auto__stat">
          <p className="auto__stat-value">
            {stats?.lastSuccessAt != null
              ? relativeAge(now, seconds(stats.lastSuccessAt))
              : "—"}
          </p>
          <p className="auto__stat-label">Last success</p>
        </div>
        <div className="auto__stat">
          <p className="auto__stat-value">
            {stats?.lastFailureAt != null
              ? relativeAge(now, seconds(stats.lastFailureAt))
              : "—"}
          </p>
          <p className="auto__stat-label">Last failure</p>
        </div>
      </div>

      <section className="auto__prompt">
        <p className="auto__section-label">Prompt</p>
        <p className="auto__prompt-text">{automation.prompt}</p>
      </section>

      <p className="auto__truth">
        Scheduled runs execute while FlagForge AI is open. The app cannot run
        them when it is fully quit.
      </p>
    </div>
  );
}

/** What the project's gate will verify, straight from proofstack.toml. */
function VerificationSummary({ projectId }: { projectId: string }) {
  const [names, setNames] = useState<string[] | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let active = true;
    setNames(null);
    setFailed(false);
    if (projectId.length === 0) return;
    stackState(projectId)
      .then((state) => {
        if (active) setNames(state.gateNames);
      })
      .catch(() => {
        if (active) setFailed(true);
      });
    return () => {
      active = false;
    };
  }, [projectId]);
  return (
    <section className="auto__verify">
      <p className="auto__section-label">Verification</p>
      {failed ? (
        <p className="auto__verify-none">
          The project's verification could not be read.
        </p>
      ) : names === null ? (
        <p className="auto__verify-none">Reading proofstack.toml…</p>
      ) : names.length === 0 ? (
        <p className="auto__verify-none">
          No gate configured. Add [gate] commands to proofstack.toml — without
          them a run's changes are unverified and always need manual review.
        </p>
      ) : (
        <ul className="auto__verify-list">
          {names.map((name) => (
            <li key={name}>
              <CheckIcon size={12} />
              {name}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/* --- runs --- */

interface RunsProps {
  runs: AutomationRunRecord[];
  openRunId: string | null;
  onOpenRun: (id: string) => void;
  onCancel: (id: string) => void;
  onApprove: (id: string) => void;
  onDiscard: (id: string) => void;
}

function Runs({
  runs,
  openRunId,
  onOpenRun,
  onCancel,
  onApprove,
  onDiscard,
}: RunsProps) {
  const now = Date.now();
  if (runs.length === 0) {
    return (
      <div className="auto__void">
        <div className="empty">
          <p className="empty__title">No runs yet</p>
          <p className="empty__description">
            Press Run now in the Overview tab, or wait for the schedule. Every
            run lands here with its timeline, verification, and proof.
          </p>
        </div>
      </div>
    );
  }
  return (
    <ul className="auto__runs">
      {runs.map((run) => {
        const open = openRunId === run.id;
        const tone = runStatusPresentation(run.status).tone;
        const duration =
          run.finishedAt !== null
            ? formatDuration(seconds(run.finishedAt - run.startedAt))
            : formatDuration(seconds(now - run.startedAt));
        return (
          <li key={run.id} className="auto__run" data-open={open} data-tone={tone}>
            <button
              type="button"
              className="auto__run-row"
              aria-expanded={open}
              onClick={() => onOpenRun(run.id)}
            >
              <StatusPill run={run} />
              <span className="auto__run-when">
                {new Date(run.startedAt).toLocaleString()}
              </span>
              <span className="auto__run-meta">
                {run.trigger === "schedule" ? "Scheduled" : "Manual"} ·{" "}
                {duration}
                {run.attempt > 1 ? ` · attempt ${run.attempt}` : ""}
                {run.filesChanged !== null
                  ? ` · ${run.filesChanged} file${run.filesChanged === 1 ? "" : "s"}`
                  : ""}
              </span>
              <span className="auto__run-chevron" data-open={open}>
                <ChevronIcon size={13} />
              </span>
            </button>
            {open ? (
              <RunDetail
                run={run}
                onCancel={onCancel}
                onApprove={onApprove}
                onDiscard={onDiscard}
              />
            ) : null}
          </li>
        );
      })}
    </ul>
  );
}

function RunDetail({
  run,
  onCancel,
  onApprove,
  onDiscard,
}: {
  run: AutomationRunRecord;
  onCancel: (id: string) => void;
  onApprove: (id: string) => void;
  onDiscard: (id: string) => void;
}) {
  const [proof, setProof] = useState<AutomationProof | null>(null);
  const [proofError, setProofError] = useState<string | null>(null);
  const [proofOpen, setProofOpen] = useState(false);
  const live = isRunLive(run.status);

  useEffect(() => {
    if (!proofOpen) return;
    let active = true;
    automationRunProof(run.id)
      .then((assembled) => {
        if (active) setProof(assembled);
      })
      .catch((cause: unknown) => {
        if (active) setProofError(errorMessage(cause));
      });
    return () => {
      active = false;
    };
    // Re-assembled when the run's status settles, so the proof matches it.
  }, [proofOpen, run.id, run.status]);

  return (
    <div className="auto__detail">
      {run.status === "awaitingApproval" ? (
        <div className="auto__gatebar" role="status">
          <span>
            Ready for approval — {run.filesChanged ?? 0} file
            {run.filesChanged === 1 ? "" : "s"} changed
            {run.gate !== null
              ? ", every check passed"
              : ", unverified (no gate configured)"}
            .
          </span>
          <span className="auto__gatebar-actions">
            <button
              type="button"
              className="pane-btn pane-btn--accent"
              onClick={() => onApprove(run.id)}
            >
              Approve &amp; merge
            </button>
            <button
              type="button"
              className="wbar__btn"
              onClick={() => onDiscard(run.id)}
            >
              Discard
            </button>
          </span>
        </div>
      ) : null}
      {live ? (
        <div className="auto__gatebar" role="status">
          <span>
            Attempt {run.attempt} of {run.maxAttempts} —{" "}
            {runStatusPresentation(run.status).label.toLowerCase()}.
          </span>
          <button
            type="button"
            className="wbar__btn auto__danger"
            onClick={() => onCancel(run.id)}
          >
            <StopIcon size={12} />
            Cancel run
          </button>
        </div>
      ) : null}
      {run.status === "failed" && run.failureReason !== null ? (
        <p className="auto__failure">{run.failureReason}</p>
      ) : null}
      {(run.status === "failed" || run.status === "cancelled") &&
      run.snapshotCommit === null ? (
        <p className="auto__verify-none">
          The worktree is kept for inspection at{" "}
          <span className="auto__mono">{run.worktreePath}</span>.{" "}
          <button
            type="button"
            className="wbar__btn"
            onClick={() => onDiscard(run.id)}
          >
            Remove worktree
          </button>
        </p>
      ) : null}

      <ol className="auto__timeline">
        {run.timeline.map((event, index) => (
          <li key={index} className="auto__event" data-kind={event.kind}>
            <span className="auto__event-time">
              {new Date(event.at).toLocaleTimeString([], {
                hour: "2-digit",
                minute: "2-digit",
              })}
            </span>
            <span className="auto__event-body">
              <span className="auto__event-message">{event.message}</span>
              {event.detail !== null && event.detail.length > 0 ? (
                <details className="auto__event-detail">
                  <summary>View output</summary>
                  <pre>{event.detail}</pre>
                </details>
              ) : null}
            </span>
          </li>
        ))}
      </ol>

      {run.gate !== null ? (
        <section className="auto__checks">
          <p className="auto__section-label">Verification</p>
          <ul>
            {run.gate.checks.map((check) => (
              <li
                key={check.name}
                className="auto__check"
                data-status={check.status}
              >
                <span className="auto__check-head">
                  <span className="auto__check-name">{check.name}</span>
                  <span className="auto__check-summary">{check.summary}</span>
                  <span className="auto__check-time">
                    {formatDuration(seconds(check.durationMs))}
                  </span>
                </span>
                {check.outputTail.length > 0 ? (
                  <details className="auto__event-detail">
                    <summary>View command output</summary>
                    <pre>{check.outputTail}</pre>
                  </details>
                ) : null}
              </li>
            ))}
          </ul>
        </section>
      ) : null}

      {run.agentSummary !== null ? (
        <details className="auto__event-detail auto__agent-report">
          <summary>View agent report (a claim, not proof)</summary>
          <pre>{run.agentSummary}</pre>
        </details>
      ) : null}

      {!live ? (
        <div className="auto__proof">
          <button
            type="button"
            className="wbar__btn"
            aria-expanded={proofOpen}
            onClick={() => setProofOpen((open) => !open)}
          >
            {proofOpen ? "Hide proof" : "View proof"}
          </button>
          {proofOpen ? (
            proofError !== null ? (
              <p className="auto__failure">{proofError}</p>
            ) : proof === null ? (
              <p className="auto__verify-none">Assembling…</p>
            ) : (
              <ProofReport proof={proof} />
            )
          ) : null}
        </div>
      ) : null}

      <p className="auto__branch">
        <GitBranchIcon size={12} />
        {run.branch}
        {run.mergeCommit !== null
          ? ` · merged at ${run.mergeCommit.slice(0, 10)}`
          : ""}
        {run.costUsd !== null ? ` · $${run.costUsd.toFixed(2)}` : ""}
      </p>
    </div>
  );
}

function ProofReport({ proof }: { proof: AutomationProof }) {
  const shown = runStatusPresentation(proof.status);
  return (
    <div className="auto__proof-body">
      <header className="auto__proof-head">
        <span className="auto__status" data-tone={shown.tone}>
          <span className="auto__status-dot" aria-hidden="true" />
          {shown.label}
        </span>
        <span>{proof.verdict}</span>
      </header>
      <dl className="auto__facts auto__facts--proof">
        <div className="auto__fact">
          <dt>Attempts</dt>
          <dd>
            {proof.attempts} of {proof.maxAttempts}
          </dd>
        </div>
        <div className="auto__fact">
          <dt>Duration</dt>
          <dd>
            {proof.durationMs !== null
              ? formatDuration(seconds(proof.durationMs))
              : "—"}
          </dd>
        </div>
        <div className="auto__fact">
          <dt>Files changed</dt>
          <dd>{proof.filesChanged}</dd>
        </div>
        {proof.costUsd !== null ? (
          <div className="auto__fact">
            <dt>Cost</dt>
            <dd>${proof.costUsd.toFixed(2)}</dd>
          </div>
        ) : null}
      </dl>
      {proof.files.length > 0 ? (
        <ul className="auto__proof-files">
          {proof.files.map((file) => (
            <li key={file.path}>
              <span className="auto__mono">{file.path}</span>
              <span className="auto__proof-delta">
                +{file.additions} −{file.deletions}
              </span>
            </li>
          ))}
        </ul>
      ) : null}
      {proof.checks.length > 0 ? (
        <ul className="auto__proof-checks">
          {proof.checks.map((check) => (
            <li key={check.name} data-status={check.status}>
              <span>
                {check.status === "passed" ? "✓" : "✗"} {check.summary}
              </span>
              <span className="auto__proof-evidence" title={check.evidencePath}>
                full log on disk
              </span>
            </li>
          ))}
        </ul>
      ) : (
        <p className="auto__verify-none">
          No verification checks ran. Nothing here claims they did.
        </p>
      )}
    </div>
  );
}

/* --- the editor dialog --- */

interface EditorProps {
  projects: ProjectRecord[];
  runtimes: RuntimeDetection[] | null;
  template: AutomationTemplate | null;
  editing: AutomationRecord | null;
  onPickTemplate: (template: AutomationTemplate) => void;
  onCancel: () => void;
  onSave: (draft: AutomationDraftInput) => Promise<void>;
}

function AutomationEditor({
  projects,
  runtimes,
  template,
  editing,
  onPickTemplate,
  onCancel,
  onSave,
}: EditorProps) {
  const headless = useMemo(
    () =>
      (runtimes ?? []).filter(
        (runtime) =>
          runtime.capabilities.headless &&
          (runtime.readiness === "ready" || runtime.readiness === "unverified"),
      ),
    [runtimes],
  );

  const [name, setName] = useState(editing?.name ?? template?.title ?? "");
  const [prompt, setPrompt] = useState(
    editing?.prompt ?? template?.prompt ?? "",
  );
  const [precheck, setPrecheck] = useState(
    editing?.precheck ?? template?.precheck ?? "",
  );
  const [precheckTimeout, setPrecheckTimeout] = useState(
    editing?.precheckTimeoutMs ?? 60_000,
  );
  const [projectId, setProjectId] = useState(
    editing?.projectId ?? projects[0]?.id ?? "",
  );
  const [runtimeId, setRuntimeId] = useState(
    editing?.runtimeId ?? headless[0]?.runtimeId ?? "",
  );
  const [sessionMode, setSessionMode] = useState<"fresh" | "reuse">(
    editing?.sessionMode ?? "fresh",
  );
  const [scheduleId, setScheduleId] = useState(
    editing !== null
      ? presetIdFor(editing.schedule)
      : (template?.scheduleId ?? "manual"),
  );
  const [graceMs, setGraceMs] = useState(
    editing?.graceMs ?? 12 * 60 * 60 * 1000,
  );
  const [retries, setRetries] = useState(editing?.maxRetries ?? 2);
  const [maxRuntimeMs, setMaxRuntimeMs] = useState(
    editing?.maxRuntimeMs ?? 30 * 60_000,
  );
  const [saving, setSaving] = useState(false);
  const [skillError, setSkillError] = useState<string | null>(null);

  const selectedProject = projects.find((project) => project.id === projectId);

  // Runtimes may still be detecting when the dialog opens; adopt the first
  // headless-capable one as soon as the answer lands.
  useEffect(() => {
    if (runtimeId === "" && headless.length > 0) {
      setRuntimeId(headless[0].runtimeId);
    }
  }, [runtimeId, headless]);

  // A template picked while the dialog is open replaces the draft's content.
  useEffect(() => {
    if (template === null || editing !== null) return;
    setName(template.title);
    setPrompt(template.prompt);
    setPrecheck(template.precheck ?? "");
    setScheduleId(template.scheduleId);
  }, [template, editing]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onCancel();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);

  if (runtimes !== null && headless.length === 0) {
    return (
      <>
        <div className="drawer__scrim" onClick={onCancel} aria-hidden="true" />
        <div
          className="dialog"
          role="dialog"
          aria-modal="true"
          aria-labelledby="auto-editor-title"
        >
          <header className="dialog__head">
            <h2 className="dialog__title" id="auto-editor-title">
              Create automation
            </h2>
            <button
              type="button"
              className="drawer__close"
              aria-label="Cancel"
              onClick={onCancel}
            >
              <CloseIcon size={15} />
            </button>
          </header>
          <div className="dialog__body">
            <p className="dialog__notice">
              Automations need an agent with a documented non-interactive mode
              — Claude Code or Codex CLI — installed and signed in. Check
              Settings → Agents.
            </p>
          </div>
        </div>
      </>
    );
  }

  const ready =
    name.trim().length > 0 &&
    prompt.trim().length > 0 &&
    projectId.length > 0 &&
    runtimeId.length > 0 &&
    !saving;

  const submit = () => {
    if (!ready) return;
    setSkillError(null);
    setSaving(true);
    const schedule =
      SCHEDULE_PRESETS.find((preset) => preset.id === scheduleId)?.schedule ??
      (editing !== null && scheduleId === "custom" ? editing.schedule : null);
    void (async () => {
      const resolution = await resolveSkillInvocation(
        runtimeId,
        prompt.trim(),
        selectedProject?.canonicalPath ?? null,
      );
      if (resolution.status === "ambiguous" || resolution.status === "invalid") {
        setSkillError(resolution.message);
        return;
      }
      const pinnedSkill =
        resolution.status === "resolved" ? resolution.invocation : null;
      await onSave({
        name: name.trim(),
        projectId,
        prompt: prompt.trim(),
        runtimeId,
        skillId: pinnedSkill?.skillId ?? null,
        skillDigest: pinnedSkill?.contentDigest ?? null,
        precheck: precheck.trim().length > 0 ? precheck.trim() : null,
        precheckTimeoutMs: precheckTimeout,
        schedule,
        graceMs,
        sessionMode,
        maxRetries: retries,
        maxRuntimeMs,
        maxChangedFiles: editing?.maxChangedFiles ?? null,
      });
    })()
      .catch((cause: unknown) => setSkillError(errorMessage(cause)))
      .finally(() => setSaving(false));
  };

  return (
    <>
      <div className="drawer__scrim" onClick={onCancel} aria-hidden="true" />
      <div
        className="dialog auto__editor"
        role="dialog"
        aria-modal="true"
        aria-labelledby="auto-editor-title"
      >
        <header className="dialog__head">
          <h2 className="dialog__title" id="auto-editor-title">
            {editing !== null ? "Edit automation" : "Create automation"}
          </h2>
          <div className="auto__editor-head-actions">
            {editing === null ? (
              <select
                className="auto__select auto__select--compact"
                aria-label="Use template"
                value=""
                onChange={(event) => {
                  const picked = AUTOMATION_TEMPLATES.find(
                    (entry) => entry.id === event.target.value,
                  );
                  if (picked !== undefined) onPickTemplate(picked);
                }}
              >
                <option value="" disabled>
                  Use template
                </option>
                {AUTOMATION_TEMPLATES.map((entry) => (
                  <option key={entry.id} value={entry.id}>
                    {entry.title}
                  </option>
                ))}
              </select>
            ) : null}
            <button
              type="button"
              className="drawer__close"
              aria-label="Cancel"
              onClick={onCancel}
            >
              <CloseIcon size={15} />
            </button>
          </div>
        </header>

        <div className="dialog__body">
          {/* The name leads like the reference composer: one large quiet
              field, a hairline that warms only while you are in it. */}
          <input
            className="auto__title-input"
            placeholder="Automation name"
            aria-label="Automation name"
            value={name}
            onChange={(event) => setName(event.target.value)}
          />

          <label className="auto__field auto__field--prompt">
            <span className="auto__field-label">Prompt</span>
            <textarea
              className="auto__textarea"
              rows={9}
              placeholder="What should the agent do on each run?"
              value={prompt}
              onChange={(event) => setPrompt(event.target.value)}
            />
            <span className="auto__field-hint">
              Sent to the agent verbatim at each run, inside an isolated
              worktree. Supports skills, file paths, and project commands;
              verification failures are appended on retries.
            </span>
            {skillError !== null ? (
              <span className="dialog__notice" role="alert">
                {skillError}
              </span>
            ) : null}
          </label>

          <div className="auto__grid auto__grid--precheck">
            <label className="auto__field">
              <span className="auto__field-label">Precheck</span>
              <div className="auto__precheck">
                <span className="auto__precheck-glyph" aria-hidden="true">
                  $
                </span>
                <input
                  className="auto__input auto__mono"
                  placeholder="gh pr list --json number -q '.[0].number'"
                  aria-label="Precheck command"
                  value={precheck}
                  onChange={(event) => setPrecheck(event.target.value)}
                />
              </div>
              <span className="auto__field-hint">
                Optional. Runs in the project first; a non-zero exit skips the
                run. Plain commands only — no shell operators.
              </span>
            </label>
            <label className="auto__field">
              <span className="auto__field-label">Timeout</span>
              <select
                className="auto__select"
                value={precheckTimeout}
                onChange={(event) =>
                  setPrecheckTimeout(Number(event.target.value))
                }
              >
                {PRECHECK_TIMEOUTS.map((option) => (
                  <option key={option.ms} value={option.ms}>
                    {option.label}
                  </option>
                ))}
              </select>
            </label>
          </div>

          <div className="auto__editor-div" role="presentation" />

          <div className="auto__grid auto__grid--config">
            <label className="auto__field">
              <span className="auto__field-label">Project</span>
              <select
                className="auto__select"
                value={projectId}
                onChange={(event) => setProjectId(event.target.value)}
              >
                {projects.length === 0 ? (
                  <option value="">Open a project first</option>
                ) : null}
                {projects.map((project) => (
                  <option key={project.id} value={project.id}>
                    {project.name}
                  </option>
                ))}
              </select>
            </label>
            <div className="auto__field auto__field--agents">
              <span className="auto__field-label" id="auto-agents-label">
                Agent
              </span>
              {/* The one place the vendors' real colours show: an agent
                  choice is a brand choice, and each option wears its own
                  mark rather than the chrome grey. */}
              <div
                className="auto__agents"
                role="group"
                aria-labelledby="auto-agents-label"
              >
                {headless.map((runtime) => (
                  <button
                    type="button"
                    key={runtime.runtimeId}
                    className="auto__agent-chip"
                    data-active={runtimeId === runtime.runtimeId}
                    aria-pressed={runtimeId === runtime.runtimeId}
                    onClick={() => setRuntimeId(runtime.runtimeId)}
                  >
                    <AgentIcon iconKey={runtime.iconKey} size={14} colored />
                    {runtime.displayName}
                  </button>
                ))}
              </div>
            </div>
            <div className="auto__field">
              <span className="auto__field-label" id="auto-session-label">
                Session
              </span>
              <div
                className="auto__segment"
                role="group"
                aria-labelledby="auto-session-label"
              >
                <button
                  type="button"
                  data-active={sessionMode === "fresh"}
                  onClick={() => setSessionMode("fresh")}
                >
                  Fresh
                </button>
                <button
                  type="button"
                  data-active={sessionMode === "reuse"}
                  onClick={() => setSessionMode("reuse")}
                >
                  Reuse
                </button>
              </div>
            </div>
          </div>

          <div className="auto__grid auto__grid--config">
            <label className="auto__field">
              <span className="auto__field-label">Schedule</span>
              <select
                className="auto__select"
                value={scheduleId}
                onChange={(event) => setScheduleId(event.target.value)}
              >
                {SCHEDULE_PRESETS.map((preset) => (
                  <option key={preset.id} value={preset.id}>
                    {preset.label}
                  </option>
                ))}
                {scheduleId === "custom" ? (
                  <option value="custom">
                    {describeSchedule(editing?.schedule ?? null)}
                  </option>
                ) : null}
              </select>
            </label>
            <label className="auto__field">
              <span className="auto__field-label">Grace</span>
              <select
                className="auto__select"
                value={graceMs}
                onChange={(event) => setGraceMs(Number(event.target.value))}
              >
                {GRACE_OPTIONS.map((option) => (
                  <option key={option.ms} value={option.ms}>
                    {option.label}
                  </option>
                ))}
              </select>
              <span className="auto__field-hint">
                How late a missed run may still fire after FlagForge AI reopens.
              </span>
            </label>
            <label className="auto__field">
              <span className="auto__field-label">Retries</span>
              <select
                className="auto__select"
                value={retries}
                onChange={(event) => setRetries(Number(event.target.value))}
              >
                {[0, 1, 2, 3, 4, 5].map((count) => (
                  <option key={count} value={count}>
                    {count}
                  </option>
                ))}
              </select>
              <span className="auto__field-hint">
                Failed verification is sent back to the agent this many times.
              </span>
            </label>
            <label className="auto__field">
              <span className="auto__field-label">Max runtime</span>
              <select
                className="auto__select"
                value={maxRuntimeMs}
                onChange={(event) => setMaxRuntimeMs(Number(event.target.value))}
              >
                {RUNTIME_LIMITS.map((option) => (
                  <option key={option.ms} value={option.ms}>
                    {option.label}
                  </option>
                ))}
              </select>
            </label>
          </div>

          <VerificationSummary projectId={projectId} />
        </div>

        <footer className="dialog__foot">
          <button type="button" className="wbar__btn" onClick={onCancel}>
            Cancel
          </button>
          <button
            type="button"
            className="pane-btn pane-btn--accent"
            disabled={!ready}
            onClick={submit}
          >
            <PlusIcon size={13} />
            {editing !== null ? "Save" : "Create"}
          </button>
        </footer>
      </div>
    </>
  );
}
