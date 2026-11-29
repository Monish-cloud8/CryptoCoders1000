import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { closeBrowserView } from "../lib/api";
import { closeBrowserTab, emptyBrowser, openTab } from "./browser";

// Native operations are ordered so a slow page creation cannot overtake a hide
// or leave a just-closed tab floating above the next surface.
let pending: Promise<unknown> = Promise.resolve();
let viewGeneration = 0;

export function browserOperation<T>(operation: () => Promise<T>): Promise<T> {
  const next = pending.then(operation, operation);
  pending = next.catch(() => undefined);
  return next;
}

/** Drop queued show/move work so a stale rectangle cannot re-show the page. */
export function discardPendingBrowserView(): void {
  viewGeneration += 1;
}

/** Run a show/move only if no hide has been requested since it was scheduled. */
export function whenBrowserViewCurrent(operation: () => Promise<void>): Promise<void> {
  const generation = viewGeneration;
  return browserOperation(async () => {
    if (generation !== viewGeneration) return;
    await operation();
  });
}

export function useDockBrowser(onActivate: () => void, onEmpty: () => void) {
  const [state, setState] = useState(emptyBrowser);
  const add = useCallback((url = "") => {
    const id = crypto.randomUUID();
    setState(current => openTab(current, id, url));
    onActivate();
  }, [onActivate]);
  const close = (id: string) => {
    const next = closeBrowserTab(state, id);
    setState(next);
    void browserOperation(() => closeBrowserView(id)).catch(() => undefined);
    if (next.tabs.length === 0) onEmpty();
  };
  useEffect(() => {
    let disposed = false;
    const subscriptions = [
      listen<{ id: string; url?: string; title?: string }>("browser-page-changed", ({ payload }) => {
        if (disposed) return;
        setState(current => ({ ...current, tabs: current.tabs.map(tab => tab.id === payload.id
          ? { ...tab, ...(payload.url ? { url: payload.url } : {}), ...(payload.title !== undefined ? { title: payload.title } : {}) } : tab) }));
      }),
      listen<{ url: string }>("browser-new-tab", ({ payload }) => { if (!disposed) add(payload.url); }),
    ];
    return () => {
      disposed = true;
      subscriptions.forEach(subscription => void subscription.then(unlisten => unlisten()).catch(() => undefined));
    };
  }, [add]);
  return { state, setState, add, close };
}
export type DockBrowser = ReturnType<typeof useDockBrowser>;
