import assert from "node:assert/strict";
import test from "node:test";
import { createWorldRenderLoop } from "./swarmWorldRenderLoop.ts";

function fixture() {
  let now = 0;
  let id = 0;
  const timers = new Map<number, { at: number; callback: () => void }>();
  const frames: number[] = [];
  const loop = createWorldRenderLoop((elapsed) => frames.push(elapsed), {
    now: () => now,
    schedule(callback, delay) {
      timers.set(++id, { at: now + delay, callback });
      return id;
    },
    cancel: (timer) => { timers.delete(timer); },
  });
  function advance(ms: number) {
    const end = now + ms;
    while (timers.size > 0) {
      const [key, next] = [...timers].sort((a, b) => a[1].at - b[1].at)[0];
      if (next.at > end) break;
      now = next.at;
      timers.delete(key);
      next.callback();
      assert.ok(timers.size <= 1, "there must never be competing frame timers");
    }
    now = end;
  }
  return { loop, frames, timers, advance };
}

test("idle world settles, then schedules no work until interaction", () => {
  const f = fixture();
  f.loop.start();
  f.advance(2000);
  assert.ok(f.frames.length > 0);
  assert.equal(f.timers.size, 0);
  const settled = f.frames.length;
  const elapsed = f.frames.at(-1)!;
  f.advance(60_000);
  assert.equal(f.frames.length, settled);
  f.loop.wake();
  f.advance(40);
  assert.equal(f.frames.length, settled + 1);
  assert.ok(f.frames.at(-1)! - elapsed < 0.05, "sleep must not teleport the player");
});

test("typing is capped at 15 FPS and movement at 30 FPS", () => {
  const f = fixture();
  f.loop.setAnimating(true);
  f.loop.start();
  f.advance(3000);
  let count = f.frames.length;
  f.advance(1000);
  assert.ok(f.frames.length - count <= 16);
  assert.ok(f.frames.length - count >= 14);
  f.loop.setInteracting(true);
  f.advance(1000);
  count = f.frames.length;
  f.advance(1000);
  assert.ok(f.frames.length - count <= 31);
  assert.ok(f.frames.length - count >= 29);
  f.loop.setAnimating(false);
  f.loop.setInteracting(false);
  f.advance(2000);
  assert.equal(f.timers.size, 0);
});

test("hidden/unmounted world cancels work and can resume without a time jump", () => {
  const f = fixture();
  f.loop.setAnimating(true);
  f.loop.start();
  f.advance(2000);
  const elapsed = f.frames.at(-1)!;
  const count = f.frames.length;
  f.loop.stop();
  assert.equal(f.timers.size, 0);
  f.advance(60_000);
  f.loop.wake();
  assert.equal(f.timers.size, 0);
  assert.equal(f.frames.length, count);
  f.loop.start();
  f.advance(40);
  assert.ok(f.frames.at(-1)! - elapsed < 0.05);
});
