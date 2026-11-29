import { useCallback, useEffect, useRef, useState } from "react";
import {
  checkpointStackTask,
  onStackGateUpdate,
  rewindStackTask,
  runStackGate,
  stackDiff,
  stackHistory,
} from "../../lib/api";
import {
  checkpointTitle,
  diffHeadline,
  formatDuration,
  patchRows,
  relativeAge,
  runDurations,
} from "../../workspace/evidence";
import type {
  StackDiff,
  StackDiffFile,
  StackGateResult,
  StackHistory,
  StackTaskRecord,
} from "../../types";

type EvidenceViewProps = {
  task: StackTaskRecord;
  /** Configured gate check names, in run order. Empty means no gate. */
  gateNames: string[];
  /** Lands the attempt; resolves when merged. Throws with a plain reason. */
  onAccept: (taskId: string, acceptOverride: boolean) => Promise<unknown>;
  /** Ends the attempt; undo appears in the pane it came from. */
  onDiscard: (taskId: string) => Promise<void>;
  /** Keep working: back to the workbench, nothing touched. */
  onClose: () => void;
};

const CHECK_GLYPHS: Record<string, string> = {
  running: "…",
  passed: "✓",
  failed: "✕",
  refused: "—",
};

function errorMessage(cause: unknown): string {
  return typeof cause === "string"
    ? cause
    : cause instanceof Error
      ? cause.message
      : "Something went wrong.";
}

