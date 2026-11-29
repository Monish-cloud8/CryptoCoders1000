/**
 * What the Builder pane knows about a runtime session.
 *
 * Pure and dependency-free (types only) so it can be unit tested with
 * `node --test`. A running process is not an achievement: nothing here turns a
 * session — however it ends — into a claim that the work succeeded.
 */

import type {
  RuntimeDetection,
  RuntimeOutputEvent,
  RuntimeSessionRecord,
  RuntimeSessionStatus,
} from "../types";
import { launchable } from "./agents.ts";

export const SESSION_STATUS_LABELS: Record<RuntimeSessionStatus, string> = {
  preparing: "Preparing",
  waitingForConfirmation: "Waiting for confirmation",
  starting: "Starting",
  running: "Running",
  stopping: "Stopping",
  stopped: "Stopped",
  completed: "Process exited",
  failed: "Failed",
};

/**
 * Elapsed time is supporting text, so it does not need to invalidate a whole
 * terminal pane every second. Terminal output remains event-driven and is not
 * delayed by this cadence.
 */
export const ELAPSED_CLOCK_MS = 5_000;

/** What the pane renders. Never "succeeded": nothing here verifies anything. */
export type SessionPhase = "inactive" | "starting" | "running" | "finished";

/** Shown in the pane so the milestone's edges are never a surprise. */
export const SESSION_LIMITATIONS: ReadonlyArray<string> = [
  "One terminal session at a time.",
  "Sessions are not resumed after FlagForge AI restarts.",
  "Terminal output is kept in bounded memory for scrollback and never saved to disk.",
  "No task is sent to the CLI automatically — type it yourself.",
  "No proof is created from terminal output yet.",
  "Parallel Builder, Tester and Reviewer sessions come later.",
];

/**
 * The most characters one input message may carry.
 *
 * Rust accepts 256 KiB per message. A unit of a JavaScript string costs at
 * most three bytes of UTF-8, so this size cannot overflow that bound whatever
 * was on the clipboard — emoji, CJK, a diff full of box drawing. Kept well
 * under it rather than exactly at it: the point is that a paste is never
 * refused for its size, not that each message is as full as the wire allows.
 */
export const MAX_INPUT_CHARS = 32 * 1024;

/**
 * Formats a dropped filesystem path the way macOS Terminal does before
 * inserting it into the active command line. The CLI can then recognise an
 * image path as an attachment, while ordinary shells still receive a valid
 * single argument when a filename contains spaces or shell punctuation.
 */
export function shellEscapePath(path: string): string {
  return Array.from(path)
    .map((character) =>
      /^[\p{L}\p{N}\p{M}_.\/:@%+,=\-~]$/u.test(character)
        ? character
        : `\\${character}`,
    )
    .join("");
}

/**
 * One piece of terminal input, as the messages it will be sent in.
 *
 * Typing produces one short string and leaves here unchanged. A paste does
 * not: xterm hands the whole clipboard over in a single `onData` call, so a
 * 1,500-line prompt arrives as one string of tens of kilobytes, and splitting
 * it is this side's job. It used to be sent whole, refused by Rust as too
 * large for one message, and dropped in silence — pasting a real prompt into
 * a pane did nothing whatsoever.
 *
 * Bracketed paste survives the split: the opening marker is in the first
 * piece and the closing one in the last, and a terminal joins a paste that
 * spans several writes — which is exactly how FlagForge AI already dispatches
 * long prompts to an agent. The pieces must arrive in order for that to hold.
 */
export function inputMessages(data: string): string[] {
  if (data.length <= MAX_INPUT_CHARS) return [data];
  const pieces: string[] = [];
  let at = 0;
  while (at < data.length) {
    let end = Math.min(at + MAX_INPUT_CHARS, data.length);
    // Never cut between the halves of a surrogate pair: half of one is not a
    // character, and the two halves sent separately arrive as two replacement
    // characters rather than the one emoji that was copied.
    const lead = data.charCodeAt(end - 1);
    if (end < data.length && lead >= 0xd800 && lead <= 0xdbff) end -= 1;
    pieces.push(data.slice(at, end));
    at = end;
  }
  return pieces;
}

