import assert from "node:assert/strict";
import test from "node:test";
import {
  createTerminalOutputScheduler,
  type AnimationFrameTarget,
} from "./terminalOutputScheduler.ts";

function frameTarget() {
  let nextHandle = 0;
  const callbacks = new Map<number, FrameRequestCallback>();
  const timers = new Map<number, () => void>();
  const delays: number[] = [];
  const cancelled: number[] = [];
  const target: AnimationFrameTarget = {
    requestAnimationFrame(callback) {
      const handle = ++nextHandle;
      callbacks.set(handle, callback);
      return handle;
    },
    cancelAnimationFrame(handle) {
      cancelled.push(handle);
      callbacks.delete(handle);
    },
    setTimeout(callback, delay) {
      delays.push(delay);
      const handle = ++nextHandle;
      timers.set(handle, callback);
      return handle;
    },
    clearTimeout(handle) {
      timers.delete(handle);
    },
  };
  return {
    target,
    cancelled,
    delays,
    pendingFrames: () => callbacks.size,
    timerCallback: (handle: number) => timers.get(handle),
    run(handle: number) {
      callbacks.get(handle)?.(0);
      callbacks.delete(handle);
    },
    callback(handle: number) {
      return callbacks.get(handle);
    },
    runTimer(handle: number) {
      const callback = timers.get(handle);
      timers.delete(handle);
      callback?.();
    },
    pendingTimers: () => timers.size,
  };
}

test("resume replaces a frame throttled while the app was backgrounded", () => {
  const frames = frameTarget();
  let canPaint = true;
  let flushes = 0;
  const scheduler = createTerminalOutputScheduler(
    frames.target,
    () => canPaint,
    () => flushes++,
  );

  scheduler.schedule();
  const stale = frames.callback(1);
  canPaint = false;
  canPaint = true;
  scheduler.resume();

  assert.deepEqual(frames.cancelled, [1]);
  frames.run(3);
  stale?.(0);
  assert.equal(flushes, 1);
  assert.equal(frames.pendingTimers(), 0);
});

test("many offscreen panes coalesce bursts without animation frames or lost bytes", () => {
  const frames = frameTarget();
  const output: string[] = [];
  const panes = Array.from({ length: 20 }, () => {
    let queued = "";
    const scheduler = createTerminalOutputScheduler(
      frames.target,
      () => queued.length > 0,
      () => { output.push(queued); queued = ""; },
      () => false,
    );
    return { scheduler, accept(data: string) { queued += data; scheduler.schedule(); } };
  });
  for (const pane of panes) {
    for (let i = 0; i < 60; i++) pane.accept(`\x1b[${i}moutput\x1b[6n`);
  }
  assert.equal(frames.pendingFrames(), 0);
  assert.equal(frames.pendingTimers(), 20);
  assert.ok(frames.delays.every((delay) => delay === 100));
  for (let i = 1; i <= 20; i++) frames.runTimer(i);
  assert.equal(output.length, 20);
  const expected = Array.from({ length: 60 }, (_, i) => `\x1b[${i}moutput\x1b[6n`).join("");
  assert.ok(output.every((data) => data === expected));
  assert.equal(frames.pendingTimers(), 0);
  panes.forEach(({ scheduler }) => scheduler.dispose());
});

test("foreground return replaces a background batch and ignores its late timer", () => {
  const frames = frameTarget();
  let foreground = false;
  let flushes = 0;
  const scheduler = createTerminalOutputScheduler(
    frames.target, () => true, () => flushes++, () => foreground,
  );
  scheduler.schedule();
  const staleTimer = frames.timerCallback(1);
  foreground = true;
  scheduler.resume();
  staleTimer?.();
  assert.equal(frames.pendingTimers(), 1);
  frames.run(2);
  assert.equal(flushes, 1);
  assert.equal(frames.pendingTimers(), 0);
  scheduler.dispose();
});

test("background transition replaces a pending frame but keeps terminal parsing alive", () => {
  const frames = frameTarget();
  let foreground = true;
  let flushes = 0;
  const scheduler = createTerminalOutputScheduler(
    frames.target, () => true, () => flushes++, () => foreground,
  );
  scheduler.schedule();
  const staleFrame = frames.callback(1);
  foreground = false;
  scheduler.resume();
  staleFrame?.(0);
  assert.equal(frames.pendingFrames(), 0);
  frames.runTimer(3);
  assert.equal(flushes, 1);
  scheduler.dispose();
});

test("disposed offscreen panes do not flush a late timer", () => {
  const frames = frameTarget();
  let flushes = 0;
  const scheduler = createTerminalOutputScheduler(
    frames.target, () => true, () => flushes++, () => false,
  );
  scheduler.schedule();
  const stale = frames.timerCallback(1);
  scheduler.dispose();
  stale?.();
  assert.equal(flushes, 0);
  assert.equal(frames.pendingTimers(), 0);
});

test("focus return schedules a fresh terminal output frame", () => {
  const frames = frameTarget();
  let canPaint = false;
  let flushes = 0;
  const scheduler = createTerminalOutputScheduler(
    frames.target,
    () => canPaint,
    () => flushes++,
  );

  scheduler.schedule();
  canPaint = true;
  scheduler.resume();
  frames.run(1);

  assert.equal(flushes, 1);
});

test("dispose cancels a pending frame and makes late callbacks inert", () => {
  const frames = frameTarget();
  let flushes = 0;
  const scheduler = createTerminalOutputScheduler(
    frames.target,
    () => true,
    () => flushes++,
  );

  scheduler.schedule();
  const pending = frames.callback(1);
  scheduler.dispose();
  pending?.(0);

  assert.deepEqual(frames.cancelled, [1]);
  assert.equal(flushes, 0);
});

test("foreground timeout drains output when WebKit never delivers its frame", () => {
  const frames = frameTarget();
  let flushes = 0;
  const scheduler = createTerminalOutputScheduler(
    frames.target,
    () => true,
    () => flushes++,
  );

  scheduler.resume();
  frames.runTimer(2);
  frames.run(1);

  assert.deepEqual(frames.cancelled, [1]);
  assert.equal(flushes, 1);
  scheduler.dispose();
});

test("first output arriving after foreground return also gets a frame fallback", () => {
  const frames = frameTarget();
  let queued = false;
  let flushes = 0;
  const scheduler = createTerminalOutputScheduler(
    frames.target,
    () => queued,
    () => flushes++,
  );

  scheduler.resume();
  queued = true;
  scheduler.schedule();
  frames.runTimer(2);

  assert.equal(flushes, 1);
  assert.deepEqual(frames.cancelled, [1]);
  scheduler.dispose();
});
