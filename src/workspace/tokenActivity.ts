import type { AgentChat } from "./agentChats.ts";
import type { ChatUsage } from "./chatEvents.ts";
import type { TokenActivitySnapshot } from "../types.ts";

export type TokenActivityRange = "daily" | "weekly" | "cumulative";

export interface TokenUsageRecord {
  providerId: string;
  tokens: number;
  timestamp: number;
  dateKey: string;
}

export interface CalendarActivityDay {
  timestamp: number;
  key: string;
  tokens: number;
  level: 0 | 1 | 2 | 3 | 4;
  week: number;
  weekday: number;
}

/**
 * Adds the token fields a CLI actually reported for a completed turn.
 * Missing fields stay missing and therefore contribute nothing; this is a
 * usage total, not an estimate based on message length.
 */
export function tokenCount(usage: ChatUsage | null | undefined): number {
  if (usage === null || usage === undefined) return 0;
  return [usage.inputTokens, usage.outputTokens, usage.cachedInputTokens]
    .map((value) => (typeof value === "number" && Number.isFinite(value) ? value : 0))
    .reduce((total, value) => total + value, 0);
}

/** Local calendar key, so a late-night turn stays on the user's day. */
export function dateKey(timestamp: number): string {
  const date = new Date(timestamp);
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

/** The saved usage reports that can be shown on the desktop surface. */
export function tokenUsageRecords(chats: AgentChat[]): TokenUsageRecord[] {
  return chats.flatMap((chat) => {
    const history = chat.transcript?.usageHistory;
    if (history !== undefined && history.length > 0) {
      return history.flatMap((entry) => {
        const timestamp = Number.isFinite(entry.timestamp)
          ? entry.timestamp
          : chat.updatedAt;
        const tokens = tokenCount(entry.usage);
        if (tokens <= 0 || !Number.isFinite(timestamp)) return [];
        return [
          {
            providerId: chat.providerId,
            tokens,
            timestamp,
            dateKey: dateKey(timestamp),
          },
        ];
      });
    }

    const tokens = tokenCount(chat.transcript?.usage);
    if (tokens <= 0 || !Number.isFinite(chat.updatedAt)) return [];
    return [
      {
        providerId: chat.providerId,
        tokens,
        timestamp: chat.updatedAt,
        dateKey: dateKey(chat.updatedAt),
      },
    ];
  });
}

/** Converts the native scanner's provider records into the UI aggregation shape. */
export function nativeTokenUsageRecords(
  snapshot: TokenActivitySnapshot,
): TokenUsageRecord[] {
  return snapshot.records.flatMap((record) => {
    if (!Number.isFinite(record.tokens) || record.tokens <= 0) return [];
    if (!Number.isFinite(record.timestamp)) return [];
    return [{
      providerId: record.providerId,
      tokens: record.tokens,
      timestamp: record.timestamp,
      dateKey: dateKey(record.timestamp),
    }];
  });
}

function startOfDay(timestamp: number): number {
  const date = new Date(timestamp);
  date.setHours(0, 0, 0, 0);
  return date.getTime();
}

function inRange(
  record: TokenUsageRecord,
  range: TokenActivityRange,
  now: number,
): boolean {
  if (range === "cumulative") return true;
  const age = startOfDay(now) - startOfDay(record.timestamp);
  return age >= 0 && age < (range === "daily" ? 86_400_000 : 7 * 86_400_000);
}

export function totalTokens(
  records: TokenUsageRecord[],
  range: TokenActivityRange,
  now: number,
): number {
  return records
    .filter((record) => inRange(record, range, now))
    .reduce((total, record) => total + record.tokens, 0);
}

export function tokensByProvider(
  records: TokenUsageRecord[],
  range: TokenActivityRange,
  now: number,
): Array<{ providerId: string; tokens: number }> {
  const totals = new Map<string, number>();
  for (const record of records) {
    if (!inRange(record, range, now)) continue;
    totals.set(record.providerId, (totals.get(record.providerId) ?? 0) + record.tokens);
  }
  return [...totals.entries()]
    .map(([providerId, tokens]) => ({ providerId, tokens }))
    .sort((left, right) => right.tokens - left.tokens);
}

export function tokensByDate(
  records: TokenUsageRecord[],
): Map<string, number> {
  const totals = new Map<string, number>();
  for (const record of records) {
    totals.set(record.dateKey, (totals.get(record.dateKey) ?? 0) + record.tokens);
  }
  return totals;
}

function activityLevel(tokens: number, maximum: number): 0 | 1 | 2 | 3 | 4 {
  if (tokens <= 0 || maximum <= 0) return 0;
  const level = Math.ceil((Math.log1p(tokens) / Math.log1p(maximum)) * 4);
  return Math.min(4, Math.max(1, level)) as 1 | 2 | 3 | 4;
}

/** Builds a local-time, Sunday-aligned contribution calendar ending today. */
export function calendarActivity(
  byDate: Map<string, number>,
  now: number,
  count = 365,
): CalendarActivityDay[] {
  if (count <= 0) return [];
  const end = new Date(now);
  end.setHours(0, 0, 0, 0);
  const start = new Date(end);
  start.setDate(end.getDate() - (count - 1));
  const days = Array.from({ length: count }, (_, index) => {
    const date = new Date(start);
    date.setDate(start.getDate() + index);
    const timestamp = date.getTime();
    const key = dateKey(timestamp);
    return {
      timestamp,
      key,
      tokens: byDate.get(key) ?? 0,
      week: Math.floor((index + start.getDay()) / 7),
      weekday: date.getDay(),
    };
  });
  const maximum = Math.max(0, ...days.map((day) => day.tokens));
  return days.map((day) => ({
    ...day,
    level: activityLevel(day.tokens, maximum),
  }));
}