export function isSessionLive(status: RuntimeSessionStatus): boolean {
  return (
    status === "preparing" ||
    status === "waitingForConfirmation" ||
    status === "starting" ||
    status === "running" ||
    status === "stopping"
  );
}

export function sessionPhase(
  session: RuntimeSessionRecord | null,
): SessionPhase {
  if (session === null) return "inactive";
  if (session.status === "starting" || session.status === "preparing") {
    return "starting";
  }
  if (session.status === "running" || session.status === "stopping") {
    return "running";
  }
  return "finished";
}

/**
 * Only agents FlagForge AI found a real, runnable executable for may be
 * launched. That includes the ones whose sign-in could not be confirmed — see
 * `agents.launchable`, which is the single definition of this rule.
 */
export function selectableRuntimes(
  runtimes: RuntimeDetection[] | null,
): RuntimeDetection[] {
  return (runtimes ?? []).filter(launchable);
}

export interface StartAvailability {
  enabled: boolean;
  /** Always spelled out, so a disabled button explains itself. */
  reason: string | null;
}

/**
 * Whether Start session may be offered. Every condition the milestone requires
 * is checked here rather than in the component, so it can be tested.
 */
export function startAvailability(input: {
  projectAccessible: boolean;
  runtimes: RuntimeDetection[] | null;
  session: RuntimeSessionRecord | null;
  /** Application-wide live sessions, when Rust's capacity query has resolved. */
  applicationLiveCount?: number;
  /** Hard application ceiling returned with `applicationLiveCount`. */
  applicationMaximum?: number;
}): StartAvailability {
  if (input.runtimes === null) {
    return {
      enabled: false,
      reason: "Still checking which CLIs are installed.",
    };
  }
  if (!input.projectAccessible) {
    return {
      enabled: false,
      reason: "This project folder cannot be reached right now.",
    };
  }
  if (input.session !== null && isSessionLive(input.session.status)) {
    return {
      enabled: false,
      reason: "A session is already running. Stop it before starting another.",
    };
  }
  if (selectableRuntimes(input.runtimes).length === 0) {
    return {
      enabled: false,
      reason:
        "No coding-agent CLI is ready. Install or sign in to one from Settings.",
    };
  }
  if (
    input.applicationLiveCount !== undefined
    && input.applicationMaximum !== undefined
    && input.applicationLiveCount >= input.applicationMaximum
  ) {
    return {
      enabled: false,
      reason: `FlagForge AI is already running ${input.applicationMaximum} sessions. Stop one before starting another.`,
    };
  }
  return { enabled: true, reason: null };
}

/**
 * Whether an event belongs to the session a pane is showing. Events carry their
 * own session id, so a parallel pane can never render another's output.
 */
export function ownsEvent(
  sessionId: string | null,
  event: { sessionId: string },
): boolean {
  return sessionId !== null && sessionId === event.sessionId;
}

/**
 * Applies a status or exit change to the pane that owns that session — and only
 * while it still owns it.
 *
 * A pane that was restarted holds a new session id, so anything the previous
 * session is still emitting is dropped rather than written over the new one.
 * An event for a session no pane holds is dropped too.
 */
export function patchOwnedSession(
  byTerminal: Readonly<Record<string, RuntimeSessionRecord>>,
  owners: ReadonlyMap<string, string>,
  sessionId: string,
  change: (record: RuntimeSessionRecord) => RuntimeSessionRecord,
): Record<string, RuntimeSessionRecord> {
  const terminalId = owners.get(sessionId);
  if (terminalId === undefined) return byTerminal;

  const existing = byTerminal[terminalId];
  // The pane has moved on: this event belongs to a session it no longer shows.
  if (existing === undefined || existing.id !== sessionId) return byTerminal;

  return { ...byTerminal, [terminalId]: change(existing) };
}

