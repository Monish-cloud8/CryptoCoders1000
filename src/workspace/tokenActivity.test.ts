import assert from "node:assert/strict";
import { test } from "node:test";
import {
  calendarActivity,
  dateKey,
  nativeTokenUsageRecords,
  tokenCount,
  tokenUsageRecords,
  tokensByProvider,
  totalTokens,
} from "./tokenActivity.ts";

const NOW = new Date(2026, 7, 30, 17, 0, 0).getTime();

function chat(
  providerId: string,
  timestamp: number,
  usage: { inputTokens: number | null; outputTokens: number | null; cachedInputTokens: number | null },
  usageHistory?: Array<{
    usage: { inputTokens: number | null; outputTokens: number | null; cachedInputTokens: number | null };
    timestamp: number;
  }>,
) {
  return {
    id: `${providerId}-${timestamp}`,
    agentId: "agent-1",
    title: "Usage",
    providerId,
    modelId: "",
    effort: "",
    createdAt: timestamp,
    updatedAt: timestamp,
    sessionId: null,
    messageCount: 1,
    transcript: {
      events: [],
      working: false,
      ready: true,
      model: null,
      structured: true,
      usage,
      usageHistory,
    },
  };
}

test("counts only the fields the CLI reported", () => {
  assert.equal(
    tokenCount({ inputTokens: 100, outputTokens: 25, cachedInputTokens: 10, costUsd: null }),
    135,
  );
  assert.equal(tokenCount(null), 0);
});

test("uses the local calendar day for activity records", () => {
  assert.equal(dateKey(NOW), "2026-08-30");
});

test("aggregates today's usage by provider and ignores older reports", () => {
  const records = tokenUsageRecords([
    chat("claude-code", NOW - 60_000, {
      inputTokens: 100,
      outputTokens: 50,
      cachedInputTokens: null,
    }),
    chat("codex-cli", NOW - 2 * 86_400_000, {
      inputTokens: 900,
      outputTokens: 100,
      cachedInputTokens: null,
    }),
    chat("claude-code", NOW - 6 * 86_400_000, {
      inputTokens: 20,
      outputTokens: 10,
      cachedInputTokens: null,
    }),
  ]);

  assert.equal(totalTokens(records, "daily", NOW), 150);
  assert.deepEqual(tokensByProvider(records, "daily", NOW), [
    { providerId: "claude-code", tokens: 150 },
  ]);
  assert.equal(totalTokens(records, "weekly", NOW), 1_180);
  assert.equal(totalTokens(records, "cumulative", NOW), 1_180);
});

test("uses every saved turn when a chat has usage history", () => {
  const records = tokenUsageRecords([
    chat(
      "claude-code",
      NOW,
      { inputTokens: 80, outputTokens: 20, cachedInputTokens: null },
      [
        {
          timestamp: NOW - 20 * 60_000,
          usage: { inputTokens: 100, outputTokens: 50, cachedInputTokens: null },
        },
        {
          timestamp: NOW,
          usage: { inputTokens: 80, outputTokens: 20, cachedInputTokens: null },
        },
      ],
    ),
  ]);

  assert.equal(totalTokens(records, "daily", NOW), 250);
});

test("maps native records into local-day UI records", () => {
  const records = nativeTokenUsageRecords({
    scannedAt: NOW,
    providers: [],
    records: [
      { providerId: "claude-code", tokens: 320, timestamp: NOW },
      { providerId: "codex-cli", tokens: 45, timestamp: NOW - 8 * 86_400_000 },
    ],
  });

  assert.deepEqual(records, [
    {
      providerId: "claude-code",
      tokens: 320,
      timestamp: NOW,
      dateKey: "2026-08-30",
    },
    {
      providerId: "codex-cli",
      tokens: 45,
      timestamp: NOW - 8 * 86_400_000,
      dateKey: "2026-08-22",
    },
  ]);
});

test("builds a Sunday-aligned calendar across month and year boundaries", () => {
  const now = new Date(2026, 0, 2, 17, 0, 0).getTime();
  const totals = new Map([
    ["2025-12-30", 10],
    ["2026-01-02", 1_000],
  ]);
  const days = calendarActivity(totals, now, 5);

  assert.deepEqual(
    days.map(({ key, tokens, week, weekday }) => ({ key, tokens, week, weekday })),
    [
      { key: "2025-12-29", tokens: 0, week: 0, weekday: 1 },
      { key: "2025-12-30", tokens: 10, week: 0, weekday: 2 },
      { key: "2025-12-31", tokens: 0, week: 0, weekday: 3 },
      { key: "2026-01-01", tokens: 0, week: 0, weekday: 4 },
      { key: "2026-01-02", tokens: 1_000, week: 0, weekday: 5 },
    ],
  );
  assert.equal(days[0].level, 0);
  assert.equal(days[1].level > 0, true);
  assert.equal(days[4].level, 4);
});

test("returns exactly 365 calendar days and handles empty activity", () => {
  const days = calendarActivity(new Map(), NOW);

  assert.equal(days.length, 365);
  assert.equal(days[0].key, "2025-08-31");
  assert.equal(days.at(-1)?.key, "2026-08-30");
  assert.equal(days.every((day) => day.level === 0 && day.tokens === 0), true);
});

test("keeps leap day as its own local calendar cell", () => {
  const now = new Date(2024, 2, 1, 12, 0, 0).getTime();
  const days = calendarActivity(new Map([["2024-02-29", 42]]), now, 3);

  assert.deepEqual(days.map((day) => day.key), ["2024-02-28", "2024-02-29", "2024-03-01"]);
  assert.equal(days[1].tokens, 42);
  assert.equal(days[1].level, 4);
});
