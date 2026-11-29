import { useCallback, useEffect, useMemo, useRef, useState, type PointerEvent } from "react";
import { TerminalPane } from "./TerminalPane";
import { PaneResizeHandle } from "./WorkspaceGrid";
import {
  paneStartAvailability,
  type PaneStartAvailability,
} from "../../workspace/setup";
import {
  readPaneTracks,
  resizePaneTracks,
  seams,
  lastPaneColumnSpan,
  trackTemplate,
  writePaneTracks,
  type PaneTracks,
} from "../../workspace/paneTracks";
import { activeTaskForTerminal } from "../../workspace/useStackTasks";
import {
  swapTerminals,
  type PaneArrangement,
} from "../../workspace/paneArrangement";
import type { StackTasksApi } from "../../workspace/useStackTasks";
import type { RuntimeSessionsApi } from "../../workspace/useRuntimeSessions";
import type {
  ProjectRecord,
  RuntimeDetection,
  StackTaskRecord,
  TerminalConfiguration,
  WorkspaceConfiguration,
} from "../../types";

type TerminalGridProps = {
  configuration: WorkspaceConfiguration;
  project: ProjectRecord;
  runtimes: RuntimeDetection[] | null;
  runtime: RuntimeSessionsApi;
  stack: StackTasksApi;
  /** Set briefly after a jump-to-pane, so the pane is easy to find. */
  flashTerminalId: string | null;
  /** Non-null while one pane has the whole area to itself. */
  maximizedTerminalId: string | null;
  onToggleMaximize: (terminalId: string) => void;
  onDeleteTerminal: (terminal: TerminalConfiguration) => Promise<string | null>;
  onRequestStart: (terminal: TerminalConfiguration) => void;
  onReviewTask: (task: StackTaskRecord) => void;
  /**
   * Opens the folder picker for one pane's own starting folder and saves the
   * choice. Returns Rust's refusal message, or null when the folder is saved.
   */
  onPickPaneDir: (
    terminalConfigurationId: string,
    currentDir: string,
  ) => Promise<string | null>;
  /** Returns one pane to the project root. */
  onResetPaneDir: (terminalConfigurationId: string) => Promise<string | null>;
  arrangement: PaneArrangement;
  /** Resolved column count for the current layout mode. */
  columns: number;
  onArrangementChange: (next: PaneArrangement) => void;
};

type ActiveTerminalDrag = {
  sourceId: string;
  originLabel: string;
  targetId: string | null;
};

/**
 * The saved grid of an Agent Workspace.
 *
 * Every pane is independent: its own session, its own status, its own Start
 * and Stop. The only thing shared is the concurrency limit, and a pane that
 * cannot start because of it says exactly that.
 */
