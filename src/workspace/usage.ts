/**
 * Per-provider rate-limit readouts for the status bar.
 *
 * ## Where the numbers come from
 *
 * Each CLI exposes its quota differently, and only the providers below write a
 * quota FlagForge AI can read at rest. That was checked, not assumed:
 *
 * - **Codex** — yes. Every session rollout under
 *   `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl` carries `token_count`
 *   events whose `rate_limits` block holds `used_percent`, `window_minutes`
 *   and an absolute `resets_at`. `usage.rs` reads the newest one.
 * - **Claude Code** — not at rest, but it hands `rate_limits.five_hour` and
 *   `rate_limits.seven_day` to whatever `statusLine` command is configured, so
 *   FlagForge AI passes a `--settings` of its own when it launches a Claude pane
 *   and keeps the payload. Nothing is written to the user's `~/.claude`, and
 *   the number therefore only exists once a pane has run here — which is why
 *   readings carry `capturedAgo`. `usage.rs` has the full account.
 * - **Grok Build** — yes. Grok's own billing log records the authenticated
 *   account's weekly `creditUsagePercent` and billing-period end. `usage.rs`
 *   reads only those fields from `~/.grok/logs/unified.jsonl` and never touches
 *   the credential data beside them.
 * - **Kimi** — no. `~/.kimi-code` holds config, credentials and session logs,
 *   none of which carry quota state.
 *
 * So Kimi reports `unavailable` and its meter renders a dash with the reason,
 * as do the other providers until their CLI has written a reading. **This module must never invent
 * a percentage.** A fabricated meter is worse than an absent one: it is a
 * number someone will plan their afternoon around.
 *
 * The cluster itself only lists CLIs detection found installed. A meter for
 * Claude or Kimi on a machine that does not have them is a false detection.
 *
 * ## The seam
 *
 * `PROVIDERS` is the usage-source table, not the on-screen roster. When a
 * provider gains a readable source, give it a `read` that resolves a
 * `UsageReading`. A file on disk means a Tauri command — the webview cannot
 * read `~` — so that implementation calls into `usage.rs`, which is where
 * `readProviderUsage` goes. The shape returned does not change either way, and
 * nothing else in the app has to learn about it. The status bar then intersects
 * that table with what `detect_runtimes` actually found.
 *
 * Never read credentials. These readouts need quota state only. Where a config
 * file holds an API key beside the usage data, parse the field you need and
 * neither log nor retain the rest.
 */

import { providerUsage } from "../lib/api.ts";
import type { RuntimeDetection, UsageSample } from "../types.ts";

export interface UsageProvider {
  /** The agent manifest's runtime id, so the glyph and the label come free. */
  id: string;
  label: string;
  /** Maps to a glyph in `AgentIcon`. */
  iconKey: string;
}

export interface UsageReading {
  providerId: string;
  /**
   * Every window the provider reported, bar-first: the status bar draws
   * `windows[0]` as its fill and says the rest as text. Empty whenever no
   * source could be read — never a guess.
   */
  windows: UsageWindowReading[];
  /** The soonest reset among the windows, for "Resets in …" summaries. */
  resetsIn: string | null;
  /**
   * How old the reading is, e.g. "2m ago". Null when it is under a minute.
   *
   * A quota read from a file is only as fresh as the last time that CLI ran, so
   * the tooltip says when rather than letting the number pass for live.
   */
  capturedAgo: string | null;
  /** Why there are no windows, in the user's words. Null when there are. */
  unavailable: string | null;
  /** The unavailable reason at bar length, e.g. "Run Codex to record usage". */
  hint: string | null;
}

/** One quota window, ready to render. */
export interface UsageWindowReading {
  /** The provider's own name for the window, e.g. "five_hour". */
  key: string;
  /** How the bar says it: "5h", "wk", or a model name like "Opus". */
  label: string;
  /** True when the label names a model rather than a length of time. */
  named: boolean;
  /** 0–100. */
  percentUsed: number;
  /** How long until this window resets, e.g. "3d 19h". */
  resetsIn: string | null;
}

/** How a provider's quota is obtained. Null until one of them has a source. */
type UsageSource = (() => Promise<UsageReading>) | null;

interface ProviderConfig extends UsageProvider {
  read: UsageSource;
  /** Shown when `read` is null, or when it resolves nothing. */
  reason: string;
  /** The same fact at status-bar length, where a sentence will not fit. */
  hint: string;
}

/**
 * How each known provider's quota is read, in display order.
 *
 * This is the source table, not the on-screen list. The status bar renders
 * `usageProvidersFor(detections)` so a CLI that is not installed never gets a
 * meter.
 */
