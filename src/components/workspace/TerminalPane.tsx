import { useEffect, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";
import { SessionTerminal } from "./SessionTerminal";
import { AgentIcon } from "../AgentIcon";
import { FolderIcon, TrashIcon } from "../Icons";
import {
  PANE_STATE_LABELS,
  TERMINAL_ROLE_LABELS,
  UNASSIGNED_LABEL,
  terminalRuntimeLabel,
  type PaneStartAvailability,
  type TerminalRole,
} from "../../workspace/setup";
import { directoryName } from "../../workspace/session";
import type { RuntimeSessionsApi } from "../../workspace/useRuntimeSessions";
import type {
  ProjectRecord,
  RuntimeDetection,
  StackTaskRecord,
  TerminalConfiguration,
} from "../../types";

type TerminalPaneProps = {
  terminal: TerminalConfiguration;
  columnSpan?: number;
  project: ProjectRecord;
  runtimes: RuntimeDetection[] | null;
  runtime: RuntimeSessionsApi;
  /** This pane's open task attempt, when it has one. */
  task: StackTaskRecord | null;
  taskStarting: boolean;
  taskError: string | null;
  /** The most recent discard anywhere, offered for undo for ten seconds. */
  undo: { task: StackTaskRecord; at: number } | null;
  /** Computed once by the grid, so the pane and the status area never disagree. */
  availability: PaneStartAvailability;
  maximized: boolean;
  /** True for about a second after a jump-to-pane landed here. */
  flashing: boolean;
  /** True while this pane's header is being dragged to swap with another. */
  dragging?: boolean;
  /** True while a dragged pane is hovering this one as the swap target. */
  dropTarget?: boolean;
  onToggleMaximize: () => void;
  onDragStart?: (event: PointerEvent<HTMLElement>, terminalId: string) => void;
  onMoveTerminal?: (terminalId: string, direction: "left" | "right" | "up" | "down") => void;
  onDelete?: () => Promise<string | null>;
  onRequestStart: (terminal: TerminalConfiguration) => void;
  onDiscardTask: (taskId: string) => void;
  onRestoreTask: (taskId: string) => void;
  onReviewTask: (task: StackTaskRecord) => void;
  /**
   * Opens the folder picker for this pane's own starting folder and saves the
   * choice. Returns Rust's refusal message, or null when the folder is saved.
   * Applies to the pane's next session — one already running keeps its folder.
   */
  onPickPaneDir: (
    terminalConfigurationId: string,
    currentDir: string,
  ) => Promise<string | null>;
  /** Returns this pane to the project root. */
  onResetPaneDir: (terminalConfigurationId: string) => Promise<string | null>;
};

/** "Preparing worktree — 12s" while copy, link and setup run. */
function PreparingTask({ task }: { task: StackTaskRecord }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => { if (!document.hidden) setNow(Date.now()); }, 1_000);
    return () => clearInterval(timer);
  }, []);
  const seconds = Math.max(0, Math.floor((now - task.createdAt) / 1000));
  return (
    <div className="tpane__prep" role="status">
      <p className="tpane__prep-line">
        Preparing worktree — <span className="mono">{seconds}s</span>
      </p>
      <p className="tpane__reason">
        Branch <span className="mono">{task.branch}</span>
        {task.port !== null ? (
          <>
            {" · port "}
            <span className="mono">{task.port}</span>
          </>
        ) : null}
      </p>
    </div>
  );
}

function DeleteTerminalButton({ onDelete }: { onDelete: () => void }) {
  return (
    <button
      type="button"
      className="pane-btn pane-btn--icon"
      data-danger="true"
      aria-label="Remove terminal from workspace"
      title="Remove terminal from workspace"
      onClick={onDelete}
    >
      <TrashIcon size={13} />
    </button>
  );
}

/**
 * One pane of a saved workspace grid.
 *
 * The pane owns its session and finds it by its own terminal id — never by
 * asking which session happens to be running. Another terminal running is not
 * a reason this one cannot start; only capacity, readiness, or its own live
 * session are.
 *
 * Every workspace pane is a terminal surface. Chat conversations live in the
 * separate Agent product rather than replacing a code workspace pane.
 */
