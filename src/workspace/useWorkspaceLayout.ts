/**
 * Layout state for the command centre, persisted in FlagForge AI's own storage.
 *
 * ponytail: kept in the webview's local storage, which lives inside the
 * FlagForge AI application container — never in a user's project folder. Move it
 * to a `layout.json` beside `workspace.json` if it ever has to survive a
 * webview data reset or be shared between windows.
 */

import { useCallback, useEffect, useMemo, useState } from "react";
import {
  clampDockWidth,
  defaultLayout,
  parseLayout,
  resizeTracks,
  serializeLayout,
  toggleCollapsed,
  type DockTab,
  type PaneId,
  type WorkspaceLayout,
} from "./layout";
import { isRailed } from "./shell";

const STORAGE_KEY = "proofstack.workspace.layout";

/** Storage can be unavailable or corrupt. Neither may break the workspace. */
function readStoredLayout(): WorkspaceLayout {
  try {
    return parseLayout(window.localStorage.getItem(STORAGE_KEY));
  } catch {
    return defaultLayout();
  }
}

function writeStoredLayout(layout: WorkspaceLayout): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, serializeLayout(layout));
  } catch {
    // A layout that cannot be saved is a lost preference, not a lost project.
  }
}

/** Below this the sidebar is a rail whatever the stored preference says. */
const RAIL_BREAKPOINT = "(max-width: 1000px)";

/**
 * True while the window is too narrow for a full sidebar. Kept out of the
 * stored layout so a brief resize never overwrites what the user chose.
 */
function useNarrowWindow(): boolean {
  const [narrow, setNarrow] = useState(
    () => window.matchMedia?.(RAIL_BREAKPOINT).matches ?? false,
  );

  useEffect(() => {
    const query = window.matchMedia?.(RAIL_BREAKPOINT);
    if (query === undefined) return;
    const onChange = () => setNarrow(query.matches);
    onChange();
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, []);

  return narrow;
}

export interface WorkspaceLayoutApi {
  layout: WorkspaceLayout;
  /**
   * Whether the sidebar is a rail right now — the stored preference or a window
   * too narrow for anything else. The single source of truth for the rail, so
   * its styling lives in one place instead of once per condition.
   */
  railed: boolean;
  /** True when the window, not the user, is forcing the rail. */
  railForced: boolean;
  toggleCollapse: (pane: PaneId) => void;
  focusPane: (pane: PaneId | null) => void;
  resizeColumn: (index: number, delta: number) => void;
  resizeRow: (index: number, delta: number) => void;
  setSidebarCollapsed: (collapsed: boolean) => void;
  setDrawerOpen: (open: boolean) => void;
  setDockOpen: (open: boolean) => void;
  setFileRailOpen: (open: boolean) => void;
  /** Opens the dock on a tab, which is what a terminal link click needs. */
  showDockTab: (tab: DockTab) => void;
  resizeDock: (width: number) => void;
  resetLayout: () => void;
}

export function useWorkspaceLayout(): WorkspaceLayoutApi {
  const [layout, setLayout] = useState<WorkspaceLayout>(readStoredLayout);
  const railForced = useNarrowWindow();

  const update = useCallback(
    (change: (current: WorkspaceLayout) => WorkspaceLayout) => {
      setLayout((current) => {
        const next = change(current);
        writeStoredLayout(next);
        return next;
      });
    },
    [],
  );

  return useMemo(
    () => ({
      layout,
      railed: isRailed(railForced, layout.sidebarCollapsed),
      railForced,
      toggleCollapse: (pane) =>
        update((current) => toggleCollapsed(current, pane)),
      focusPane: (pane) =>
        update((current) => ({ ...current, focusedPaneId: pane })),
      resizeColumn: (index, delta) =>
        update((current) => ({
          ...current,
          columns: resizeTracks(current.columns, index, delta),
        })),
      resizeRow: (index, delta) =>
        update((current) => ({
          ...current,
          rows: resizeTracks(current.rows, index, delta),
        })),
      setSidebarCollapsed: (collapsed) =>
        update((current) => ({ ...current, sidebarCollapsed: collapsed })),
      setDrawerOpen: (open) =>
        update((current) => ({ ...current, intelligenceDrawerOpen: open })),
      setDockOpen: (open) => update((current) => ({ ...current, dockOpen: open })),
      setFileRailOpen: (open) =>
        update((current) => ({ ...current, fileRailOpen: open })),
      showDockTab: (tab) =>
        update((current) => ({ ...current, dockOpen: true, dockTab: tab })),
      resizeDock: (width) =>
        update((current) => ({ ...current, dockWidth: clampDockWidth(width) })),
      resetLayout: () => update(() => defaultLayout()),
    }),
    [layout, railForced, update],
  );
}
