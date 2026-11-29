/** The visual order of saved workspace terminals. Session identity stays on the terminal id. */
const STORAGE_KEY = "proofstack.workspace.pane-arrangement";

/** How the grid is shaped. Drag only swaps panes; this is what the titlebar button cycles. */
export type PaneLayoutMode = "row" | "grid";

export interface PaneArrangement {
  order: string[];
  /** Null follows the saved workspace shape. Otherwise use this many columns. */
  columns: number | null;
  /** Null until the titlebar button writes an explicit choice. */
  layoutMode: PaneLayoutMode | null;
}

export function isPaneLayoutMode(value: unknown): value is PaneLayoutMode {
  return value === "row" || value === "grid";
}

/** Compact wrap: stacked pair, 2×2-class grids, then 3- and 4-column wraps. */
export function gridColumnsFor(count: number): number {
  if (count <= 2) return 1;
  if (count <= 4) return 2;
  if (count <= 6) return 3;
  return 4;
}

/** Every pane in one row. */
export function rowColumnsFor(count: number): number {
  return Math.max(1, count);
}

export function columnsForLayout(mode: PaneLayoutMode, count: number): number {
  return mode === "row" ? rowColumnsFor(count) : gridColumnsFor(count);
}

export function cyclePaneLayout(mode: PaneLayoutMode): PaneLayoutMode {
  return mode === "row" ? "grid" : "row";
}

export function inferLayoutMode(
  columns: number | null,
  count: number,
  workspaceColumns: number,
): PaneLayoutMode {
  if (count <= 1) return "grid";
  const effective = columns ?? workspaceColumns;
  return effective === count ? "row" : "grid";
}

export function resolvedPaneColumns(
  arrangement: PaneArrangement,
  count: number,
  workspaceColumns: number,
): number {
  if (arrangement.layoutMode !== null) {
    return columnsForLayout(arrangement.layoutMode, count);
  }
  const columns = arrangement.columns ?? workspaceColumns;
  return Math.min(Math.max(1, columns), Math.max(1, count));
}

/** Short name for the layout the next click will produce. */
export function paneLayoutLabel(mode: PaneLayoutMode, count: number): string {
  if (mode === "row") {
    if (count === 2) return "two columns";
    if (count === 3) return "three columns";
    if (count === 4) return "four columns";
    return `${count} columns`;
  }
  if (count === 2) return "stacked";
  if (count === 3) return "two on top, one below";
  if (count === 4) return "2×2 grid";
  return "grid";
}

function readStore(): Record<string, unknown> {
  try {
    const value: unknown = JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? "{}");
    return value !== null && typeof value === "object" && !Array.isArray(value)
      ? value as Record<string, unknown>
      : {};
  } catch {
    return {};
  }
}

export function parsePaneArrangement(value: unknown, terminalIds: string[]): PaneArrangement {
  const saved = value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : {};
  const valid = new Set(terminalIds);
  const order = Array.isArray(saved.order)
    ? saved.order.filter((id): id is string => typeof id === "string" && valid.delete(id))
    : [];
  const layoutMode = isPaneLayoutMode(saved.layoutMode) ? saved.layoutMode : null;
  const count = terminalIds.length;
  return {
    order: [...order, ...terminalIds.filter((id) => valid.has(id))],
    columns: layoutMode !== null
      ? columnsForLayout(layoutMode, count)
      : typeof saved.columns === "number" && Number.isInteger(saved.columns)
        && saved.columns >= 1 && saved.columns <= count
        ? saved.columns
        // Read the two-pane preference written by the first drag implementation.
        : count === 2 && saved.orientation === "horizontal" ? 2
        : count === 2 && saved.orientation === "vertical" ? 1
        : null,
    layoutMode,
  };
}

export function readPaneArrangement(workspaceId: string, terminalIds: string[]): PaneArrangement {
  return parsePaneArrangement(readStore()[workspaceId], terminalIds);
}

export function writePaneArrangement(workspaceId: string, arrangement: PaneArrangement): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify({
      ...readStore(),
      [workspaceId]: arrangement,
    }));
  } catch {
    // A missing layout preference must never affect a running session.
  }
}

/** Place a terminal immediately beside the target, shifting the other slots. */
export function moveTerminal(
  order: string[],
  sourceId: string,
  targetId: string,
  before: boolean,
): string[] {
  const source = order.indexOf(sourceId);
  const target = order.indexOf(targetId);
  if (source < 0 || target < 0 || source === target) return order;
  const next = order.filter((id) => id !== sourceId);
  const targetNow = next.indexOf(targetId);
  next.splice(targetNow + (before ? 0 : 1), 0, sourceId);
  return next;
}

/** Exchange two grid slots without shifting unrelated running terminals. */
export function swapTerminals(order: string[], sourceId: string, targetId: string): string[] {
  const source = order.indexOf(sourceId);
  const target = order.indexOf(targetId);
  if (source < 0 || target < 0 || source === target) return order;
  const next = [...order];
  [next[source], next[target]] = [next[target], next[source]];
  return next;
}
