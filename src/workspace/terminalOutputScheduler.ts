/**
 * Coalesces terminal output into animation frames and replaces a frame that
 * may have been throttled while the app was in the background. Offscreen panes
 * parse in 100 ms batches, including terminal-query replies required by CLIs.
 */
export interface AnimationFrameTarget {
  requestAnimationFrame: (callback: FrameRequestCallback) => number;
  cancelAnimationFrame: (handle: number) => void;
  setTimeout: (callback: () => void, delay: number) => number;
  clearTimeout: (handle: number) => void;
}

export function createTerminalOutputScheduler(
  target: AnimationFrameTarget,
  hasOutput: () => boolean,
  flush: () => void,
  isForeground: () => boolean = () => true,
) {
  let frame: number | null = null;
  let resumeTimer: number | null = null;
  let generation = 0;

  const clearResumeTimer = () => {
    if (resumeTimer !== null) target.clearTimeout(resumeTimer);
    resumeTimer = null;
  };

  const schedule = () => {
    if (frame !== null || resumeTimer !== null || !hasOutput()) return;
    const scheduledGeneration = ++generation;
    if (!isForeground()) {
      // Do not request an animation frame for work the operator cannot see.
      // Keep parsing on a timer: pausing bytes can deadlock a CLI querying its
      // terminal, and dropping redraws can corrupt its ANSI state.
      resumeTimer = target.setTimeout(() => {
        if (scheduledGeneration !== generation) return;
        resumeTimer = null;
        if (hasOutput()) flush();
      }, 100);
      return;
    }
    frame = target.requestAnimationFrame(() => {
      if (scheduledGeneration !== generation) return;
      frame = null;
      clearResumeTimer();
      if (hasOutput()) flush();
    });
    // Any frame can be throttled or lost, including one scheduled in the
    // middle of a long-running TUI turn. Never leave `frame` latched forever.
    resumeTimer = target.setTimeout(() => {
      if (scheduledGeneration !== generation || frame === null) return;
      resumeTimer = null;
      target.cancelAnimationFrame(frame);
      frame = null;
      generation++;
      if (hasOutput()) flush();
    }, 150);
  };

  const resume = () => {
    clearResumeTimer();
    if (frame !== null) {
      target.cancelAnimationFrame(frame);
      frame = null;
    }
    // A throttled callback can still arrive after cancellation. Invalidate it
    // before requesting a fresh frame for the foreground WebView.
    generation++;
    schedule();
  };

  const dispose = () => {
    clearResumeTimer();
    if (frame !== null) {
      target.cancelAnimationFrame(frame);
      frame = null;
    }
    generation++;
  };

  return { schedule, resume, dispose };
}
