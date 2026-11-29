import assert from "node:assert/strict";
import { test } from "node:test";
import {
  formatAgo,
  formatResetIn,
  meterTone,
  meterWidth,
  usageProvidersFor,
  usageReading,
  windowLabel,
  withReading,
  type UsageReading,
} from "./usage.ts";
import { detectionFixture } from "./detectionFixture.ts";

/** 2026-08-06T12:00:00Z, so every case reads as a wall clock. */
const NOW = Date.UTC(2026, 7, 6, 12, 0, 0);
const SECONDS = NOW / 1000;

test("formatResetIn says days and hours for a weekly window", () => {
  assert.equal(
    formatResetIn(SECONDS + 3 * 86_400 + 19 * 3_600, NOW),
    "3d 19h",
  );
});

test("formatResetIn drops to hours and minutes inside a day", () => {
  assert.equal(formatResetIn(SECONDS + 3_600 + 5 * 60, NOW), "1h 5m");
});

test("formatResetIn shows minutes alone in the last hour", () => {
  assert.equal(formatResetIn(SECONDS + 4 * 60, NOW), "4m");
});

test("formatResetIn never rounds a live window down to nothing", () => {
  assert.equal(formatResetIn(SECONDS + 20, NOW), "1m");
});

test("formatResetIn says nothing once the reset has already passed", () => {
  assert.equal(formatResetIn(SECONDS - 60, NOW), null);
  assert.equal(formatResetIn(null, NOW), null);
});

test("formatAgo stays quiet for a reading under a minute old", () => {
  assert.equal(formatAgo(new Date(NOW - 30_000).toISOString(), NOW), null);
});

test("formatAgo counts in the largest unit that fits", () => {
  assert.equal(formatAgo(new Date(NOW - 120_000).toISOString(), NOW), "2m ago");
  assert.equal(
    formatAgo(new Date(NOW - 3 * 3_600_000).toISOString(), NOW),
    "3h ago",
  );
  assert.equal(
    formatAgo(new Date(NOW - 5 * 86_400_000).toISOString(), NOW),
    "5d ago",
  );
});

test("formatAgo refuses to guess from an unparseable stamp", () => {
  assert.equal(formatAgo("not a date", NOW), null);
  assert.equal(formatAgo(null, NOW), null);
});

test("windowLabel maps the names Claude Code uses", () => {
  assert.deepEqual(windowLabel("five_hour", 300), {
    label: "5h",
    named: false,
  });
  assert.deepEqual(windowLabel("seven_day", 10_080), {
    label: "wk",
    named: false,
  });
});

test("windowLabel keeps a model window's name, capitalised", () => {
  assert.deepEqual(windowLabel("seven_day_opus", 10_080), {
    label: "Opus",
    named: true,
  });
  // A tier that did not exist when this was written must still label itself.
  assert.deepEqual(windowLabel("seven_day_fable", 10_080), {
    label: "Fable",
    named: true,
  });
});

test("windowLabel reads Codex's ranked windows from their length", () => {
  assert.deepEqual(windowLabel("primary", 300), { label: "5h", named: false });
  assert.deepEqual(windowLabel("secondary", 10_080), {
    label: "wk",
    named: false,
  });
  assert.deepEqual(windowLabel("primary", 2_880), { label: "2d", named: false });
});

test("windowLabel falls back to the raw key rather than guessing", () => {
  assert.deepEqual(windowLabel("mystery", null), {
    label: "mystery",
    named: true,
  });
});

test("meterTone changes colour only at the thresholds", () => {
  assert.equal(meterTone(0), "normal");
  assert.equal(meterTone(80), "normal");
  assert.equal(meterTone(80.1), "warn");
  assert.equal(meterTone(95), "warn");
  assert.equal(meterTone(95.1), "danger");
  assert.equal(meterTone(100), "danger");
});

test("meterWidth clamps to what the bar can draw", () => {
  assert.equal(meterWidth(-5), 0);
  assert.equal(meterWidth(42), 42);
  assert.equal(meterWidth(140), 100);
});

/* --- readings pushed from the provider that recorded them --- */

test("usageReading draws every window a pushed sample carries", () => {
  const reading = usageReading("claude-code", {
    capturedAt: new Date().toISOString(),
    windows: [
      { key: "five_hour", percentUsed: 7.4, resetsAt: null, windowMinutes: 300 },
      {
        key: "seven_day_opus",
        percentUsed: 14,
        resetsAt: null,
        windowMinutes: 10_080,
      },
    ],
  });

  assert.equal(reading?.unavailable, null);
  assert.deepEqual(
    reading?.windows.map((window) => [window.label, window.percentUsed]),
    [
      ["5h", 7.4],
      ["Opus", 14],
    ],
  );
});

