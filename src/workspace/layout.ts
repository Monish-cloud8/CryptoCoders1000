/**
 * Workspace layout: the pane grid's sizes and collapsed state.
 *
 * Pure and dependency-free so it can be unit tested with `node --test`.
 * Persistence lives in FlagForge AI's own app storage (see `useWorkspaceLayout`)
 * and never touches a user's project folder.
 */

/** Bumped whenever the stored shape changes. Older records fall back safely. */
export const WORKSPACE_LAYOUT_VERSION = 1;

export type PaneId =
  "task" | "planner" | "proof" | "builder" | "tester" | "reviewer";

/**
 * How the pane area is shown. `terminal-focus` gives the whole area to a
 * running session; it is deliberately not persisted, so a restart never opens
 * into a focused terminal that no longer exists.
 */
export type WorkspaceDisplayMode = "grid" | "terminal-focus";

/** Row-major pane placement. Stable ids: layout records key off these. */
export const PANE_GRID: ReadonlyArray<ReadonlyArray<PaneId>> = [
  ["task", "planner", "proof"],
  ["builder", "tester", "reviewer"],
];

export const PANE_IDS: ReadonlyArray<PaneId> = PANE_GRID.flat();

/** No track may be squeezed past this fraction of the axis. */
const MIN_TRACK = 0.14;

/** The dock's surfaces. The terminals stay on screen beside whichever shows. */
export type DockTab =
  | "code"
  | "browser"
  | "canvas"
  | "simulator"
  | "dashboard";

export const DOCK_TABS: ReadonlyArray<DockTab> = [
  "code",
  "browser",
  "canvas",
  "simulator",
  "dashboard",
];

/** The dock may not squeeze the terminals below roughly a quarter of the area. */
const MIN_DOCK = 0.24;
const MAX_DOCK = 0.72;

export interface WorkspaceLayout {
  version: number;
  /** Column fractions, left to right. Always `PANE_GRID[0].length` long. */
  columns: number[];
  /** Row fractions, top to bottom. Always `PANE_GRID.length` long. */
  rows: number[];
  collapsed: PaneId[];
  focusedPaneId: PaneId | null;
  sidebarCollapsed: boolean;
  intelligenceDrawerOpen: boolean;
  dockOpen: boolean;
  dockTab: DockTab;
  /** Fraction of the workspace area the dock takes. */
  dockWidth: number;
  /** The shell's right-hand file rail. Follows the workspace when open. */
  fileRailOpen: boolean;
}

export function defaultLayout(): WorkspaceLayout {
  return {
    version: WORKSPACE_LAYOUT_VERSION,
    columns: [0.3, 0.4, 0.3],
    rows: [0.56, 0.44],
    collapsed: [],
    focusedPaneId: null,
    sidebarCollapsed: false,
    intelligenceDrawerOpen: false,
    // Closed by default: a workspace opens on its terminals, and the dock is
    // something you reach for rather than something that greets you.
    dockOpen: false,
    dockTab: "dashboard",
    dockWidth: 0.42,
    // Closed by default for the same reason the dock is: the app opens on the
    // work, and a file list is something you reach for.
    fileRailOpen: false,
  };
}

function isDockTab(value: unknown): value is DockTab {
  return typeof value === "string" && (DOCK_TABS as string[]).includes(value);
}

/** Keeps the dock inside its bounds however the stored number got there. */
export function clampDockWidth(value: number): number {
  if (!Number.isFinite(value)) return defaultLayout().dockWidth;
  return Math.min(MAX_DOCK, Math.max(MIN_DOCK, value));
}

function isPaneId(value: unknown): value is PaneId {
  return typeof value === "string" && (PANE_IDS as string[]).includes(value);
}

/** Finite, positive tracks of the expected length, rescaled to sum to 1. */
function readTracks(value: unknown, expected: number): number[] | null {
  if (!Array.isArray(value) || value.length !== expected) return null;
  const tracks = value.map((entry) =>
    typeof entry === "number" && Number.isFinite(entry) && entry > 0
      ? entry
      : NaN,
  );
  if (tracks.some(Number.isNaN)) return null;

  const total = tracks.reduce((sum, entry) => sum + entry, 0);
  if (total <= 0) return null;
  return clampTracks(tracks.map((entry) => entry / total));
}

/** Keeps every track at or above `MIN_TRACK` while the axis still sums to 1. */
function clampTracks(tracks: number[]): number[] {
  const floor = Math.min(MIN_TRACK, 1 / tracks.length);
  const clamped = tracks.map((entry) => Math.max(entry, floor));
  const total = clamped.reduce((sum, entry) => sum + entry, 0);
  return clamped.map((entry) => entry / total);
}

