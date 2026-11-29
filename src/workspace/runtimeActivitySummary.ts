import { summarizeRuntimeActivity } from "../lib/api";
import {
  agentDashboardPromptNeedsProviderSummary,
  applyAgentDashboardSummary,
} from "./agentDashboardPrompts";

const MAX_CACHED_SUMMARIES = 256;
const cache = new Map<string, string>();
const inflight = new Map<string, Promise<string | null>>();

function cacheKey(sessionId: string, prompt: string): string {
  return `${sessionId}\n${prompt}`;
}

function remember(key: string, summary: string): void {
  if (cache.has(key)) cache.delete(key);
  cache.set(key, summary);
  while (cache.size > MAX_CACHED_SUMMARIES) {
    const oldest = cache.keys().next().value;
    if (oldest === undefined) break;
    cache.delete(oldest);
  }
}

export function cachedRuntimeActivitySummary(
  sessionId: string,
  prompt: string,
): string | null {
  return cache.get(cacheKey(sessionId, prompt.trim())) ?? null;
}

/**
 * Asks the selected coding CLI for one activity label from the submitted
 * prompt. One in-flight request per session+prompt so the dashboard and the
 * pane header share the same backend turn.
 */
export function requestRuntimeActivitySummary(
  sessionId: string,
  prompt: string,
  providerId: string,
): Promise<string | null> {
  const trimmed = prompt.trim();
  if (sessionId.length === 0 || trimmed.length === 0 || providerId.length === 0) {
    return Promise.resolve(null);
  }
  if (!agentDashboardPromptNeedsProviderSummary(trimmed)) {
    return Promise.resolve(null);
  }
  const key = cacheKey(sessionId, trimmed);
  const cached = cache.get(key);
  if (cached !== undefined) {
    applyAgentDashboardSummary(sessionId, cached);
    return Promise.resolve(cached);
  }
  const pending = inflight.get(key);
  if (pending !== undefined) return pending;

  const request = summarizeRuntimeActivity(sessionId, providerId, trimmed)
    .then((next) => {
      inflight.delete(key);
      if (next === null || next.trim() === "") return null;
      const summary = next.replace(/\s+/g, " ").trim();
      remember(key, summary);
      applyAgentDashboardSummary(sessionId, summary);
      return summary;
    })
    .catch(() => {
      inflight.delete(key);
      return null;
    });
  inflight.set(key, request);
  return request;
}
