import {
  useEffect,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
} from "react";
import {
  PANE_GRID,
  gridTemplateColumns,
  gridTemplateRows,
  type PaneId,
  type WorkspaceLayout,
} from "../../workspace/layout";

/** Below this the grid stacks: three panes side by side stop being readable. */
const STACK_BELOW_PX = 1080;

/** Keyboard resize step, as a fraction of the axis. */
const KEY_STEP = 0.02;

function useStacked(): boolean {
  const query = `(max-width: ${STACK_BELOW_PX - 1}px)`;
  const [stacked, setStacked] = useState(
    () => window.matchMedia(query).matches,
  );

  useEffect(() => {
    const media = window.matchMedia(query);
    const listener = () => setStacked(media.matches);
    media.addEventListener("change", listener);
    listener();
    return () => media.removeEventListener("change", listener);
  }, [query]);

  return stacked;
}

type ResizeHandleProps = {
  orientation: "vertical" | "horizontal";
  index: number;
  label: string;
  value: number;
  /** Delta is a fraction of the axis, so callers never see pixels. */
  onResize: (index: number, delta: number) => void;
  style: CSSProperties;
};

/**
 * One draggable seam. Exported because the saved workspace grid resizes the
 * same way, and two implementations of a pointer drag is one too many.
 */
export function PaneResizeHandle({
  orientation,
  index,
  label,
  value,
  onResize,
  style,
}: ResizeHandleProps) {
  const vertical = orientation === "vertical";

  const handlePointerDown = (event: PointerEvent<HTMLDivElement>) => {
    const container = event.currentTarget.parentElement;
    if (container === null) return;

    const axis = vertical ? container.clientWidth : container.clientHeight;
    if (axis <= 0) return;

    // preventDefault stops the drag selecting text, but it also suppresses the
    // focus a click would normally give — and the handle has to be focusable
    // for the keyboard resize to work.
    event.preventDefault();
    event.currentTarget.focus();
    let last = vertical ? event.clientX : event.clientY;

    const move = (moved: globalThis.PointerEvent) => {
      const now = vertical ? moved.clientX : moved.clientY;
      onResize(index, (now - last) / axis);
      last = now;
    };
    const stop = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", stop);
      document.body.classList.remove("is-resizing");
    };

    document.body.classList.add("is-resizing");
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const back = vertical ? "ArrowLeft" : "ArrowUp";
    const forward = vertical ? "ArrowRight" : "ArrowDown";
    if (event.key !== back && event.key !== forward) return;
    event.preventDefault();
    onResize(index, event.key === back ? -KEY_STEP : KEY_STEP);
  };

  return (
    <div
      className={`pane-resize pane-resize--${orientation}`}
      style={style}
      role="separator"
      tabIndex={0}
      aria-orientation={vertical ? "vertical" : "horizontal"}
      aria-label={label}
      aria-valuenow={Math.round(value * 100)}
      aria-valuemin={0}
      aria-valuemax={100}
      onPointerDown={handlePointerDown}
      onKeyDown={handleKeyDown}
    />
  );
}

type WorkspaceGridProps = {
  layout: WorkspaceLayout;
  onResizeColumn: (index: number, delta: number) => void;
  onResizeRow: (index: number, delta: number) => void;
  /** One rendered pane per id in `PANE_GRID`. */
  panes: Record<PaneId, ReactNode>;
};

/**
 * The pane grid. Real CSS Grid tracks with the dividers as tracks of their own,
 * so no pane is ever positioned absolutely and nothing overlaps.
 *
 * Below `STACK_BELOW_PX` the grid becomes a single scrolling column: every pane
 * stays reachable, and stored sizes are kept for when the window grows again.
 */
export function WorkspaceGrid({
  layout,
  onResizeColumn,
  onResizeRow,
  panes,
}: WorkspaceGridProps) {
  const stacked = useStacked();

  if (stacked) {
    return (
      <div className="wgrid wgrid--stacked">
        {PANE_GRID.flat().map((pane) => (
          <div key={pane} className="wgrid__cell">
            {panes[pane]}
          </div>
        ))}
      </div>
    );
  }

  // Dividers live between the content tracks: `c1 divider c2 divider c3`.
  const columns = gridTemplateColumns(layout)
    .split(" ")
    .join(" var(--divider) ");
  const rows = gridTemplateRows(layout).split(" ").join(" var(--divider) ");

  return (
    <div
      className="wgrid"
      style={{ gridTemplateColumns: columns, gridTemplateRows: rows }}
    >
      {PANE_GRID.map((row, rowIndex) =>
        row.map((pane, columnIndex) => (
          <div
            key={pane}
            className="wgrid__cell"
            style={{
              gridColumn: columnIndex * 2 + 1,
              gridRow: rowIndex * 2 + 1,
            }}
          >
            {panes[pane]}
          </div>
        )),
      )}

      {layout.columns.slice(0, -1).map((_, index) => (
        <PaneResizeHandle
          key={`column-${index}`}
          orientation="vertical"
          index={index}
          label={`Resize column ${index + 1}`}
          value={layout.columns.slice(0, index + 1).reduce((sum, size) => sum + size, 0)}
          onResize={onResizeColumn}
          style={{ gridColumn: index * 2 + 2, gridRow: "1 / -1" }}
        />
      ))}

      {layout.rows.slice(0, -1).map((_, index) => (
        <PaneResizeHandle
          key={`row-${index}`}
          orientation="horizontal"
          index={index}
          label={`Resize row ${index + 1}`}
          value={layout.rows.slice(0, index + 1).reduce((sum, size) => sum + size, 0)}
          onResize={onResizeRow}
          style={{ gridRow: index * 2 + 2, gridColumn: "1 / -1" }}
        />
      ))}
    </div>
  );
}
