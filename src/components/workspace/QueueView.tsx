import { useEffect, useRef, useState } from "react";
import { onStackQueueUpdate, runStackQueue } from "../../lib/api";
import type { StackQueueItem, StackQueueRun, StackTaskRecord } from "../../types";

type QueueViewProps = {
  /** Every attempt that could land, in the order it was started. */
  queueable: StackTaskRecord[];
  gateNames: string[];
  /** Opens one attempt's diff over this surface. */
  onReview: (taskId: string) => void;
  /** Called once a run ends, so the records behind it can be re-read. */
  onFinished: () => void;
  onClose: () => void;
};

function errorMessage(cause: unknown): string {
  return typeof cause === "string"
    ? cause
    : cause instanceof Error
      ? cause.message
      : "Something went wrong.";
}

const STATE_WORDS: Record<StackQueueItem["state"], string> = {
  waiting: "Waiting",
  rebasing: "Replaying",
  verifying: "Verifying",
  merging: "Landing",
  merged: "Landed",
  blocked: "Stopped",
  skipped: "Still queued",
};

/** Which verdict color, if any, a queue state deserves. */
function stateVerdict(state: StackQueueItem["state"]): string | undefined {
  if (state === "merged") return "pass";
  if (state === "blocked") return "fail";
  if (state === "rebasing" || state === "verifying" || state === "merging")
    return "work";
  return undefined;
}

/**
 * The merge queue: several attempts landed one after another, each replayed
 * onto what the ones before it actually landed and re-verified there. Each
 * diff passing alone says nothing about them passing together — that is the
 * failure this catches, and the first one halts the queue.
 */
export function QueueView({
  queueable,
  gateNames,
  onReview,
  onFinished,
  onClose,
}: QueueViewProps) {
  // The order to land in, and which are included. Both are the user's.
  const [order, setOrder] = useState<string[]>(() =>
    queueable.map((task) => task.id),
  );
  const [included, setIncluded] = useState<Set<string>>(
    () => new Set(queueable.map((task) => task.id)),
  );
  const [run, setRun] = useState<StackQueueRun | null>(null);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const surface = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void onStackQueueUpdate((next) => setRun(next)).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !running) {
        event.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose, running]);

  useEffect(() => {
    surface.current?.focus();
  }, []);

  const byId = new Map(queueable.map((task) => [task.id, task]));
  const rows = order
    .map((id) => byId.get(id))
    .filter((task): task is StackTaskRecord => task !== undefined);
  const chosen = rows.filter((task) => included.has(task.id));

  const move = (id: string, by: number) => {
    setOrder((current) => {
      const index = current.indexOf(id);
      const next = index + by;
      if (index === -1 || next < 0 || next >= current.length) return current;
      const reordered = current.slice();
      const [moved] = reordered.splice(index, 1);
      reordered.splice(next, 0, moved);
      return reordered;
    });
  };

  const start = () => {
    setError(null);
    setRunning(true);
    void runStackQueue(chosen.map((task) => task.id))
      .then((result) => setRun(result))
      .catch((cause: unknown) => setError(errorMessage(cause)))
      .finally(() => {
        setRunning(false);
        onFinished();
      });
  };

  const itemFor = (taskId: string): StackQueueItem | null =>
    run?.items.find((item) => item.taskId === taskId) ?? null;

  return (
    <div
      className="evidence queue"
      role="dialog"
      aria-modal="true"
      aria-label="Merge queue"
      tabIndex={-1}
      ref={surface}
    >
      <header className="evidence__bar">
        <div className="evidence__bar-row">
          <button
            type="button"
            className="ev-btn"
            disabled={running}
            onClick={onClose}
          >
            ← Keep working
          </button>
          <h2 className="evidence__title">Merge queue</h2>
          <span className="evidence__spacer" />
          <span className="evidence__asof">
            {chosen.length} of {rows.length} queued
          </span>
          <button
            type="button"
            className="ev-btn ev-btn--primary"
            disabled={running || chosen.length === 0}
            onClick={start}
          >
            {running ? "Landing…" : `Land ${chosen.length} in order`}
          </button>
        </div>
        {error !== null ? (
          <p className="evidence__error" role="alert">
            {error}
          </p>
        ) : null}
        {run?.halted === true ? (
          <p className="evidence__error" role="alert">
            The queue stopped. Everything behind it is untouched and still
            queued — fix the one that stopped, then land again.
          </p>
        ) : null}
      </header>

      <div className="evidence__scroll">
        <ol className="queue-list">
          {rows.map((task, index) => {
            const item = itemFor(task.id);
            const state = item?.state ?? "waiting";
            const isIn = included.has(task.id);
            return (
              <li
                key={task.id}
                className="queue-row"
                data-included={isIn}
                data-state={state}
              >
                <span className="queue-row__ordinal mono">{index + 1}</span>
                <div className="queue-row__text">
                  <span className="queue-row__title">
                    {task.prompt.trim().split("\n")[0]}
                  </span>
                  <span className="queue-row__meta mono">{task.branch}</span>
                  {item !== null && item.detail.length > 0 ? (
                    <span className="queue-row__detail">{item.detail}</span>
                  ) : gateNames.length > 0 && task.gate === null ? (
                    <span className="queue-row__detail">
                      Not yet verified — the queue verifies it where it lands.
                    </span>
                  ) : null}
                </div>
                <span
                  className="evidence__verdict"
                  data-verdict={stateVerdict(state)}
                >
                  {STATE_WORDS[state]}
                </span>
                <div className="queue-row__actions">
                  <button
                    type="button"
                    className="ev-btn ev-btn--quiet"
                    onClick={() => onReview(task.id)}
                  >
                    Read
                  </button>
                  <button
                    type="button"
                    className="ev-btn ev-btn--quiet"
                    disabled={running || index === 0}
                    aria-label={`Move ${task.branch} earlier`}
                    onClick={() => move(task.id, -1)}
                  >
                    ↑
                  </button>
                  <button
                    type="button"
                    className="ev-btn ev-btn--quiet"
                    disabled={running || index === rows.length - 1}
                    aria-label={`Move ${task.branch} later`}
                    onClick={() => move(task.id, 1)}
                  >
                    ↓
                  </button>
                  <label className="queue-row__include">
                    <input
                      type="checkbox"
                      checked={isIn}
                      disabled={running}
                      onChange={(event) =>
                        setIncluded((current) => {
                          const next = new Set(current);
                          if (event.currentTarget.checked) next.add(task.id);
                          else next.delete(task.id);
                          return next;
                        })
                      }
                    />
                    Queue
                  </label>
                </div>
              </li>
            );
          })}
        </ol>
        <p className="race-hint">
          Each attempt is replayed onto what the ones before it landed and put
          through the gate there. The first failure stops the queue.
        </p>
      </div>
    </div>
  );
}
