import type { TerminalActivityFile, TerminalActivitySnapshot } from "../types";

export const ACTIVE_FILE_WINDOW_MS = 5_000;

/** Human timing for the compact activity rows. */
export function activityAgeLabel(timestamp: number, now: number): string {
  const seconds = Math.max(0, Math.floor((now - timestamp) / 1_000));
  if (seconds < 1) return "now";
  if (seconds < 60) return `${seconds}s ago`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  return `${hours}h ago`;
}

export function isActiveFile(
  file: TerminalActivityFile,
  now: number,
): boolean {
  return (
    file.operation !== "delete" &&
    now >= file.timestamp &&
    now - file.timestamp <= ACTIVE_FILE_WINDOW_MS
  );
}

export function latestActivityFile(
  snapshot: TerminalActivitySnapshot | null,
): TerminalActivityFile | null {
  return snapshot?.files[0] ?? null;
}

/** The file the activity panel should treat as current. */
export function currentActivityFile(
  snapshot: TerminalActivitySnapshot | null,
  now: number,
): TerminalActivityFile | null {
  if (snapshot === null) return null;
  const recent = snapshot.files.find((file) => isActiveFile(file, now));
  if (recent !== undefined) return recent;
  if (snapshot.activeFile !== null) {
    const active = snapshot.files.find((file) => file.path === snapshot.activeFile);
    if (active !== undefined) return active;
  }
  return latestActivityFile(snapshot);
}

const GENERIC_ACTIVITY_SUMMARIES = new Set([
  "Working…",
  "Waiting for activity…",
]);

/** Plain-language line for the Currently Doing section. */
export function activityDoingLabel(
  snapshot: TerminalActivitySnapshot | null,
  sessionLive: boolean,
  summary: string | null,
  idleFallback: string,
): string {
  if (!sessionLive) return idleFallback;
  if (snapshot?.currentTask) return snapshot.currentTask;
  if (
    snapshot?.currentCommandStatus === "running" &&
    snapshot.currentCommand !== null &&
    snapshot.currentCommand.length > 0
  ) {
    return `Running ${snapshot.currentCommand}`;
  }
  if (summary !== null && !GENERIC_ACTIVITY_SUMMARIES.has(summary)) {
    return summary;
  }
  return idleFallback;
}

/** Exact session ownership check used by the listener and its tests. */
export function activityBelongsToSession(
  snapshot: TerminalActivitySnapshot,
  sessionId: string,
): boolean {
  return snapshot.sessionId === sessionId;
}

/** Also guard during render, before the new session's effect subscribes. */
export function activityForSession(
  snapshot: TerminalActivitySnapshot | null,
  sessionId: string | null,
): TerminalActivitySnapshot | null {
  return snapshot !== null && sessionId !== null && activityBelongsToSession(snapshot, sessionId)
    ? snapshot
    : null;
}
