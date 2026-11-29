import { getCurrentWindow } from "@tauri-apps/api/window";
import { isTauriDesktop } from "./updater";

type FocusHandler = (focused: boolean) => void;

const handlers = new Set<FocusHandler>();
let subscription: Promise<() => void> | null = null;

/** One native window listener shared by all retained terminal emulators. */
export function subscribeNativeWindowFocus(handler: FocusHandler): () => void {
  if (!isTauriDesktop()) return () => undefined;
  handlers.add(handler);
  if (subscription === null) {
    const pending = getCurrentWindow()
      .onFocusChanged(({ payload }) => {
        for (const current of handlers) current(payload);
      })
      .catch(() => {
        if (subscription === pending) subscription = null;
        return () => undefined;
      });
    subscription = pending;
  }

  return () => {
    handlers.delete(handler);
    if (handlers.size > 0) return;
    const pending = subscription;
    subscription = null;
    if (pending !== null) void pending.then((unlisten) => unlisten());
  };
}