const PROVIDERS: ProviderConfig[] = [
  {
    id: "claude-code",
    label: "Claude Code",
    iconKey: "claude",
    read: () => readProviderUsage("claude-code"),
    // Claude Code reports its quota to a status line and nowhere else, so the
    // number only exists once a Claude pane has run here. Said plainly, because
    // "no data" and "run it once" are different problems to the person reading.
    reason: "Open a Claude Code pane to record its usage.",
    hint: "Open Claude to record usage",
  },
  {
    id: "codex-cli",
    label: "Codex",
    iconKey: "codex",
    read: () => readProviderUsage("codex-cli"),
    // Codex records its quota as it works, so the fix really is to run it.
    reason: "Run Codex to record its usage.",
    hint: "Run Codex to record usage",
  },
  {
    id: "grok-build",
    label: "Grok",
    iconKey: "grok",
    read: () => readProviderUsage("grok-build"),
    reason: "Run Grok to refresh its usage.",
    hint: "Run Grok to refresh usage",
  },
  {
    id: "kimi-cli",
    label: "Kimi",
    iconKey: "kimi",
    read: null,
    reason: "Kimi does not publish its usage locally.",
    // Not "run Kimi": running it changes nothing, and a hint that reads as an
    // instruction should only ever name something that works.
    hint: "No local usage data",
  },
];

export const USAGE_PROVIDERS: UsageProvider[] = PROVIDERS.map(
  ({ id, label, iconKey }) => ({ id, label, iconKey }),
);

/**
 * The usage cluster for this machine: installed known quota providers.
 *
 * Until detection returns, the list is empty rather than flashing Claude,
 * Codex and Kimi as if they were found. A discovered executable (not a
 * manifest agent) stays off this list — there is no quota story for it. This is
 * intentional for price-based providers such as OpenCode: token activity is a
 * separate surface from quota usage and must not become a fake percentage here.
 */
export function usageProvidersFor(
  detections: RuntimeDetection[] | null,
): UsageProvider[] {
  if (detections === null) return [];
  const installed = detections.filter(
    (detection) =>
      detection.kind === "cli" &&
      detection.installationStatus === "installed" &&
      !detection.discovered,
  );
  return PROVIDERS.filter((provider) =>
    installed.some((detection) => detection.runtimeId === provider.id),
  ).map(({ id, label, iconKey }) => ({ id, label, iconKey }));
}

/** Catalog entry when we have one; otherwise an honest "no local source". */
function configFor(provider: UsageProvider): ProviderConfig {
  const known = PROVIDERS.find((entry) => entry.id === provider.id);
  if (known !== undefined) return known;
  return {
    id: provider.id,
    label: provider.label,
    iconKey: provider.iconKey,
    read: null,
    reason: `${provider.label} does not publish its usage locally.`,
    hint: "No local usage data",
  };
}

/** A reading that says "no number, and here is why". */
function unavailable(provider: ProviderConfig, reason?: string): UsageReading {
  return {
    providerId: provider.id,
    windows: [],
    resetsIn: null,
    capturedAgo: null,
    unavailable: reason ?? provider.reason,
    hint: provider.hint,
  };
}

/** One provider's reading, straight from what its CLI last wrote down. */
async function readProviderUsage(providerId: string): Promise<UsageReading> {
  const reading = usageReading(providerId, await providerUsage(providerId));
  // Only null for an id no `PROVIDERS` entry claims, and every caller of this
  // is a `PROVIDERS` entry naming itself. `readUsage` catches it either way.
  if (reading === null) throw new Error(`no provider named ${providerId}`);
  return reading;
}

/**
 * What the bar draws for one provider, given what that provider recorded.
 *
 * The single place a raw sample becomes a reading, because a sample arrives two
 * ways — asked for on mount, pushed the moment a provider writes one — and two
 * mappings would eventually disagree about the same number.
 *
 * Null only for a provider this build does not render. A push for one of those
 * is nothing to draw, not an error.
 */
export function usageReading(
  providerId: string,
  sample: UsageSample | null,
): UsageReading | null {
  const provider = PROVIDERS.find((entry) => entry.id === providerId);
  if (provider === undefined) return null;
  const windows = (sample?.windows ?? []).map((window) => ({
    key: window.key,
    ...windowLabel(window.key, window.windowMinutes),
    percentUsed: window.percentUsed,
    resetsIn: formatResetIn(window.resetsAt),
  }));
  // A source that yields nothing usable is unavailable, not 0%.
  if (windows.length === 0) return unavailable(provider);
  // The soonest live reset is the reading's own "Resets in …" — the next
  // moment anything about these numbers changes. Windows whose reset has
  // already passed format to null and are skipped rather than shown stale.
  const resetsIn =
    (sample?.windows ?? [])
      .map((window) => window.resetsAt)
      .filter((at): at is number => at !== null)
      .sort((left, right) => left - right)
      .map((at) => formatResetIn(at))
      .find((text) => text !== null) ?? null;
  return {
    providerId,
    windows,
    resetsIn,
    capturedAgo: formatAgo(sample?.capturedAt ?? null),
    unavailable: null,
    hint: null,
  };
}

/**
 * Folds a pushed reading into the ones the bar is already showing.
 *
 * One provider at a time, because that is how they arrive: a Claude turn moves
 * the Claude meter and must leave the other two exactly as they were.
 */
