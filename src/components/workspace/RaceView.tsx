import { useCallback, useEffect, useRef, useState } from "react";
import { stackDiff, stackHistory } from "../../lib/api";
import {
  diffHeadline,
  formatDuration,
  relativeAge,
} from "../../workspace/evidence";
import type { StackRace } from "../../workspace/stackTasks";
import type {
  RuntimeDetection,
  StackDiff,
  StackHistory,
  StackTaskRecord,
} from "../../types";

type RaceViewProps = {
  race: StackRace;
  gateNames: string[];
  runtimes: RuntimeDetection[] | null;
  /** Opens the full diff for one candidate, over this surface. */
  onReview: (taskId: string) => void;
  /** Lands the winner and discards the rest. Throws with a plain reason. */
  onPick: (
    raceId: string,
    winnerTaskId: string,
    acceptOverride: boolean,
  ) => Promise<unknown>;
  onClose: () => void;
};

function errorMessage(cause: unknown): string {
  return typeof cause === "string"
    ? cause
    : cause instanceof Error
      ? cause.message
      : "Something went wrong.";
}

/**
 * The candidate's whole run as one 4px column: a segment per stretch between
 * checkpoints, proportional to its duration, read top to bottom. The bottom
 * segment is the present, and it is the only one that carries a verdict
 * color. Adjacent spines make the comparison pre-attentive: the short one
 * with the green foot wins before a word is read.
 */
function VerdictSpine({
  history,
  status,
  nowMs,
}: {
  history: StackHistory | null;
  status: StackTaskRecord["status"];
  nowMs: number;
}) {
  const verdict =
    status === "passed"
      ? "pass"
      : status === "failed"
        ? "fail"
        : "work";
  if (history === null || history.checkpoints.length === 0) {
    return (
      <span className="race-spine" aria-hidden="true">
        <span
          className="race-spine__seg race-spine__seg--now"
          data-verdict={verdict}
          data-live={status === "running" || status === "gated"}
          style={{ flexGrow: 1 }}
        />
      </span>
    );
  }
  // Oldest first for top-to-bottom reading; the newest interval runs to now.
  const points = history.checkpoints.slice().reverse();
  const spans: number[] = points.map((point, index) =>
    Math.max(
      1,
      (index + 1 < points.length
        ? points[index + 1].at
        : Math.floor(nowMs / 1000)) - point.at,
    ),
  );
  return (
    <span className="race-spine" aria-hidden="true">
      {spans.map((span, index) => {
        const last = index === spans.length - 1;
        return (
          <span
            key={points[index].commit}
            className={
              last ? "race-spine__seg race-spine__seg--now" : "race-spine__seg"
            }
            data-verdict={last ? verdict : undefined}
            data-live={last && (status === "running" || status === "gated")}
            style={{ flexGrow: span }}
          />
        );
      })}
    </span>
  );
}

const STATUS_WORDS: Partial<Record<StackTaskRecord["status"], string>> = {
  preparing: "Preparing",
  running: "Working",
  idle: "Idle",
  gated: "Verifying",
  passed: "Verified",
  failed: "Failed",
};

