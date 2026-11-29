/**
 * The React face of `viewMode`: same-window subscription over the stored pane
 * views, so the sidebar toggle and every pane re-render together.
 *
 * localStorage does not notify the window that wrote it, so the writers here
 * bump one version and every subscribed component re-reads. Kept apart from
 * `viewMode.ts` so the pure module stays runnable under `node --test`.
 */

import { useSyncExternalStore } from "react";
import {
  browserStore,
  defaultView,
  paneView,
  setAllPaneViews,
  setDefaultView,
  setPaneView,
  type PaneView,
} from "./viewMode.ts";

const listeners = new Set<() => void>();
let version = 0;

function notify(): void {
  version += 1;
  for (const listener of listeners) listener();
}

/** Re-renders the caller whenever any pane view or the default changes. */
export function useViewVersion(): number {
  return useSyncExternalStore(
    (onChange) => {
      listeners.add(onChange);
      return () => listeners.delete(onChange);
    },
    () => version,
  );
}

export function readPaneView(terminalId: string): PaneView {
  return paneView(browserStore(), terminalId);
}

export function readDefaultView(): PaneView {
  return defaultView(browserStore());
}

export function togglePaneView(terminalId: string): void {
  const next: PaneView =
    readPaneView(terminalId) === "chat" ? "terminal" : "chat";
  setPaneView(browserStore(), terminalId, next);
  notify();
}

export function applyPaneView(terminalId: string, view: PaneView): void {
  setPaneView(browserStore(), terminalId, view);
  notify();
}

export function applyWorkspaceView(terminalIds: string[], view: PaneView): void {
  setAllPaneViews(browserStore(), terminalIds, view);
  notify();
}

export function applyDefaultView(view: PaneView): void {
  setDefaultView(browserStore(), view);
  notify();
}
