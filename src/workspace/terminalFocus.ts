/** Restore only this emulator's keyboard focus after the window returns. */
export function attachTerminalFocusRecovery(
  host: HTMLElement,
  terminal: { textarea: HTMLTextAreaElement | undefined; focus(): void; blur(): void },
): {
  request: () => void;
  resume: () => void;
  foreground: () => void;
  background: () => void;
  dispose: () => void;
} {
  const doc = host.ownerDocument;
  const win = doc.defaultView;
  if (win === null) return {
    request: () => undefined,
    resume: () => undefined,
    foreground: () => undefined,
    background: () => undefined,
    dispose: () => undefined,
  };
  let ownedFocus = doc.activeElement === terminal.textarea;
  let suspended = false;
  let retryTimer: number | undefined;
  let retryIndex = 0;
  let windowFocused = true;
  const retryDelays = [32, 64, 128, 250, 500, 1000];

  const cancelRetry = () => {
    if (retryTimer !== undefined) win.clearTimeout(retryTimer);
    retryTimer = undefined;
  };

  const onFocusIn = () => {
    ownedFocus = doc.activeElement === terminal.textarea;
    if (!ownedFocus) {
      suspended = false;
      cancelRetry();
    }
  };
  const suspend = () => {
    if (ownedFocus) suspended = true;
  };
  const visible = () => host.isConnected && host.getClientRects().length > 0 &&
    win.getComputedStyle(host).visibility === "visible" &&
    host.closest('[inert], [aria-hidden="true"]') === null;
  const focusTerminal = () => {
    ownedFocus = true;
    terminal.focus();
    // xterm can keep `activeElement` pointing at its textarea after the native
    // webview loses focus. Renew the DOM focus as a fallback when its wrapper
    // did not move the caret back where the browser expects it.
    const textarea = terminal.textarea;
    if (textarea !== undefined && doc.activeElement !== textarea) {
      textarea.focus({ preventScroll: true });
    }
  };
  const request = () => {
    if (!visible()) return;
    suspended = false;
    cancelRetry();
    // A button click can leave WebKit pointing at xterm's textarea while its
    // native keyboard focus still belongs to the old dock or toolbar.
    terminal.blur();
    focusTerminal();
  };
  const resume = () => {
    if (!suspended || !windowFocused || doc.hidden || !doc.hasFocus() || !visible()) return;
    const active = doc.activeElement;
    // A dialog, composer or another pane may have claimed focus meanwhile.
    if (active !== terminal.textarea && active !== doc.body && active !== doc.documentElement) {
      suspended = false;
      cancelRetry();
      return;
    }
    suspended = false;
    cancelRetry();
    // A webview can retain activeElement while its native keyboard focus was
    // lost. Calling focus alone then does nothing; renew the textarea focus.
    terminal.blur();
    focusTerminal();
  };
  const scheduleResume = () => {
    resume();
    if (!suspended || !windowFocused || retryTimer !== undefined ||
        retryIndex >= retryDelays.length) return;
    // WebKit can deliver window focus before document focus or visibility, and
    // a retained host can be reattached after both events. Retry briefly until
    // the document is ready, without a permanent polling loop.
    const delay = retryDelays[retryIndex++];
    retryTimer = win.setTimeout(() => {
      retryTimer = undefined;
      scheduleResume();
    }, delay);
  };
  const onVisibility = () => {
    if (doc.hidden) suspend();
    else {
      // WKWebView sometimes restores visibility without another window focus
      // event. The document-focus check in resume still guards other controls.
      windowFocused = true;
      retryIndex = 0;
      scheduleResume();
    }
  };
  const onWindowBlur = () => {
    windowFocused = false;
    cancelRetry();
    suspend();
  };
  const onWindowFocus = () => {
    windowFocused = true;
    retryIndex = 0;
    scheduleResume();
  };
  const onPointerDown = (event: PointerEvent) => {
    if (event.button !== 0 || !visible()) return;
    // An explicit click chooses this pane even if another control had focus.
    // Do not cancel the event: xterm still owns selection and mouse reporting.
    request();
  };
  doc.addEventListener("focusin", onFocusIn);
  doc.addEventListener("visibilitychange", onVisibility);
  win.addEventListener("blur", onWindowBlur);
  win.addEventListener("focus", onWindowFocus);
  host.addEventListener("pointerdown", onPointerDown);
  return {
    request,
    resume: () => {
      if (doc.hasFocus()) windowFocused = true;
      retryIndex = 0;
      scheduleResume();
    },
    foreground: onWindowFocus,
    background: onWindowBlur,
    dispose: () => {
      cancelRetry();
      doc.removeEventListener("focusin", onFocusIn);
      doc.removeEventListener("visibilitychange", onVisibility);
      win.removeEventListener("blur", onWindowBlur);
      win.removeEventListener("focus", onWindowFocus);
      host.removeEventListener("pointerdown", onPointerDown);
    },
  };
}
