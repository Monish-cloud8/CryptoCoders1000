export interface WorldRenderClock {
  now: () => number;
  schedule: (callback: () => void, delay: number) => number;
  cancel: (timer: number) => void;
}

/** One bounded timer; an idle world has no animation frames or polling timer. */
export function createWorldRenderLoop(
  render: (elapsedSeconds: number) => void,
  clock: WorldRenderClock,
) {
  let timer: number | null = null;
  let running = false;
  let animating = false;
  let interacting = false;
  let awakeUntil = 0;
  let elapsed = 0;
  let previous = 0;

  function schedule() {
    if (!running || timer !== null) return;
    const now = clock.now();
    if (!animating && !interacting && now >= awakeUntil) return;
    // Movement/camera transitions get 30 FPS; decorative typing gets 15 FPS.
    const interval = 1000 / (interacting || now < awakeUntil ? 30 : 15);
    timer = clock.schedule(tick, interval);
  }

  function tick() {
    timer = null;
    if (!running) return;
    const now = clock.now();
    // Never advance an avatar by the time spent asleep or in a hidden window.
    elapsed += Math.min(Math.max((now - previous) / 1000, 0), 0.1);
    previous = now;
    render(elapsed);
    schedule();
  }

  function wake(duration = 1200) {
    const now = clock.now();
    awakeUntil = Math.max(awakeUntil, now + duration);
    if (timer === null) previous = now;
    schedule();
  }

  return {
    start() {
      running = true;
      previous = clock.now();
      wake();
    },
    stop() {
      running = false;
      interacting = false;
      awakeUntil = 0;
      if (timer !== null) clock.cancel(timer);
      timer = null;
    },
    setAnimating(value: boolean) {
      animating = value;
      schedule();
    },
    setInteracting(value: boolean) {
      interacting = value;
      wake();
    },
    wake,
  };
}

export type WorldRenderLoop = ReturnType<typeof createWorldRenderLoop>;
