import { inputMessages } from "./session.ts";

/** Keep the input wait below half a frame while coalescing rapid key bursts. */
export const INPUT_BATCH_DELAY_MS = 6;

type Timer = ReturnType<typeof setTimeout>;
type Schedule = (callback: () => void, delay: number) => Timer;
type Cancel = (timer: Timer) => void;

type InputQueue = {
  buffer: string;
  timer: Timer | null;
  inFlight: boolean;
};

export interface InputBatcher {
  enqueue: (sessionId: string, data: string) => void;
  dispose: () => void;
}

/**
 * Coalesces terminal bytes before handing them to Tauri.
 *
 * xterm calls its data handler once per small input event. Sending every one
 * through `invoke` adds a promise and a blocking-writer task to the hot path.
 * A queue per session keeps pasted input ordered. While a Tauri write is
 * in flight, further keystrokes collect in one buffer instead of building a
 * promise chain of one IPC request per key. The next batch is sent as soon as
 * the current write completes.
 */
export function createInputBatcher(
  write: (sessionId: string, data: string) => Promise<void>,
  onError: (sessionId: string, cause: unknown) => void,
  schedule: Schedule = (callback, delay) => setTimeout(callback, delay),
  cancel: Cancel = (timer) => clearTimeout(timer),
): InputBatcher {
  const queues = new Map<string, InputQueue>();

  const flush = (sessionId: string) => {
    const queue = queues.get(sessionId);
    if (queue === undefined) return;
    queue.timer = null;
    if (queue.inFlight || queue.buffer.length === 0) return;

    const data = queue.buffer;
    queue.buffer = "";
    queue.inFlight = true;
    void (async () => {
      for (const message of inputMessages(data)) {
        await write(sessionId, message);
      }
      })()
      .catch((cause: unknown) => {
        onError(sessionId, cause);
      })
      .finally(() => {
        // A stale completion must not remove a newer queue for this session.
        if (queues.get(sessionId) !== queue) return;
        queue.inFlight = false;
        if (queue.buffer.length > 0) {
          if (queue.timer !== null) {
            cancel(queue.timer);
            queue.timer = null;
          }
          flush(sessionId);
        } else {
          queues.delete(sessionId);
        }
      });
  };

  const enqueue = (sessionId: string, data: string) => {
    if (data.length === 0) return;
    const queue =
      queues.get(sessionId) ??
      ({
        buffer: "",
        timer: null,
        inFlight: false,
      } satisfies InputQueue);
    queues.set(sessionId, queue);
    queue.buffer += data;
    const urgent =
      data.includes("\r") ||
      data.includes("\n") ||
      data.includes("\u0003") ||
      data.startsWith("\u001b");
    if (urgent && queue.timer !== null) {
      cancel(queue.timer);
      queue.timer = null;
    }
    if (urgent) {
      flush(sessionId);
      return;
    }
    if (queue.timer === null) {
      queue.timer = schedule(() => flush(sessionId), INPUT_BATCH_DELAY_MS);
    }
  };

  const dispose = () => {
    for (const [sessionId, queue] of queues) {
      if (queue.timer !== null) {
        cancel(queue.timer);
        queue.timer = null;
      }
      // Unmounting can happen during the short coalescing window. Drain those
      // bytes in order instead of silently discarding the user's last keys.
      if (!queue.inFlight && queue.buffer.length > 0) flush(sessionId);
    }
  };

  return { enqueue, dispose };
}
