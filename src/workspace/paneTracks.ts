/**
 * Pane track sizes for a saved workspace's grid.
 *
 * The saved workspace supplies the initial grid shape; dragging a terminal can
 * change its displayed columns. How wide each track is drawn is a per-machine
 * preference, so it lives in the webview's own storage beside
 * the command centre's layout and never in the user's project folder.
 *
 * Pure apart from the two read/write helpers, so `node --test` covers the math.
 */

import { resizeTracks } from "./layout.ts";

const STORAGE_KEY = "proofstack.workspace.pane-tracks";

export interface PaneTracks {
  columns: number[];
  rows: number[];
}

/** Equal shares, which is what an unsized grid has always drawn. */
export function evenTracks(count: number): number[] {
  return Array.from({ length: count }, () => 1 / count);
}

/**
 * Stored fractions, or an even split when they cannot be trusted — corrupt
 * storage, or a saved workspace whose row or column count has since changed.
 */
export function normalizeTracks(value: unknown, count: number): number[] {
  if (!Array.isArray(value) || value.length !== count) return evenTracks(count);
  const usable = value.every(
    (entry) => typeof entry === "number" && Number.isFinite(entry) && entry > 0,
  );
  return usable ? (value as number[]) : evenTracks(count);
}

/**
 * `minmax(0, …)` rather than a bare `fr`: a terminal's content must never be
 * what decides a track's width, which is what the fixed template already did.
 */
export function trackTemplate(tracks: number[]): string {
  return tracks.map((fraction) => `minmax(0, ${fraction}fr)`).join(" ");
}

/** Makes the final pane fill the unused columns in a partial last row. */
export function lastPaneColumnSpan(
  paneCount: number,
  columnCount: number,
): number {
  if (paneCount <= 0 || columnCount <= 0) return 1;
  const remainder = paneCount % columnCount;
  return remainder === 0 ? 1 : columnCount - remainder + 1;
}

/**
 * Where the draggable seams sit, as fractions of the axis: one per boundary
 * between two tracks, so a two-column grid has a single seam at 0.5.
 */
export function seams(tracks: number[]): number[] {
  const offsets: number[] = [];
  let total = 0;
  for (const fraction of tracks.slice(0, -1)) {
    total += fraction;
    offsets.push(total);
  }
  return offsets;
}

/** Moves the seam at `index`, keeping the axis summing to 1. */
export function resizePaneTracks(
  tracks: PaneTracks,
  axis: "columns" | "rows",
  index: number,
  delta: number,
): PaneTracks {
  return { ...tracks, [axis]: resizeTracks(tracks[axis], index, delta) };
}

function readStore(): Record<string, unknown> {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (raw === null) return {};
    const parsed: unknown = JSON.parse(raw);
    return typeof parsed === "object" && parsed !== null
      ? (parsed as Record<string, unknown>)
      : {};
  } catch {
    return {};
  }
}

export function readPaneTracks(
  workspaceId: string,
  columns: number,
  rows: number,
): PaneTracks {
  const stored = readStore()[workspaceId] as
    | { columns?: unknown; rows?: unknown }
    | undefined;
  return {
    columns: normalizeTracks(stored?.columns, columns),
    rows: normalizeTracks(stored?.rows, rows),
  };
}

export function writePaneTracks(workspaceId: string, tracks: PaneTracks): void {
  try {
    const store = readStore();
    store[workspaceId] = tracks;
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(store));
  } catch {
    // A size that cannot be saved is a lost preference, not a lost session.
  }
}
