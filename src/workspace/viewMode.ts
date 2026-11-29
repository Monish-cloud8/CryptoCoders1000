/**
 * Which view each pane shows, and what new panes default to.
 *
 * A pane's view is presentation, not session state: it lives beside the other
 * view-level preferences in localStorage, never in Rust, and changing it never
 * touches the process behind the pane. A session launched in chat view keeps
 * its launch transport recorded here too, because after a remount that is the
 * only way to know its bytes are protocol rather than a TUI.
 *
 * Pure logic with storage injected, so it can be unit tested with `node --test`.
 */

export type PaneView = "terminal" | "chat";

export interface KeyValueStore {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

const PANE_KEY = "proofstack.paneViews";
const DEFAULT_KEY = "proofstack.defaultSessionView";

function readMap(store: KeyValueStore, key: string): Record<string, string> {
  try {
    const raw = store.getItem(key);
    if (raw === null) return {};
    const parsed: unknown = JSON.parse(raw);
    return typeof parsed === "object" && parsed !== null
      ? (parsed as Record<string, string>)
      : {};
  } catch {
    return {};
  }
}

function writeMap(
  store: KeyValueStore,
  key: string,
  value: Record<string, string>,
): void {
  try {
    store.setItem(key, JSON.stringify(value));
  } catch {
    // A full or unavailable store loses a preference, never a session.
  }
}

const asView = (value: string | null | undefined): PaneView =>
  value === "chat" ? "chat" : "terminal";

/** The workspace-wide default, which is also what new panes inherit. */
export function defaultView(store: KeyValueStore): PaneView {
  try {
    return asView(store.getItem(DEFAULT_KEY));
  } catch {
    return "terminal";
  }
}

export function setDefaultView(store: KeyValueStore, view: PaneView): void {
  try {
    store.setItem(DEFAULT_KEY, view);
  } catch {
    // Losing the preference is survivable.
  }
}

/** One pane's view: its own override, else the workspace default. */
export function paneView(store: KeyValueStore, terminalId: string): PaneView {
  const stored = readMap(store, PANE_KEY)[terminalId];
  return stored === undefined ? defaultView(store) : asView(stored);
}

export function setPaneView(
  store: KeyValueStore,
  terminalId: string,
  view: PaneView,
): void {
  const map = readMap(store, PANE_KEY);
  map[terminalId] = view;
  writeMap(store, PANE_KEY, map);
}

/** Flips every listed pane at once, for the sidebar's workspace toggle. */
export function setAllPaneViews(
  store: KeyValueStore,
  terminalIds: string[],
  view: PaneView,
): void {
  const map = readMap(store, PANE_KEY);
  for (const id of terminalIds) map[id] = view;
  writeMap(store, PANE_KEY, map);
  setDefaultView(store, view);
}

export interface ViewMix {
  chat: number;
  total: number;
  /** All chat, all terminal, or mixed — what the sidebar item shows. */
  state: "chat" | "terminal" | "mixed" | "empty";
}

export function viewMix(store: KeyValueStore, terminalIds: string[]): ViewMix {
  const chat = terminalIds.filter(
    (id) => paneView(store, id) === "chat",
  ).length;
  const total = terminalIds.length;
  const state =
    total === 0
      ? "empty"
      : chat === total
        ? "chat"
        : chat === 0
          ? "terminal"
          : "mixed";
  return { chat, total, state };
}

/**
 * What one click of the workspace Chat toggle should do.
 *
 * Mixed panes convert to chat first; a second click converts everything back.
 * An empty workspace still flips the default, so the next pane inherits it.
 */
export function nextWorkspaceView(mix: ViewMix, current: PaneView): PaneView {
  if (mix.state === "empty") return current === "chat" ? "terminal" : "chat";
  return mix.state === "chat" ? "terminal" : "chat";
}

/** The browser's own storage, for callers inside the app. */
export function browserStore(): KeyValueStore {
  return window.localStorage;
}
