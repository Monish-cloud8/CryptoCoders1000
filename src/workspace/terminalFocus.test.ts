import assert from "node:assert/strict";
import test from "node:test";
import { attachTerminalFocusRecovery } from "./terminalFocus.ts";

function environment() {
  let documentFocused = true;
  let nextTimer = 0;
  const timers = new Map<number, () => void>();
  const win = Object.assign(new EventTarget(), {
    getComputedStyle: () => ({ visibility: "visible" }),
    setTimeout: (callback: () => void) => {
      const id = ++nextTimer;
      timers.set(id, callback);
      return id;
    },
    clearTimeout: (id: number) => { timers.delete(id); },
  });
  const body = {};
  const doc = Object.assign(new EventTarget(), {
    defaultView: win, body, documentElement: {}, activeElement: body,
    hidden: false, hasFocus: () => documentFocused,
  });
  function pane() {
    let focused = 0;
    let blurred = 0;
    let hidden = false;
    const host = Object.assign(new EventTarget(), {
      ownerDocument: doc, isConnected: true,
      getClientRects: () => hidden ? [] : [{}],
      closest: () => null,
    });
    const textarea = {} as HTMLTextAreaElement;
    const terminal = {
      textarea,
      focus() {
        focused++;
        doc.activeElement = textarea;
        doc.dispatchEvent(new Event("focusin"));
      },
      blur() { blurred++; doc.activeElement = body; },
    };
    const recovery = attachTerminalFocusRecovery(host as unknown as HTMLElement, terminal);
    return { host, terminal, recovery, hide: () => { hidden = true; },
      counts: () => ({ focused, blurred }) };
  }
  return {
    win, doc, pane,
    setDocumentFocus: (focused: boolean) => { documentFocused = focused; },
    runNextTimer: () => {
      const next = timers.entries().next().value;
      if (next === undefined) return;
      timers.delete(next[0]);
      next[1]();
    },
    pendingTimers: () => timers.size,
  };
}

test("returning renews stale textarea focus only for the owning pane", () => {
  const env = environment();
  const a = env.pane();
  const b = env.pane();
  a.terminal.focus();
  env.win.dispatchEvent(new Event("blur"));
  env.win.dispatchEvent(new Event("focus"));
  assert.deepEqual(a.counts(), { focused: 2, blurred: 1 });
  assert.deepEqual(b.counts(), { focused: 0, blurred: 0 });
  env.win.dispatchEvent(new Event("focus"));
  assert.equal(a.counts().focused, 2);
});

test("visibility return recovers focus without a window focus event", () => {
  const env = environment();
  const a = env.pane();
  a.terminal.focus();
  env.win.dispatchEvent(new Event("blur"));
  env.doc.hidden = true;
  env.doc.dispatchEvent(new Event("visibilitychange"));
  env.doc.hidden = false;
  env.doc.dispatchEvent(new Event("visibilitychange"));
  assert.deepEqual(a.counts(), { focused: 2, blurred: 1 });
});

test("return never steals focus from a composer or another pane", () => {
  const env = environment();
  const a = env.pane();
  a.terminal.focus();
  env.win.dispatchEvent(new Event("blur"));
  env.doc.activeElement = {};
  env.doc.dispatchEvent(new Event("focusin"));
  env.win.dispatchEvent(new Event("focus"));
  assert.deepEqual(a.counts(), { focused: 1, blurred: 0 });
});

test("detached and hidden retained terminals cannot claim focus", () => {
  for (const detach of [true, false]) {
    const env = environment();
    const a = env.pane();
    a.terminal.focus();
    env.win.dispatchEvent(new Event("blur"));
    if (detach) a.host.isConnected = false;
    else a.hide();
    env.win.dispatchEvent(new Event("focus"));
    assert.deepEqual(a.counts(), { focused: 1, blurred: 0 });
  }
});

test("clicking the returning terminal repairs focus and preserves mouse events", () => {
  const env = environment();
  const a = env.pane();
  a.terminal.focus();
  env.win.dispatchEvent(new Event("blur"));
  const click = Object.assign(new Event("pointerdown", { cancelable: true }), { button: 0 });
  a.host.dispatchEvent(click);
  assert.deepEqual(a.counts(), { focused: 2, blurred: 1 });
  assert.equal(click.defaultPrevented, false);
  a.recovery.dispose();
  env.win.dispatchEvent(new Event("blur"));
  env.win.dispatchEvent(new Event("focus"));
  a.host.dispatchEvent(click);
  assert.deepEqual(a.counts(), { focused: 2, blurred: 1 });
});

test("return waits for delayed WebKit document focus and then restores typing", () => {
  const env = environment();
  const a = env.pane();
  a.terminal.focus();
  env.win.dispatchEvent(new Event("blur"));
  env.setDocumentFocus(false);
  env.win.dispatchEvent(new Event("focus"));
  env.runNextTimer();
  assert.deepEqual(a.counts(), { focused: 1, blurred: 0 });
  env.setDocumentFocus(true);
  env.runNextTimer();
  assert.deepEqual(a.counts(), { focused: 2, blurred: 1 });
  assert.equal(env.pendingTimers(), 0);
  a.recovery.dispose();
});

test("reattaching after the focus event restores the owning terminal", () => {
  const env = environment();
  const a = env.pane();
  a.terminal.focus();
  env.win.dispatchEvent(new Event("blur"));
  a.host.isConnected = false;
  env.win.dispatchEvent(new Event("focus"));
  a.host.isConnected = true;
  a.recovery.resume();
  assert.deepEqual(a.counts(), { focused: 2, blurred: 1 });
  a.recovery.dispose();
});

test("native foreground event restores focus when WebKit omits window focus", () => {
  const env = environment();
  const a = env.pane();
  a.terminal.focus();
  a.recovery.background();
  a.recovery.foreground();
  assert.deepEqual(a.counts(), { focused: 2, blurred: 1 });
  a.recovery.dispose();
});

test("a composer taking focus cancels pending terminal recovery", () => {
  const env = environment();
  const a = env.pane();
  a.terminal.focus();
  env.win.dispatchEvent(new Event("blur"));
  env.setDocumentFocus(false);
  env.win.dispatchEvent(new Event("focus"));
  env.doc.activeElement = {};
  env.doc.dispatchEvent(new Event("focusin"));
  env.setDocumentFocus(true);
  env.runNextTimer();
  assert.deepEqual(a.counts(), { focused: 1, blurred: 0 });
  assert.equal(env.pendingTimers(), 0);
  a.recovery.dispose();
});
