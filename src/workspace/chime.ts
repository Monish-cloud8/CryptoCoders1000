/**
 * The sound a pane makes when it stops working, and whether it makes one.
 *
 * Synthesised rather than bundled: it is two short sine tones, which is a few
 * lines of Web Audio and no binary asset in the repository. It also means the
 * volume preference is a real gain rather than a file played quietly.
 */

const STORAGE_KEY = "proofstack.notifications";

export interface NotificationSettings {
  sound: boolean;
  /** 0 to 1. */
  volume: number;
}

export function defaultNotificationSettings(): NotificationSettings {
  return { sound: true, volume: 0.4 };
}

export function parseNotificationSettings(
  raw: string | null | undefined,
): NotificationSettings {
  const fallback = defaultNotificationSettings();
  if (typeof raw !== "string" || raw.trim() === "") return fallback;

  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return fallback;
    const record = parsed as Record<string, unknown>;
    return {
      sound: typeof record.sound === "boolean" ? record.sound : fallback.sound,
      volume:
        typeof record.volume === "number" &&
        Number.isFinite(record.volume) &&
        record.volume >= 0 &&
        record.volume <= 1
          ? record.volume
          : fallback.volume,
    };
  } catch {
    return fallback;
  }
}

export function readNotificationSettings(): NotificationSettings {
  try {
    return parseNotificationSettings(window.localStorage.getItem(STORAGE_KEY));
  } catch {
    return defaultNotificationSettings();
  }
}

export function writeNotificationSettings(
  settings: NotificationSettings,
): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(settings));
  } catch {
    // A preference that cannot be saved is not worth an error.
  }
}

/**
 * One shared context. Browsers cap how many a page may create, and a workspace
 * with sixteen panes would otherwise make sixteen.
 */
let context: AudioContext | null = null;

function audio(): AudioContext | null {
  if (context !== null) return context;
  try {
    context = new AudioContext();
    return context;
  } catch {
    // No audio available. Silence is a fine outcome for a notification sound.
    return null;
  }
}

/** Two notes, a fifth apart, 90ms each. Short enough to not be a nuisance. */
export function playChime(settings: NotificationSettings): void {
  if (!settings.sound || settings.volume <= 0) return;
  const ctx = audio();
  if (ctx === null) return;
  // An autoplay policy may have suspended it until the first interaction.
  void ctx.resume?.().catch(() => undefined);

  const start = ctx.currentTime;
  for (const [index, frequency] of [660, 990].entries()) {
    const oscillator = ctx.createOscillator();
    const gain = ctx.createGain();
    oscillator.type = "sine";
    oscillator.frequency.value = frequency;

    const at = start + index * 0.09;
    // Ramped rather than switched, so it is a note and not a click.
    gain.gain.setValueAtTime(0, at);
    gain.gain.linearRampToValueAtTime(settings.volume * 0.3, at + 0.01);
    gain.gain.exponentialRampToValueAtTime(0.0001, at + 0.09);

    oscillator.connect(gain).connect(ctx.destination);
    oscillator.start(at);
    oscillator.stop(at + 0.1);
  }
}

/**
 * A single bell strike for the titlebar bell.
 *
 * One fundamental with a quiet inharmonic partial is what makes a sine tone
 * read as metal rather than a beep. It decays over roughly half a second —
 * long enough to be a ding, short enough to sit under the two-note chime
 * without either one becoming a melody.
 */
export function playDing(settings: NotificationSettings): void {
  if (!settings.sound || settings.volume <= 0) return;
  const ctx = audio();
  if (ctx === null) return;
  void ctx.resume?.().catch(() => undefined);

  const start = ctx.currentTime;
  // Fundamental plus the first bell partial (~2.76x), which is what gives a
  // struck-metal character. The partial is much quieter than the root.
  for (const [frequency, level] of [
    [880, 1],
    [2430, 0.28],
  ] as const) {
    const oscillator = ctx.createOscillator();
    const gain = ctx.createGain();
    oscillator.type = "sine";
    oscillator.frequency.value = frequency;

    gain.gain.setValueAtTime(0, start);
    gain.gain.linearRampToValueAtTime(settings.volume * 0.25 * level, start + 0.005);
    gain.gain.exponentialRampToValueAtTime(0.0001, start + 0.5);

    oscillator.connect(gain).connect(ctx.destination);
    oscillator.start(start);
    oscillator.stop(start + 0.55);
  }
}