export function withReading(
  readings: UsageReading[],
  next: UsageReading,
): UsageReading[] {
  const index = readings.findIndex(
    (reading) => reading.providerId === next.providerId,
  );
  if (index === -1) return [...readings, next];
  const merged = readings.slice();
  merged[index] = next;
  return merged;
}

/**
 * Reads each listed provider's quota, concurrently, and never rejects.
 *
 * One provider's source failing must not blank the others, so each is caught
 * on its own and degrades to its unavailable state. Callers pass the detected
 * roster; the catalog is the default only for tests that do not have one.
 */
export async function readUsage(
  providers: readonly UsageProvider[] = USAGE_PROVIDERS,
): Promise<UsageReading[]> {
  return Promise.all(
    providers.map(async (provider) => {
      const config = configFor(provider);
      if (config.read === null) return unavailable(config);
      try {
        return await config.read();
      } catch {
        return unavailable(config, "Could not read usage.");
      }
    }),
  );
}

/**
 * How a window announces itself in eleven pixels.
 *
 * Providers name their windows two ways. Claude Code names them — "five_hour",
 * "seven_day", and model-scoped weeklies like "seven_day_opus" — while Codex
 * ranks them "primary"/"secondary" and states the length in minutes. Known
 * names map to the shorthand the bar uses ("5h", "wk"); a model window keeps
 * the model's name, which is the only thing distinguishing it from the plain
 * weekly it runs beside; anything else falls back to its measured length.
 *
 * `named` is what tells the bar to say "14% used Opus" rather than pair the
 * label with a reset time the plain weekly already showed.
 */
export function windowLabel(
  key: string,
  windowMinutes: number | null,
): { label: string; named: boolean } {
  if (key === "five_hour") return { label: "5h", named: false };
  if (key === "seven_day") return { label: "wk", named: false };
  const model = /^seven_day_(.+)$/.exec(key);
  if (model !== null) {
    const name = model[1].replace(/_/g, " ");
    return { label: name.charAt(0).toUpperCase() + name.slice(1), named: true };
  }
  if (windowMinutes !== null) {
    if (windowMinutes === 10_080) return { label: "wk", named: false };
    if (windowMinutes <= 1_440) {
      return {
        label: `${Math.max(1, Math.round(windowMinutes / 60))}h`,
        named: false,
      };
    }
    return { label: `${Math.round(windowMinutes / 1_440)}d`, named: false };
  }
  // A window this module has never seen, with no stated length: its name is
  // all there is to show, and showing it beats hiding the number.
  return { label: key, named: true };
}

/**
 * How long until a quota window resets: "3d 19h", "1h 5m", "4m".
 *
 * Two units at most, and never a count of seconds. This sits in a 28px band
 * someone reads at a glance; the difference between 3d 19h and 3d 19h 12m is
 * not a difference anyone acts on.
 *
 * @param resetsAt Unix seconds, or null when the provider did not say.
 * @param now Unix milliseconds. Injected so the formatting is testable.
 */
export function formatResetIn(
  resetsAt: number | null,
  now: number = Date.now(),
): string | null {
  if (resetsAt === null) return null;
  const seconds = resetsAt - now / 1000;
  // A window whose reset has already passed says nothing useful — and the
  // percentage beside it is from before the reset, so it is not "0% used"
  // either. Better to show the number bare than to date it wrongly.
  if (seconds <= 0) return null;
  const days = Math.floor(seconds / 86_400);
  const hours = Math.floor((seconds % 86_400) / 3_600);
  const minutes = Math.floor((seconds % 3_600) / 60);
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${minutes}m`;
  return `${Math.max(1, minutes)}m`;
}

/**
 * How long ago a reading was written: "2m ago", "3h ago", "5d ago".
 *
 * Null under a minute, which is the case where saying "0m ago" would be noise.
 *
 * @param capturedAt ISO-8601, or null when the provider did not stamp it.
 * @param now Unix milliseconds. Injected so the formatting is testable.
 */
export function formatAgo(
  capturedAt: string | null,
  now: number = Date.now(),
): string | null {
  if (capturedAt === null) return null;
  const at = Date.parse(capturedAt);
  if (Number.isNaN(at)) return null;
  const seconds = (now - at) / 1000;
  if (seconds < 60) return null;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  return `${Math.floor(hours / 24)}d ago`;
}

export type MeterTone = "normal" | "warn" | "danger";

/**
 * Which colour the bar's fill takes.
 *
 * Colour is the *only* signal that changes across these thresholds — no size
 * change and no motion. A status bar that moves is a status bar people stop
 * reading.
 */
export function meterTone(percentUsed: number): MeterTone {
  if (percentUsed > 95) return "danger";
  if (percentUsed > 80) return "warn";
  return "normal";
}

/** Clamps a reading to the 0–100 the bar can actually draw. */
export function meterWidth(percentUsed: number): number {
  return Math.max(0, Math.min(100, percentUsed));
}
