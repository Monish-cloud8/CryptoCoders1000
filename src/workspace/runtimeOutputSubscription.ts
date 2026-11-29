import type { RuntimeOutputEvent, RuntimeOutputReplay } from "../types";

const RECOVERY_DELAY_MS = 2000;
const REPLAY_TIMEOUT_MS = 5000;
const MAX_QUEUED_BYTES = 256 * 1024;

/** Reconcile the live stream with Rust's sequence-indexed, bounded replay.
 * Missing events must be replayed before newer ANSI bytes reach xterm.
 */
export function createRuntimeOutputSubscription(
  write: (data: string) => void,
  readReplay: (fromSequence?: number) => Promise<RuntimeOutputReplay | null>,
  shouldRecover: () => boolean,
) {
  let disposed = false;
  let initialized = false;
  let replaying = false;
  let nextSequence = 0;
  let lastEventAt = 0;
  let timer: ReturnType<typeof setTimeout> | null = null;
  const queued = new Map<number, RuntimeOutputEvent>();
  let queuedBytes = 0;

  const remove = (sequence: number) => {
    const event = queued.get(sequence);
    if (event) queuedBytes -= event.data.length * 2;
    queued.delete(sequence);
  };

  const drain = () => {
    for (const sequence of queued.keys()) {
      if (sequence < nextSequence) remove(sequence);
    }
    while (queued.has(nextSequence)) {
      const event = queued.get(nextSequence)!;
      remove(nextSequence);
      nextSequence++;
      write(event.data);
    }
  };

  const scheduleRecovery = () => {
    if (disposed || timer !== null) return;
    timer = setTimeout(() => {
      timer = null;
      if (disposed) return;
      // Healthy streams do not repeatedly copy native scrollback. A stopped
      // session still gets one final reconciliation before polling ends.
      if (shouldRecover() && Date.now() - lastEventAt < RECOVERY_DELAY_MS) {
        scheduleRecovery();
      } else {
        void recover();
      }
    }, RECOVERY_DELAY_MS);
  };

  const recover = async () => {
    if (disposed || replaying) return;
    replaying = true;
    if (timer !== null) clearTimeout(timer);
    timer = null;
    let failed = false;
    let replayTimeout: ReturnType<typeof setTimeout> | undefined;
    try {
      const snapshot = await Promise.race([
        readReplay(initialized ? nextSequence : undefined),
        new Promise<never>((_, reject) => {
          replayTimeout = setTimeout(() => reject(new Error("Terminal replay timed out")), REPLAY_TIMEOUT_MS);
        }),
      ]);
      if (disposed) return;
      if (snapshot !== null && snapshot.nextSequence >= nextSequence) {
        if (snapshot.truncated) {
          // A retained suffix can start inside an escape sequence. Cancel the
          // parser's partial command and release synchronized output first.
          write("\x18\x1b[?2026l\r\n[Earlier terminal output was discarded to keep scrollback bounded.]\r\n");
        }
        if (snapshot.data.length > 0) write(snapshot.data);
        nextSequence = snapshot.nextSequence;
      }
      initialized = true;
      drain();
    } catch {
      // Preserve pending bytes and retry transient IPC failures.
      failed = true;
    } finally {
      if (replayTimeout !== undefined) clearTimeout(replayTimeout);
      replaying = false;
      if (!disposed && (failed || !initialized || queued.size > 0 || shouldRecover())) {
        scheduleRecovery();
      }
    }
  };

  const accept = (event: RuntimeOutputEvent) => {
    if (disposed || event.sequence < nextSequence) return;
    lastEventAt = Date.now();
    if (initialized && !replaying && event.sequence === nextSequence) {
      nextSequence++;
      write(event.data);
      drain();
      scheduleRecovery();
      return;
    }
    if (!queued.has(event.sequence)) {
      queued.set(event.sequence, event);
      queuedBytes += event.data.length * 2;
    }
    // Rust remains the source of truth if a stalled renderer's queue fills.
    while (queuedBytes > MAX_QUEUED_BYTES || queued.size > 4096) {
      const oldest = queued.keys().next().value;
      if (oldest === undefined) break;
      remove(oldest);
    }
    if (initialized && !replaying) void recover();
  };

  void recover();
  return {
    accept,
    dispose() {
      disposed = true;
      if (timer !== null) clearTimeout(timer);
      timer = null;
      queued.clear();
      queuedBytes = 0;
    },
  };
}

export type RuntimeOutputSubscription = ReturnType<typeof createRuntimeOutputSubscription>;