test("a push with nothing in it says why, and never 0%", () => {
  // Claude Code omits `rate_limits` entirely on an API-key account. A meter
  // reading "0% used" there is a flat lie about an account with no limit.
  for (const sample of [null, { capturedAt: null, windows: [] }]) {
    const reading = usageReading("claude-code", sample);
    assert.deepEqual(reading?.windows, []);
    assert.equal(reading?.unavailable, "Open a Claude Code pane to record its usage.");
    assert.equal(reading?.hint, "Open Claude to record usage");
  }
});

test("usageReading has nothing to draw for a provider this build lacks", () => {
  assert.equal(usageReading("some-future-cli", null), null);
});

test("a pushed reading replaces its own provider and no other", () => {
  const reading = (providerId: string, percentUsed: number): UsageReading => ({
    providerId,
    windows: [
      { key: "five_hour", label: "5h", named: false, percentUsed, resetsIn: null },
    ],
    resetsIn: null,
    capturedAgo: null,
    unavailable: null,
    hint: null,
  });
  const before = [reading("claude-code", 7), reading("codex-cli", 40)];

  const after = withReading(before, reading("claude-code", 9));
  assert.deepEqual(
    after.map((entry) => [entry.providerId, entry.windows[0].percentUsed]),
    [
      ["claude-code", 9],
      ["codex-cli", 40],
    ],
  );
  // The array the bar is rendering is never mutated under it.
  assert.equal(before[0].windows[0].percentUsed, 7);

  // A provider that had no reading yet gains one rather than being dropped.
  assert.equal(withReading(before, reading("kimi-cli", 0)).length, 3);
});

/* --- detection drives which meters the bar draws --- */

test("the usage cluster is empty until detection returns", () => {
  assert.deepEqual(usageProvidersFor(null), []);
});

test("an installed Codex is listed and missing Claude and Kimi are not", () => {
  const providers = usageProvidersFor([
    detectionFixture({
      runtimeId: "claude-code",
      displayName: "Claude Code",
      iconKey: "claude",
      installationStatus: "notInstalled",
      readiness: "installationRequired",
      executablePath: null,
    }),
    detectionFixture({
      runtimeId: "codex-cli",
      displayName: "Codex CLI",
      iconKey: "codex",
    }),
    detectionFixture({
      runtimeId: "kimi-cli",
      displayName: "Kimi Code CLI",
      iconKey: "kimi",
      installationStatus: "notInstalled",
      readiness: "installationRequired",
      executablePath: null,
    }),
  ]);

  assert.deepEqual(
    providers.map((provider) => provider.id),
    ["codex-cli"],
  );
  assert.equal(providers[0]?.label, "Codex");
});

test("installed catalog providers keep catalog order", () => {
  const providers = usageProvidersFor([
    detectionFixture({
      runtimeId: "kimi-cli",
      displayName: "Kimi Code CLI",
      iconKey: "kimi",
    }),
    detectionFixture({
      runtimeId: "claude-code",
      displayName: "Claude Code",
      iconKey: "claude",
    }),
  ]);

  assert.deepEqual(
    providers.map((provider) => provider.id),
    ["claude-code", "kimi-cli"],
  );
});

test("Grok is listed from the quota catalog and price-based CLIs are not", () => {
  const providers = usageProvidersFor([
    detectionFixture({
      runtimeId: "grok-build",
      displayName: "Grok Build",
      iconKey: "grok",
    }),
    detectionFixture({
      runtimeId: "opencode",
      displayName: "OpenCode",
      iconKey: "opencode",
    }),
    detectionFixture({
      runtimeId: "codex-cli",
      displayName: "Codex CLI",
      iconKey: "codex",
    }),
  ]);

  assert.deepEqual(
    providers.map((provider) => [provider.id, provider.label, provider.iconKey]),
    [
      ["codex-cli", "Codex", "codex"],
      ["grok-build", "Grok", "grok"],
    ],
  );
});

test("discovered executables and non-CLI runtimes stay off the usage cluster", () => {
  const providers = usageProvidersFor([
    detectionFixture({
      runtimeId: "codex-cli",
      displayName: "Codex CLI",
      iconKey: "codex",
      discovered: true,
    }),
    detectionFixture({
      runtimeId: "shell",
      displayName: "Terminal",
      iconKey: "terminal",
      kind: "shell",
    }),
  ]);

  assert.deepEqual(providers, []);
});
