import assert from "node:assert/strict";
import test from "node:test";
import {
  createInputBatcher,
  INPUT_BATCH_DELAY_MS,
} from "./inputBatcher.ts";

type Scheduled = { callback: () => void; delay: number; id: number };

function scheduler() {
  const pending: Scheduled[] = [];
  let nextId = 0;
  return {
    pending,
    schedule(callback: () => void, delay: number) {
      const item = { callback, delay, id: nextId++ };
      pending.push(item);
      return item.id;
    },
    cancel(id: number) {
      const at = pending.findIndex((item) => item.id === id);
      if (at >= 0) pending.splice(at, 1);
    },
    runNext() {
      pending.shift()?.callback();
    },
  };
}

async function settle() {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
}

test("rapid terminal bytes share one short IPC write per session", async () => {
  const clock = scheduler();
  const writes: Array<[string, string]> = [];
  const batcher = createInputBatcher(
    async (sessionId, data) => {
      writes.push([sessionId, data]);
    },
    () => assert.fail("the input write should succeed"),
    clock.schedule,
    clock.cancel,
  );

  batcher.enqueue("session-a", "c");
  batcher.enqueue("session-a", "d");
  batcher.enqueue("session-a", "e");

  assert.equal(clock.pending.length, 1);
  assert.ok(INPUT_BATCH_DELAY_MS <= 8, "typed bytes must not wait a full frame");
  assert.equal(clock.pending[0]?.delay, INPUT_BATCH_DELAY_MS);
  assert.deepEqual(writes, []);
  clock.runNext();
  await settle();

  assert.deepEqual(writes, [["session-a", "cde"]]);
  batcher.dispose();
});

test("session queues remain ordered and independent", async () => {
  const clock = scheduler();
  const writes: string[] = [];
  let releaseFirst!: () => void;
  const firstWrite = new Promise<void>((resolve) => {
    releaseFirst = resolve;
  });
  const batcher = createInputBatcher(
    async (sessionId, data) => {
      writes.push(`${sessionId}:${data}`);
      if (writes.length === 1) await firstWrite;
    },
    () => assert.fail("the input write should succeed"),
    clock.schedule,
    clock.cancel,
  );

  batcher.enqueue("session-a", "a");
  clock.runNext();
  await settle();
  batcher.enqueue("session-a", "b");
  batcher.enqueue("session-b", "x");
  clock.runNext();
  clock.runNext();
  await settle();

  assert.deepEqual(writes, ["session-a:a", "session-b:x"]);
  releaseFirst();
  await settle();
  assert.deepEqual(writes, ["session-a:a", "session-b:x", "session-a:b"]);
  batcher.dispose();
});

test("a failed write is surfaced without poisoning later input", async () => {
  const clock = scheduler();
  const errors: Array<[string, unknown]> = [];
  const writes: string[] = [];
  const batcher = createInputBatcher(
    async (_sessionId, data) => {
      writes.push(data);
      if (data === "bad") throw new Error("refused");
    },
    (sessionId, cause) => errors.push([sessionId, cause]),
    clock.schedule,
    clock.cancel,
  );

  batcher.enqueue("session-a", "bad");
  clock.runNext();
  await settle();
  batcher.enqueue("session-a", "good");
  clock.runNext();
  await settle();

  assert.deepEqual(writes, ["bad", "good"]);
  assert.equal(errors.length, 1);
  assert.equal(errors[0]?.[0], "session-a");
  batcher.dispose();
});

test("disposing drains the last pending input before teardown", async () => {
  const clock = scheduler();
  const writes: string[] = [];
  const batcher = createInputBatcher(
    async (_sessionId, data) => writes.push(data),
    () => assert.fail("the input write should succeed"),
    clock.schedule,
    clock.cancel,
  );

  batcher.enqueue("session-a", "last-key");
  batcher.dispose();
  await settle();

  assert.deepEqual(writes, ["last-key"]);
  assert.equal(clock.pending.length, 0);
});

test("Enter flushes buffered text immediately", async () => {
  const clock = scheduler();
  const writes: string[] = [];
  const batcher = createInputBatcher(
    async (_sessionId, data) => writes.push(data),
    () => assert.fail("the input write should succeed"),
    clock.schedule,
    clock.cancel,
  );

  batcher.enqueue("session-a", "typed command");
  batcher.enqueue("session-a", "\r");
  await settle();

  assert.deepEqual(writes, ["typed command\r"]);
  assert.equal(clock.pending.length, 0);
  batcher.dispose();
});