export function TerminalPane({
  terminal,
  columnSpan,
  project,
  runtimes,
  runtime,
  task,
  taskStarting,
  taskError,
  undo,
  availability,
  maximized,
  flashing,
  dragging = false,
  dropTarget = false,
  onToggleMaximize,
  onDragStart,
  onMoveTerminal,
  onDelete,
  onRequestStart,
  onDiscardTask,
  onRestoreTask,
  onReviewTask,
  onPickPaneDir,
  onResetPaneDir,
}: TerminalPaneProps) {
  // This pane's own session. Two panes never read the same entry.
  const session = runtime.byTerminal[terminal.id] ?? null;
  const starting = runtime.starting[terminal.id] === true;
  const error = runtime.errors[terminal.id] ?? null;
  // A refusal from the folder picker's save path belongs to this pane alone.
  // Cleared the next time the user asks for a folder: an error that outlives
  // the action that produced it reads as a state the pane is stuck in.
  const [dirError, setDirError] = useState<string | null>(null);
  const [deleteError, setDeleteError] = useState<string | null>(null);

  const requestDelete = () => {
    if (onDelete === undefined) return;
    setDeleteError(null);
    void onDelete().then((error) => {
      if (error !== null) setDeleteError(error);
    });
  };

  const paneDir = terminal.workingDir ?? project.canonicalPath;

  const handlePickDir = () => {
    setDirError(null);
    void onPickPaneDir(terminal.id, paneDir).then((refusal) => {
      if (refusal !== null) setDirError(refusal);
    });
  };

  const handleResetDir = () => {
    setDirError(null);
    void onResetPaneDir(terminal.id).then((refusal) => {
      if (refusal !== null) setDirError(refusal);
    });
  };

  // Undo is offered where the discard happened, while its window lasts.
  const undoHere =
    undo !== null && undo.task.terminalConfigurationId === terminal.id
      ? undo.task
      : null;

  const showTerminal =
    session !== null &&
    (availability.state === "running" ||
      availability.state === "starting" ||
      availability.state === "stopping" ||
      availability.state === "ended" ||
      availability.state === "failed") &&
    session.startedAt !== null;

  const runtimeLabel = terminalRuntimeLabel(terminal, runtimes);

  const handlePointerDown = (event: PointerEvent<HTMLElement>) => {
    if (onDragStart === undefined || event.button !== 0) return;
    const target = event.target;
    if (!(target instanceof Element) || !target.closest(".term-bar, .tpane__drag-bar")) return;
    if (target.closest(".term-more__menu, [role='dialog']")) return;
    if (target.closest("button, a, input, select, textarea, [contenteditable]")) {
      if (!target.closest(".tpane__drag-grip")) return;
    }
    onDragStart(event, terminal.id);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (onMoveTerminal === undefined || !(event.target instanceof Element)) return;
    if (!event.target.closest(".tpane__drag-grip")) return;
    const direction = {
      ArrowLeft: "left",
      ArrowRight: "right",
      ArrowUp: "up",
      ArrowDown: "down",
    }[event.key];
    if (direction === undefined) return;
    event.preventDefault();
    onMoveTerminal(terminal.id, direction as "left" | "right" | "up" | "down");
  };

  return (
    <section
      className="tpane"
      style={
        columnSpan === undefined
          ? undefined
          : ({ gridColumn: `span ${columnSpan}` } satisfies CSSProperties)
      }
      data-flash={flashing}
      data-running={availability.state === "running"}
      data-assigned={terminal.runtimeId !== null}
      data-state={availability.state}
      data-terminal-id={terminal.id}
      data-dragging={dragging}
      data-drop-target={dropTarget}
      aria-label={`${terminal.displayName} — ${runtimeLabel}`}
      onPointerDown={handlePointerDown}
      onKeyDown={handleKeyDown}
    >
      {deleteError !== null ? (
        <p className="tpane__delete-error" role="alert">
          {deleteError}
        </p>
      ) : null}
      {!showTerminal && onDragStart !== undefined ? (
        <div className="tpane__drag-bar">
          <button type="button" className="tpane__drag-grip" aria-label={`Move ${terminal.displayName}; drag its header onto another pane to swap their places, or use arrow keys to swap`} title="Drag this header onto another pane to swap their places">
            <span aria-hidden="true">⠿</span>
          </button>
          <span className="tpane__drag-name">{terminal.displayName}</span>
        </div>
      ) : null}
      {showTerminal && session !== null ? (
        <SessionTerminal
          session={session}
          runtime={runtime}
          runtimes={runtimes}
          task={task}
          onReview={task !== null ? () => onReviewTask(task) : undefined}
          terminalKey={terminal.id}
          name={terminal.displayName}
          identity={[
            terminal.displayName,
            terminal.role === null
              ? null
              : (TERMINAL_ROLE_LABELS[terminal.role as TerminalRole] ??
                terminal.role),
            runtimeLabel,
            PANE_STATE_LABELS[availability.state],
          ]
            .filter((part) => part !== null)
            .join(" · ")}
          label={`${session.runtimeName} terminal for ${project.name} in ${terminal.displayName}`}
          maximized={maximized}
          onToggleMaximize={onToggleMaximize}
          movable={onDragStart !== undefined}
          onDelete={onDelete === undefined ? undefined : requestDelete}
          onStartNew={
            availability.enabled ? () => onRequestStart(terminal) : null
          }
          startDisabled={!availability.enabled || starting}
          startHint={availability.reason}
        />
      ) : task !== null && (task.status === "preparing" || taskStarting) ? (
        <div className="tpane__body">
          {onDelete !== undefined ? (
            <DeleteTerminalButton onDelete={requestDelete} />
          ) : null}
          <PreparingTask task={task} />
        </div>
      ) : task !== null && task.status === "idle" ? (
        <div className="tpane__body">
          {onDelete !== undefined ? (
            <DeleteTerminalButton onDelete={requestDelete} />
          ) : null}
          <p className="tpane__runtime">
            Restored attempt on <span className="mono">{task.branch}</span>
          </p>
          <button
            type="button"
            className="tpane__start tpane__start--task"
            onClick={() => onReviewTask(task)}
          >
            Review
          </button>
          <button
            type="button"
            className="tpane__start"
            onClick={() => onDiscardTask(task.id)}
          >
            Discard this attempt
          </button>
        </div>
      ) : task !== null && task.status === "failed" ? (
        <div className="tpane__body">
          {onDelete !== undefined ? (
            <DeleteTerminalButton onDelete={requestDelete} />
          ) : null}
          <p className="tpane__error" role="alert">
            {task.setupSummary ?? "The task could not be prepared."}
          </p>
          {task.setupEvidence !== null ? (
            <details className="tpane__evidence">
              <summary>Output</summary>
              <pre className="tpane__evidence-text">{task.setupEvidence}</pre>
            </details>
          ) : null}
          <button
            type="button"
            className="tpane__start"
            onClick={() => onDiscardTask(task.id)}
          >
            Discard this attempt
          </button>
        </div>
      ) : (
        <div className="tpane__body">
          <div className="tpane__actions">
            {onDelete !== undefined ? (
              <DeleteTerminalButton onDelete={requestDelete} />
            ) : null}
          </div>
          {/* A pane with nothing in it yet should read as waiting, not broken. */}
          <span className="tpane__glyph" aria-hidden="true">
            <AgentIcon iconKey={terminal.runtimeId ?? "terminal"} size={17} colored />
          </span>
          <p className="tpane__runtime">
            {terminal.runtimeId === null ? (
              <span className="tpane__unassigned">{UNASSIGNED_LABEL}</span>
            ) : (
              runtimeLabel
            )}
          </p>

          {/* This pane's own starting folder, changeable before a session
              starts too. The same picker and the same Rust checks as the one
              in a running pane's top bar. */}
          {project.folderAccessible ? (
            <span
              className="term-dir"
              data-custom={terminal.workingDir !== null}
            >
              <button
                type="button"
                className="term-dir__chip"
                title={`${paneDir} — click to change the folder this terminal starts in`}
                aria-label={`Change the folder this terminal starts in: ${paneDir}`}
                onClick={handlePickDir}
              >
                <FolderIcon size={11} />
                {directoryName(paneDir)}
              </button>
              {terminal.workingDir !== null ? (
                <button
                  type="button"
                  className="term-dir__reset"
                  title="Next session starts in the project folder"
                  onClick={handleResetDir}
                >
                  reset
                </button>
              ) : null}
            </span>
          ) : null}

          {dirError !== null ? (
            <p className="tpane__error" role="alert">
              {dirError}
            </p>
          ) : null}

          {error !== null || taskError !== null ? (
            <p className="tpane__error" role="alert">
              {error ?? taskError}
            </p>
          ) : null}

          {availability.startable ? (
            <>
              <button
                type="button"
                className="tpane__start"
                disabled={!availability.enabled}
                title={availability.reason ?? undefined}
                onClick={() => onRequestStart(terminal)}
              >
                {starting
                  ? "Starting…"
                  : availability.state === "failed"
                    ? "Retry"
                    : "Start session"}
              </button>
              {availability.reason !== null ? (
                <p className="tpane__reason" role="status">
                  {availability.reason}
                </p>
              ) : null}
            </>
          ) : (
            <p className="tpane__reason">
              Assign a runtime to this pane to give it a session.
            </p>
          )}

          {undoHere !== null ? (
            <p className="tpane__undo" role="status">
              Discarded.
              <button
                type="button"
                className="tpane__undo-btn"
                onClick={() => onRestoreTask(undoHere.id)}
              >
                Undo
              </button>
            </p>
          ) : null}
        </div>
      )}
    </section>
  );
}