/**
 * Reads a stored layout. Anything unreadable, from a different version or
 * structurally wrong falls back to the defaults rather than breaking the
 * workspace — a bad record must never cost the user their panes.
 */
export function parseLayout(raw: string | null | undefined): WorkspaceLayout {
  const fallback = defaultLayout();
  if (typeof raw !== "string" || raw.trim() === "") return fallback;

  let candidate: unknown;
  try {
    candidate = JSON.parse(raw);
  } catch {
    return fallback;
  }

  if (typeof candidate !== "object" || candidate === null) return fallback;
  const record = candidate as Record<string, unknown>;

  // A future version is not something this build knows how to read. A migration
  // for a past version would be added here.
  if (record.version !== WORKSPACE_LAYOUT_VERSION) return fallback;

  const columns = readTracks(record.columns, PANE_GRID[0].length);
  const rows = readTracks(record.rows, PANE_GRID.length);

  const collapsed = Array.isArray(record.collapsed)
    ? Array.from(new Set(record.collapsed.filter(isPaneId)))
    : fallback.collapsed;

  return {
    version: WORKSPACE_LAYOUT_VERSION,
    columns: columns ?? fallback.columns,
    rows: rows ?? fallback.rows,
    collapsed,
    focusedPaneId: isPaneId(record.focusedPaneId) ? record.focusedPaneId : null,
    sidebarCollapsed:
      typeof record.sidebarCollapsed === "boolean"
        ? record.sidebarCollapsed
        : fallback.sidebarCollapsed,
    intelligenceDrawerOpen:
      typeof record.intelligenceDrawerOpen === "boolean"
        ? record.intelligenceDrawerOpen
        : fallback.intelligenceDrawerOpen,
    // Read defensively rather than behind a version bump: a layout saved
    // before the dock existed simply gets the dock's defaults, and keeps the
    // pane sizes its owner chose.
    dockOpen:
      typeof record.dockOpen === "boolean" ? record.dockOpen : fallback.dockOpen,
    dockTab: isDockTab(record.dockTab) ? record.dockTab : fallback.dockTab,
    dockWidth:
      typeof record.dockWidth === "number"
        ? clampDockWidth(record.dockWidth)
        : fallback.dockWidth,
    fileRailOpen:
      typeof record.fileRailOpen === "boolean"
        ? record.fileRailOpen
        : fallback.fileRailOpen,
  };
}

export function serializeLayout(layout: WorkspaceLayout): string {
  return JSON.stringify(layout);
}

/**
 * Moves `delta` (a fraction of the whole axis) across the divider after
 * `index`, leaving every other track alone and the axis summing to 1.
 */
export function resizeTracks(
  tracks: number[],
  index: number,
  delta: number,
): number[] {
  if (index < 0 || index >= tracks.length - 1) return tracks;

  const before = tracks[index];
  const after = tracks[index + 1];
  const floor = Math.min(MIN_TRACK, (before + after) / 2);
  const shift = Math.min(Math.max(delta, floor - before), after - floor);

  const next = [...tracks];
  next[index] = before + shift;
  next[index + 1] = after - shift;
  return next;
}

export function isCollapsed(layout: WorkspaceLayout, pane: PaneId): boolean {
  return layout.collapsed.includes(pane);
}

export function toggleCollapsed(
  layout: WorkspaceLayout,
  pane: PaneId,
): WorkspaceLayout {
  return {
    ...layout,
    collapsed: isCollapsed(layout, pane)
      ? layout.collapsed.filter((entry) => entry !== pane)
      : [...layout.collapsed, pane],
  };
}

/** A row whose panes are all collapsed gives its height back to the others. */
export function rowIsCollapsed(
  layout: WorkspaceLayout,
  rowIndex: number,
): boolean {
  const row = PANE_GRID[rowIndex];
  return row !== undefined && row.every((pane) => isCollapsed(layout, pane));
}

/** CSS `grid-template-rows`, with fully collapsed rows shrunk to their headers. */
export function gridTemplateRows(layout: WorkspaceLayout): string {
  return layout.rows
    .map((fraction, index) =>
      rowIsCollapsed(layout, index) ? "auto" : `${fraction}fr`,
    )
    .join(" ");
}

export function gridTemplateColumns(layout: WorkspaceLayout): string {
  return layout.columns.map((fraction) => `${fraction}fr`).join(" ");
}