function CandidateCard({
  task,
  index,
  gateRequired,
  runtimes,
  busy,
  nowMs,
  onReview,
  onPick,
}: {
  task: StackTaskRecord;
  index: number;
  gateRequired: boolean;
  runtimes: RuntimeDetection[] | null;
  busy: boolean;
  nowMs: number;
  onReview: (taskId: string) => void;
  onPick: (taskId: string, acceptOverride: boolean) => void;
}) {
  const [diff, setDiff] = useState<StackDiff | null>(null);
  const [history, setHistory] = useState<StackHistory | null>(null);

  const load = useCallback(async () => {
    const [nextDiff, nextHistory] = await Promise.all([
      stackDiff(task.id).catch(() => null),
      stackHistory(task.id).catch(() => null),
    ]);
    setDiff(nextDiff);
    setHistory(nextHistory);
  }, [task.id]);

  useEffect(() => {
    void load();
  }, [load, task.status, task.gate?.startedAt]);

  const agent =
    runtimes?.find((entry) => entry.runtimeId === task.runtimeId)
      ?.displayName ?? task.runtimeId;
  const verdictKind =
    task.status === "passed"
      ? "pass"
      : task.status === "failed"
        ? "fail"
        : "work";
  const verdictWord = gateRequired
    ? task.status === "passed"
      ? "Verified"
      : task.status === "failed"
        ? task.gate !== null
          ? "Gate failed"
          : "Failed"
        : task.gate !== null && task.status === "gated"
          ? "Verifying"
          : "Unverified"
    : (STATUS_WORDS[task.status] ?? "Working");
  const ready = !gateRequired || task.gate?.passed === true;
  const closed = task.status === "merged" || task.status === "discarded";

  return (
    <section
      className="race-card"
      aria-label={`Candidate ${index + 1} — ${agent}`}
    >
      <VerdictSpine history={history} status={task.status} nowMs={nowMs} />
      <div className="race-card__body">
        <header className="race-card__head">
          <span className="race-card__agent">{agent}</span>
          <span className="evidence__verdict" data-verdict={verdictKind}>
            {verdictWord}
          </span>
        </header>

        <dl className="race-card__facts">
          <div className="race-card__fact">
            <dt>Gate</dt>
            <dd>
              {task.gate === null
                ? "Not run"
                : task.gate.passed
                  ? "Green"
                  : `${task.gate.checks.filter((check) => check.status !== "passed").length} failing`}
            </dd>
          </div>
          <div className="race-card__fact">
            <dt>Change</dt>
            <dd className="mono">
              {diff === null
                ? "—"
                : diffHeadline(diff.files.length, diff.additions, diff.deletions)}
            </dd>
          </div>
          <div className="race-card__fact">
            <dt>Running</dt>
            <dd className="mono">
              {formatDuration(
                Math.max(0, Math.floor((nowMs - task.createdAt) / 1000)),
              )}
            </dd>
          </div>
          {task.port !== null ? (
            <div className="race-card__fact">
              <dt>Port</dt>
              <dd className="mono">:{task.port}</dd>
            </div>
          ) : null}
        </dl>

        {task.setupSummary !== null && task.status === "failed" && task.gate === null ? (
          <p className="race-card__note">{task.setupSummary}</p>
        ) : null}

        <div className="race-card__actions">
          <button
            type="button"
            className="ev-btn ev-btn--quiet"
            onClick={() => onReview(task.id)}
          >
            Read the diff
          </button>
          <span className="evidence__spacer" />
          {!ready && !closed ? (
            <button
              type="button"
              className="ev-btn"
              disabled={busy}
              title="Lands without a green gate. Recorded on the task and in the history."
              onClick={() => onPick(task.id, true)}
            >
              Pick anyway
            </button>
          ) : null}
          <button
            type="button"
            className="ev-btn ev-btn--primary"
            disabled={busy || closed || !ready}
            title={
              ready
                ? undefined
                : task.gate === null
                  ? "Run its gate from the diff view first, or pick anyway."
                  : "Its gate failed. Read the diff, or pick anyway."
            }
            onClick={() => onPick(task.id, false)}
          >
            Pick this one
          </button>
        </div>
      </div>
    </section>
  );
}

/**
 * Best-of-N, side by side. In priority order: the gate's verdict, the size
 * of the change, the wall clock — and only then the diff itself, one click
 * away. Two of three candidates should fall without reading a line of code.
 */
export function RaceView({
  race,
  gateNames,
  runtimes,
  onReview,
  onPick,
  onClose,
}: RaceViewProps) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const surface = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const timer = setInterval(() => { if (!document.hidden) setNowMs(Date.now()); }, 1_000);
    return () => clearInterval(timer);
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

  useEffect(() => {
    surface.current?.focus();
  }, []);

  const pick = (winnerTaskId: string, acceptOverride: boolean) => {
    setError(null);
    setBusy(true);
    void Promise.resolve(onPick(race.raceId, winnerTaskId, acceptOverride))
      .then(() => onClose())
      .catch((cause: unknown) => {
        setError(errorMessage(cause));
        setBusy(false);
      });
  };

  const title = race.candidates[0]?.prompt.trim().split("\n")[0] ?? "";
  const started = race.candidates[0]?.createdAt ?? Date.now();

  return (
    <div
      className="evidence race"
      role="dialog"
      aria-modal="true"
      aria-label={`Race — ${title}`}
      tabIndex={-1}
      ref={surface}
    >
      <header className="evidence__bar">
        <div className="evidence__bar-row">
          <button type="button" className="ev-btn" onClick={onClose}>
            ← Keep working
          </button>
          <h2 className="evidence__title" title={title}>
            {title}
          </h2>
          <span className="evidence__spacer" />
          <span className="evidence__asof">
            {race.candidates.length} candidates · started{" "}
            {relativeAge(nowMs, Math.floor(started / 1000))}
          </span>
        </div>
        {error !== null ? (
          <p className="evidence__error" role="alert">
            {error}
          </p>
        ) : null}
      </header>

      <div className="evidence__scroll">
        <div className="race-grid" data-count={race.candidates.length}>
          {race.candidates.map((task, index) => (
            <CandidateCard
              key={task.id}
              task={task}
              index={index}
              gateRequired={gateNames.length > 0}
              runtimes={runtimes}
              busy={busy}
              nowMs={nowMs}
              onReview={onReview}
              onPick={(taskId, acceptOverride) => pick(taskId, acceptOverride)}
            />
          ))}
        </div>
        <p className="race-hint">
          Picking a candidate lands it and discards the others — each one
          snapshotted first, so even a loser can be brought back.
        </p>
      </div>
    </div>
  );
}