function clock(at: number): string {
  return new Date(at).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

const STATUS_WORDS: Record<StackDiffFile["status"], string> = {
  added: "Added",
  modified: "Modified",
  deleted: "Deleted",
  changed: "Changed",
};

function FileSection({ file }: { file: StackDiffFile }) {
  return (
    <section className="evfile" aria-label={`${file.path} — ${STATUS_WORDS[file.status]}`}>
      <header className="evfile__head">
        <span className="evfile__status" data-status={file.status}>
          {STATUS_WORDS[file.status]}
        </span>
        <span className="evfile__path">{file.path}</span>
        <span className="evfile__counts">
          {file.binary ? "binary" : `+${file.additions} −${file.deletions}`}
        </span>
      </header>
      {file.binary ? (
        <p className="evfile__note">
          A binary file changed. There is no line-by-line reading of it.
        </p>
      ) : file.patch.length === 0 ? null : (
        <div className="evfile__body">
          <table className="evdiff">
            <tbody>
              {patchRows(file.patch).map((row, index) =>
                row.kind === "gap" ? (
                  <tr key={index} className="evdiff__gap-row">
                    <td className="evdiff__no" aria-hidden="true" />
                    <td className="evdiff__no" aria-hidden="true" />
                    <td className="evdiff__gap">
                      ⋯ {row.lines} unchanged {row.lines === 1 ? "line" : "lines"}
                    </td>
                  </tr>
                ) : row.kind === "note" ? (
                  <tr key={index} className="evdiff__gap-row">
                    <td className="evdiff__no" aria-hidden="true" />
                    <td className="evdiff__no" aria-hidden="true" />
                    <td className="evdiff__gap">{row.text}</td>
                  </tr>
                ) : (
                  <tr key={index} className="evdiff__row" data-kind={row.kind}>
                    <td className="evdiff__no">{row.oldLine ?? ""}</td>
                    <td className="evdiff__no">{row.newLine ?? ""}</td>
                    <td className="evdiff__line">
                      <span className="evdiff__sign" aria-hidden="true">
                        {row.kind === "add" ? "+" : row.kind === "del" ? "−" : " "}
                      </span>
                      {row.text.length === 0 ? " " : row.text}
                    </td>
                  </tr>
                ),
              )}
            </tbody>
          </table>
        </div>
      )}
      {file.truncated ? (
        <p className="evfile__note">
          This file's diff is longer than the surface shows. The full change is
          in the worktree.
        </p>
      ) : null}
    </section>
  );
}

/**
 * The evidence: what one attempt really changed, read on paper. The workbench
 * runs machines; this surface is where a person decides. Accept and Discard
 * both leave through here — Keep working returns without touching anything.
 */
export function EvidenceView({
  task,
  gateNames,
  onAccept,
  onDiscard,
  onClose,
}: EvidenceViewProps) {
  const [diff, setDiff] = useState<StackDiff | null>(null);
  const [history, setHistory] = useState<StackHistory | null>(null);
  const [asOf, setAsOf] = useState<number | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busy, setBusy] = useState<"accept" | "discard" | "history" | null>(
    null,
  );
  // The gate as it streams. The persisted record catches up afterwards.
  const [gateLive, setGateLive] = useState<StackGateResult | null>(null);
  const [gateRunning, setGateRunning] = useState(false);
  const [openCheck, setOpenCheck] = useState<string | null>(null);
  const surface = useRef<HTMLDivElement | null>(null);

  const gate = gateLive ?? task.gate;
  const gateRequired = gateNames.length > 0;
  const verdict = gateRunning
    ? { word: "Verifying", kind: "work" }
    : gate === null
      ? { word: "Unverified", kind: "work" }
      : gate.passed
        ? { word: "Verified", kind: "pass" }
        : { word: "Gate failed", kind: "fail" };

  // The stream, filtered to this attempt. Once the record's own copy is at
  // least as new, the live one has served its purpose.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void onStackGateUpdate((result) => {
      if (result.taskId === task.id) setGateLive(result);
    }).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [task.id]);
  useEffect(() => {
    if (
      gateLive !== null &&
      task.gate !== null &&
      task.gate.startedAt >= gateLive.startedAt &&
      task.gate.finishedMs !== null
    ) {
      setGateLive(null);
    }
  }, [task.gate, gateLive]);

  // While it runs, read over the running check's shoulder; when it ends,
  // land on the first failure.
  useEffect(() => {
    if (gate === null) return;
    if (gateRunning) {
      const running = gate.checks.find((check) => check.status === "running");
      if (running !== undefined) setOpenCheck(running.name);
      return;
    }
    if (gate.finishedMs !== null && !gate.passed) {
      const failed = gate.checks.find((check) => check.status !== "passed");
      if (failed !== undefined) setOpenCheck(failed.name);
    }
  }, [gate, gateRunning]);

  const refresh = useCallback(async () => {
    setLoadError(null);
    try {
      const [nextDiff, nextHistory] = await Promise.all([
        stackDiff(task.id),
        stackHistory(task.id),
      ]);
      setDiff(nextDiff);
      setHistory(nextHistory);
      setAsOf(Date.now());
    } catch (cause: unknown) {
      setLoadError(errorMessage(cause));
    }
  }, [task.id]);

  // Rewind and manual checkpoints change both the history and the diff.
  const reshape = useCallback(
    async (work: Promise<StackHistory>) => {
      setActionError(null);
      setBusy("history");
      try {
        setHistory(await work);
        const nextDiff = await stackDiff(task.id);
        setDiff(nextDiff);
        setAsOf(Date.now());
      } catch (cause: unknown) {
        setActionError(errorMessage(cause));
      } finally {
        setBusy(null);
      }
    },
    [task.id],
  );

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // The surface owns the keyboard while open; Esc is Keep working.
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

  // Focus lands on the surface, so Tab starts at Keep working.
  useEffect(() => {
    surface.current?.focus();
  }, []);

  const act = (kind: "accept" | "discard", acceptOverride = false) => {
    setActionError(null);
    setBusy(kind);
    const run =
      kind === "accept" ? onAccept(task.id, acceptOverride) : onDiscard(task.id);
    void Promise.resolve(run)
      .then(() => onClose())
      .catch((cause: unknown) => {
        setActionError(errorMessage(cause));
        setBusy(null);
        // The refusal may be stale state (main moved); re-read the truth.
        void refresh();
      });
  };

  const runGate = () => {
    setActionError(null);
    setGateRunning(true);
    void runStackGate(task.id)
      .then(() => {
        // The gate checkpointed, so the history and the diff both moved.
        void refresh();
      })
      .catch((cause: unknown) => setActionError(errorMessage(cause)))
      .finally(() => setGateRunning(false));
  };

  const hasChanges = diff !== null && diff.files.length > 0;
  const acceptReady = hasChanges && (!gateRequired || gate?.passed === true);
  const acceptHint = !hasChanges
    ? undefined
    : gateRequired && gate === null
      ? "Run the gate first, or accept anyway."
      : gateRequired && gate?.passed !== true
        ? "The gate failed. Re-run it, rewind, or accept anyway."
        : undefined;

  const title = task.prompt.trim().split("\n")[0] ?? "";

  return (
    <div
      className="evidence"
      role="dialog"
      aria-modal="true"
      aria-label={`Review — ${title}`}
      tabIndex={-1}
      ref={surface}
    >
      <header className="evidence__bar">
        <div className="evidence__bar-row">
          <button type="button" className="ev-btn" onClick={onClose}>
            ← Keep working
          </button>
          <h2 className="evidence__title" title={task.prompt}>
            {title}
          </h2>
          <span className="evidence__branch">{task.branch}</span>
          <span className="evidence__spacer" />
          <span className="evidence__verdict" data-verdict={verdict.kind}>
            {verdict.word}
          </span>
          <button
            type="button"
            className="ev-btn"
            disabled={busy !== null}
            onClick={() => act("discard")}
          >
            {busy === "discard" ? "Discarding…" : "Discard"}
          </button>
          {gateRequired && hasChanges && gate?.passed !== true ? (
            <button
              type="button"
              className="ev-btn"
              disabled={busy !== null || gateRunning}
              title="Lands without a green gate. Recorded on the task and in the history."
              onClick={() => act("accept", true)}
            >
              {busy === "accept" ? "Accepting…" : "Accept anyway"}
            </button>
          ) : null}
          <button
            type="button"
            className="ev-btn ev-btn--primary"
            disabled={busy !== null || gateRunning || !acceptReady}
            title={acceptHint}
            onClick={() => act("accept")}
          >
            {busy === "accept" ? "Accepting…" : "Accept"}
          </button>
        </div>

        <div className="evidence__bar-row evidence__gate">
          <button
            type="button"
            className="ev-btn ev-btn--quiet"
            disabled={gateRunning || busy !== null || !gateRequired}
            title={
              gateRequired
                ? undefined
                : "No gate is configured. Add [gate] commands to proofstack.toml."
            }
            onClick={runGate}
          >
            {gateRunning
              ? "Verifying…"
              : gate === null
                ? "Run gate"
                : "Re-run gate"}
          </button>
          {gateRequired ? (
            (gate?.checks ?? gateNames.map(() => null)).map(
              (check, index) => {
                const name = check?.name ?? gateNames[index];
                const status = check?.status ?? "pending";
                return (
                  <button
                    key={name}
                    type="button"
                    className="evgate-chip"
                    data-status={status}
                    data-open={openCheck === name}
                    disabled={check === null}
                    onClick={() =>
                      setOpenCheck((current) =>
                        current === name ? null : name,
                      )
                    }
                  >
                    <span className="evgate-chip__glyph" aria-hidden="true">
                      {CHECK_GLYPHS[status] ?? "·"}
                    </span>
                    {name}
                    {check !== null && check.durationMs > 0 ? (
                      <span className="evgate-chip__time">
                        {(check.durationMs / 1000).toFixed(1)}s
                      </span>
                    ) : null}
                  </button>
                );
              },
            )
          ) : (
            <span className="evidence__gate-none">
              No gate configured — this attempt can land unverified.
            </span>
          )}
        </div>
        {(() => {
          const open =
            gate?.checks.find((check) => check.name === openCheck) ?? null;
          return open !== null ? (
            <div className="evgate-out" role="log" aria-label={`${open.name} output`}>
              <p className="evgate-out__summary">{open.summary}</p>
              {open.outputTail.length > 0 ? (
                <pre className="evgate-out__text">{open.outputTail}</pre>
              ) : null}
            </div>
          ) : null;
        })()}
        <div className="evidence__bar-row evidence__bar-row--figures">
          <span className="evidence__figures">
            {diff === null ? "Reading the diff…" : diffHeadline(diff.files.length, diff.additions, diff.deletions)}
          </span>
          <span className="evidence__spacer" />
          {asOf !== null ? (
            <span className="evidence__asof">as of {clock(asOf)}</span>
          ) : null}
          <button
            type="button"
            className="ev-btn ev-btn--quiet"
            onClick={() => void refresh()}
          >
            Refresh
          </button>
        </div>
        {actionError !== null ? (
          <p className="evidence__error" role="alert">
            {actionError}
          </p>
        ) : null}
      </header>

      <div className="evidence__scroll">
        {loadError !== null ? (
          <p className="evidence__error" role="alert">
            {loadError}
          </p>
        ) : (
          <div className="evidence__body">
            <div className="evidence__main">
              {diff === null ? null : diff.files.length === 0 ? (
                <div className="evidence__empty">
                  <p>The agent hasn't changed anything yet.</p>
                  <p className="evidence__empty-hint">
                    Keep working, or discard the attempt.
                  </p>
                </div>
              ) : (
                <>
                  {diff.truncated ? (
                    <p className="evfile__note" role="status">
                      More files changed than this surface lists. The count
                      above is what it shows, not everything there is.
                    </p>
                  ) : null}
                  {diff.files.map((file) => (
                    <FileSection key={file.path} file={file} />
                  ))}
                </>
              )}
            </div>

            {history !== null ? (
              <aside className="evidence__rail" aria-label="History">
                <div className="evidence__rail-head">
                  <h3 className="evidence__rail-title">History</h3>
                  <button
                    type="button"
                    className="ev-btn ev-btn--quiet"
                    disabled={busy !== null || !history.dirty}
                    title={
                      history.dirty
                        ? undefined
                        : "Nothing has changed since the last checkpoint"
                    }
                    onClick={() =>
                      void reshape(
                        checkpointStackTask(task.id, "Manual checkpoint"),
                      )
                    }
                  >
                    Checkpoint now
                  </button>
                </div>
                {history.dirty ? (
                  <p className="evidence__rail-dirty">
                    Changes since the last checkpoint
                  </p>
                ) : null}
                <ol className="evhistory">
                  {history.checkpoints.map((checkpoint, index) => {
                    const durations = runDurations(
                      history.checkpoints,
                      asOf ?? Date.now(),
                    );
                    return (
                      <li
                        key={checkpoint.commit}
                        className="evhistory__row"
                        data-head={checkpoint.isHead}
                      >
                        <div className="evhistory__text">
                          <span className="evhistory__label">
                            {checkpointTitle(checkpoint.subject)}
                          </span>
                          <span className="evhistory__meta">
                            {relativeAge(asOf ?? Date.now(), checkpoint.at)}
                            {" · "}
                            {formatDuration(durations[index])}
                            {checkpoint.isHead ? " · current" : ""}
                          </span>
                        </div>
                        {checkpoint.isHead ? null : (
                          <button
                            type="button"
                            className="ev-btn ev-btn--quiet"
                            disabled={busy !== null}
                            onClick={() =>
                              void reshape(
                                rewindStackTask(task.id, checkpoint.commit),
                              )
                            }
                          >
                            Rewind
                          </button>
                        )}
                      </li>
                    );
                  })}
                </ol>
                <p className="evidence__rail-hint">
                  Rewinding checkpoints the state it leaves, so a rewind can be
                  rewound.
                </p>
              </aside>
            ) : null}
          </div>
        )}
      </div>
    </div>
  );
}