export function TerminalGrid({
  configuration,
  project,
  runtimes,
  runtime,
  stack,
  flashTerminalId,
  maximizedTerminalId,
  onToggleMaximize,
  onDeleteTerminal,
  onRequestStart,
  onReviewTask,
  onPickPaneDir,
  onResetPaneDir,
  arrangement,
  columns,
  onArrangementChange,
}: TerminalGridProps) {
  const maximum = configuration.concurrency.maximumConcurrentSessions;

  // Computed once for the whole grid, so the panes and the status area can
  // never disagree about what is running.
  const availabilities = useMemo(() => {
    const live = configuration.terminals.filter((terminal) => {
      const session = runtime.byTerminal[terminal.id];
      return (
        session !== undefined &&
        (session.status === "running" ||
          session.status === "starting" ||
          session.status === "stopping" ||
          session.status === "preparing")
      );
    }).length;

    const entries: Record<string, PaneStartAvailability> = {};
    for (const terminal of configuration.terminals) {
      entries[terminal.id] = paneStartAvailability({
        terminal,
        projectAccessible: project.folderAccessible,
        runtimes,
        session: runtime.byTerminal[terminal.id] ?? null,
        starting: runtime.starting[terminal.id] === true,
        liveCount: live,
        maximumConcurrent: maximum,
        applicationLiveCount: runtime.capacity?.live,
        applicationMaximum: runtime.capacity?.maximum,
      });
    }
    return entries;
  }, [
    configuration.terminals,
    project.folderAccessible,
    runtimes,
    runtime.byTerminal,
    runtime.starting,
    runtime.capacity,
    maximum,
  ]);

  const maximized =
    maximizedTerminalId === null
      ? null
      : (configuration.terminals.find(
          (terminal) => terminal.id === maximizedTerminalId,
        ) ?? null);

  const terminalIds = configuration.terminals.map((terminal) => terminal.id);
  const [activeDrag, setActiveDrag] = useState<ActiveTerminalDrag | null>(null);
  useEffect(() => {
    setActiveDrag(null);
  }, [configuration.id]);

  const byId = new Map(configuration.terminals.map((terminal) => [terminal.id, terminal]));
  const order = [
    ...arrangement.order.filter((id) => byId.has(id)),
    ...terminalIds.filter((id) => !arrangement.order.includes(id)),
  ];
  const slotCount = maximized === null ? order.length : 1;
  const rows = Math.max(1, Math.ceil(slotCount / columns));
  const visible = maximized === null
    ? order.map((id) => byId.get(id)!)
    : [maximized];

  const moveByKey = (sourceId: string, direction: "left" | "right" | "up" | "down") => {
    if (activeDrag !== null) return;
    const index = order.indexOf(sourceId);
    const offset = direction === "left" ? -1 : direction === "right" ? 1 : direction === "up" ? -columns : columns;
    const targetId = order[index + offset];
    if (targetId === undefined) return;
    onArrangementChange({ ...arrangement, order: swapTerminals(order, sourceId, targetId) });
  };

  const dropAreaRef = useRef<HTMLDivElement>(null);
  const dragCleanup = useRef<(() => void) | null>(null);
  useEffect(() => () => dragCleanup.current?.(), [configuration.id]);

  const startDrag = (event: PointerEvent<HTMLElement>, sourceId: string) => {
    if (maximized !== null || order.length < 2) return;
    dragCleanup.current?.();
    const pointerId = event.pointerId;
    const startX = event.clientX;
    const startY = event.clientY;
    let dragging = false;
    let targetId: string | null = null;
    let identity: HTMLDivElement | null = null;
    const sourceIndex = order.indexOf(sourceId);
    const originLabel = columns === 1
      ? `pane ${sourceIndex + 1} · row ${sourceIndex + 1}`
      : `pane ${sourceIndex + 1} · row ${Math.floor(sourceIndex / columns) + 1}, column ${sourceIndex % columns + 1}`;
    const sourceName = byId.get(sourceId)?.displayName ?? "Terminal";

    const setTarget = (next: string | null) => {
      if (targetId === next) return;
      targetId = next;
      setActiveDrag((current) => current?.sourceId === sourceId
        ? { ...current, targetId: next }
        : current);
    };
    const cleanup = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", drop);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("blur", cancel);
      window.removeEventListener("keydown", cancelOnEscape);
      targetId = null;
      identity?.remove();
      setActiveDrag(null);
      document.body.classList.remove("is-dragging-terminal");
      dragCleanup.current = null;
    };
    const cancelOnEscape = (key: globalThis.KeyboardEvent) => {
      if (key.key === "Escape") cleanup();
    };
    const cancel = () => cleanup();
    const move = (moved: globalThis.PointerEvent) => {
      if (moved.pointerId !== pointerId) return;
      if (!dragging && Math.hypot(moved.clientX - startX, moved.clientY - startY) < 6) return;
      if (!dragging) {
        dragging = true;
        setActiveDrag({ sourceId, originLabel, targetId: null });
        identity = document.createElement("div");
        identity.className = "terminal-drag-identity";
        identity.setAttribute("role", "status");
        identity.textContent = `Swap ${sourceName} · from ${originLabel}`;
        identity.style.position = "fixed";
        identity.style.left = `${Math.max(12, moved.clientX + 14)}px`;
        identity.style.top = `${Math.max(12, moved.clientY + 14)}px`;
        document.body.appendChild(identity);
        document.body.classList.add("is-dragging-terminal");
      }
      moved.preventDefault();
      if (identity !== null) {
        const left = Math.min(moved.clientX + 14, window.innerWidth - identity.offsetWidth - 12);
        const top = Math.min(moved.clientY + 14, window.innerHeight - identity.offsetHeight - 12);
        identity.style.left = `${Math.max(12, left)}px`;
        identity.style.top = `${Math.max(12, top)}px`;
      }
      const hit = document.elementFromPoint(moved.clientX, moved.clientY);
      const hitElement = hit instanceof Element ? hit : null;
      const dropArea = dropAreaRef.current;
      if (hitElement === null || dropArea === null || !dropArea.contains(hitElement)) {
        setTarget(null);
        return;
      }
      const pane = hitElement.closest<HTMLElement>(".tpane[data-terminal-id]");
      const hitId = pane?.dataset.terminalId;
      if (hitId === undefined) return;
      if (hitId === sourceId) {
        setTarget(null);
        return;
      }
      setTarget(hitId);
    };
    const drop = (released: globalThis.PointerEvent) => {
      if (released.pointerId !== pointerId) return;
      const swapWith = dragging ? targetId : null;
      cleanup();
      if (swapWith === null) return;
      onArrangementChange({
        ...arrangement,
        order: swapTerminals(order, sourceId, swapWith),
      });
    };

    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", drop);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("blur", cancel);
    window.addEventListener("keydown", cancelOnEscape);
    dragCleanup.current = cleanup;
  };

  // The workspace supplies the initial shape. The titlebar button can change
  // its columns; track sizes stay a separate per-workspace preference.
  const [tracks, setTracks] = useState<PaneTracks>(() =>
    readPaneTracks(configuration.id, columns, rows),
  );
  useEffect(() => {
    setTracks(readPaneTracks(configuration.id, columns, rows));
  }, [configuration.id, columns, rows]);
  const shownTracks = tracks.columns.length === columns && tracks.rows.length === rows
    ? tracks
    : readPaneTracks(configuration.id, columns, rows);

  const resize = useCallback(
    (axis: "columns" | "rows") => (index: number, delta: number) => {
      setTracks((current) => {
        const next = resizePaneTracks(current, axis, index, delta);
        writePaneTracks(configuration.id, next);
        return next;
      });
    },
    [configuration.id],
  );
  const resizeColumn = useMemo(() => resize("columns"), [resize]);
  const resizeRow = useMemo(() => resize("rows"), [resize]);
  const finalPaneColumnSpan =
    maximized === null ? lastPaneColumnSpan(slotCount, columns) : 1;
  const occupiedRows = Math.min(rows, Math.ceil(slotCount / columns));
  const finalRowRemainder = slotCount % columns;
  // When the last pane spans the remainder of a partial row, seams that fall
  // inside that span only exist above the final row. Other seams remain valid
  // for the entire occupied grid.
  const finalPaneStartColumn =
    finalRowRemainder === 0 ? columns : finalRowRemainder - 1;

  return (
    <div ref={dropAreaRef} className="tgrid-wrap">
      <div
        className="tgrid"
        data-maximized={maximized !== null}
        style={
          maximized === null
            ? {
                gridTemplateColumns: trackTemplate(shownTracks.columns),
                gridTemplateRows: trackTemplate(shownTracks.rows),
              }
            : undefined
        }
      >
        {visible.map((terminal) => {
          const itemIndex = order.indexOf(terminal.id);
          const fillsLastSlot = maximized === null
            && itemIndex === slotCount - 1
            && finalPaneColumnSpan > 1;
          return (
            <TerminalPane
              key={terminal.id}
              columnSpan={fillsLastSlot ? finalPaneColumnSpan : undefined}
              terminal={terminal}
              project={project}
              runtimes={runtimes}
              runtime={runtime}
              task={activeTaskForTerminal(stack.tasks, terminal.id)}
              taskStarting={stack.starting[terminal.id] === true}
              taskError={stack.errors[terminal.id] ?? null}
              undo={stack.undo}
              availability={availabilities[terminal.id]}
              flashing={flashTerminalId === terminal.id}
              maximized={maximized !== null}
              dragging={activeDrag?.sourceId === terminal.id}
              dropTarget={activeDrag?.targetId === terminal.id}
              onToggleMaximize={() => onToggleMaximize(terminal.id)}
              onDragStart={maximized === null && visible.length > 1 ? startDrag : undefined}
              onMoveTerminal={maximized === null && visible.length > 1 ? moveByKey : undefined}
              onDelete={
                configuration.terminals.length > 1
                  ? () => onDeleteTerminal(terminal)
                  : undefined
              }
              onRequestStart={onRequestStart}
              onDiscardTask={(taskId) => void stack.discard(taskId)}
              onRestoreTask={(taskId) => void stack.restore(taskId)}
              onReviewTask={onReviewTask}
              onPickPaneDir={onPickPaneDir}
              onResetPaneDir={onResetPaneDir}
            />
          );
        })}
      </div>

      {/* The seams, as an overlay over the hairlines the panes already share.
          They are not grid tracks: a gutter track would widen the one-pixel
          seam into a rule, and an explicitly placed handle would occupy the
          cells the panes are auto-placed into. A maximized pane has no seams. */}
      {maximized === null && (columns > 1 || rows > 1) ? (
        <div
          className="tgrid__seams"
          style={{
            gridTemplateColumns: trackTemplate(shownTracks.columns),
            gridTemplateRows: trackTemplate(shownTracks.rows),
          }}
        >
          {seams(shownTracks.columns).map((_, index) => {
            const fillsFinalRow = index < finalPaneStartColumn;
            const rowEnd = fillsFinalRow ? occupiedRows + 1 : occupiedRows;
            if (rowEnd <= 1) return null;

            return (
              <PaneResizeHandle
                key={`column-${index}`}
                orientation="vertical"
                index={index}
                label={`Resize pane column ${index + 1}`}
                value={shownTracks.columns.slice(0, index + 1).reduce((sum, size) => sum + size, 0)}
                onResize={resizeColumn}
                style={{
                  gridColumn: index + 1,
                  gridRow: `1 / ${rowEnd}`,
                }}
              />
            );
          })}
          {seams(shownTracks.rows)
            .slice(0, Math.max(0, occupiedRows - 1))
            .map((_, index) => (
              <PaneResizeHandle
                key={`row-${index}`}
                orientation="horizontal"
                index={index}
                label={`Resize pane row ${index + 1}`}
                value={shownTracks.rows.slice(0, index + 1).reduce((sum, size) => sum + size, 0)}
                onResize={resizeRow}
                style={{
                  gridColumn: "1 / -1",
                  gridRow: index + 1,
                }}
              />
            ))}
        </div>
      ) : null}
    </div>
  );
}