/**
 * Whether an adopted record may replace what a pane already holds.
 *
 * Adoption asks Rust about a session it saw an event for, and several events
 * for one session can be in flight at once. Their replies are not ordered, so a
 * slow answer describing the session as Running could land after the answer
 * describing it as finished — leaving the pane showing a live process that had
 * already exited, which then blocked restart and swallowed its notification.
 *
 * A newer session always wins. For the same session, a record that has ended
 * wins over one that has not, and otherwise the later `completedAt` wins.
 */
export function adoptionSupersedes(
  existing: RuntimeSessionRecord | undefined,
  incoming: RuntimeSessionRecord,
): boolean {
  if (existing === undefined) return true;
  if (existing.id !== incoming.id) {
    // A snapshot and a status-event adoption can finish out of order. Keep
    // the newer pane session even when the older snapshot arrives last.
    if (typeof existing.startedAt === "number" && typeof incoming.startedAt === "number") {
      return (
        incoming.startedAt > existing.startedAt ||
        (incoming.startedAt === existing.startedAt && incoming.id > existing.id)
      );
    }
    return true;
  }
  const wasLive = isSessionLive(existing.status);
  const isLive = isSessionLive(incoming.status);
  if (wasLive !== isLive) return !isLive;
  return (incoming.completedAt ?? 0) >= (existing.completedAt ?? 0);
}

/** Resolves the session id persisted on an agent without letting an obsolete
 * pane-keyed renderer record shadow a freshly restarted dashboard session. */
export function currentPaneSession(
  sessionId: string | null,
  tracked: RuntimeSessionRecord | null,
  dashboardSessions: ReadonlyArray<RuntimeSessionRecord>,
): RuntimeSessionRecord | null {
  if (sessionId === null) return null;
  const dashboard = dashboardSessions.find((session) => session.id === sessionId);
  if (dashboard !== undefined) return dashboard;
  return tracked?.id === sessionId ? tracked : null;
}

/** Orders live events queued while a replay snapshot was loading and removes
 * anything already represented by that snapshot (or duplicated by transport). */
export function unseenRuntimeOutput(
  events: ReadonlyArray<RuntimeOutputEvent>,
  nextSequence: number,
): RuntimeOutputEvent[] {
  const ordered = [...events].sort((left, right) => left.sequence - right.sequence);
  const unseen: RuntimeOutputEvent[] = [];
  let cursor = nextSequence;
  for (const event of ordered) {
    if (event.sequence < cursor) continue;
    unseen.push(event);
    cursor = event.sequence + 1;
  }
  return unseen;
}

/** How a finished session is described. Never as success. */
export function outcomeSummary(session: RuntimeSessionRecord): string {
  const code = session.exitCode;
  const suffix = code === null ? "" : ` (exit code ${code})`;
  switch (session.status) {
    case "stopped":
      return `Stopped from FlagForge AI${suffix}. Nothing has been verified.`;
    case "completed":
      return `The runtime process exited${suffix}. That is not proof the work is done.`;
    case "failed":
      return `The runtime process failed${suffix}.`;
    default:
      return SESSION_STATUS_LABELS[session.status];
  }
}

/** The folder name alone. The full path stays out of the running view. */
export function directoryName(path: string): string {
  const parts = path.split("/").filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

export function workingDirectoryName(session: RuntimeSessionRecord): string {
  return session.workingDirectory === null
    ? "No workspace"
    : directoryName(session.workingDirectory);
}

export function elapsedLabel(
  session: RuntimeSessionRecord,
  now: number,
): string | null {
  if (session.startedAt === null) return null;
  const end = session.completedAt ?? now;
  const seconds = Math.max(0, Math.round((end - session.startedAt) / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  return `${minutes}m ${seconds % 60}s`;
}
