/**
 * Deciding when an agent has stopped working, and what to say about it.
 *
 * A CLI agent does not announce that it is done in any way FlagForge AI could
 * rely on — every one of them prints something different, and the same one
 * prints something different next release. What is reliable is the shape of
 * the output: a burst while it works, then silence while it waits for you.
 *
 * But output on its own is not enough to decide. Every one of these CLIs
 * paints a banner, a tip and a status line when it launches, spends several
 * seconds doing it, and then sits at an empty composer — which looks exactly
 * like an agent finishing a task, and is why a freshly opened workspace used
 * to chime six times for work nobody had asked for.
 *
 * So an announcement needs two things, not one: *the user submitted something
 * to this pane*, and *the output that followed has now been quiet for a
 * while*. Nothing the user did not ask for is ever announced. It is a prompt
 * to go and look, never a claim that the work succeeded — nothing in
 * FlagForge AI treats a quiet terminal as proof of anything, and this must not
 * either.
 */

/** Quiet for this long, after real output, reads as "waiting for you". */
export const QUIET_MS = 8_000;

/** Output shorter than this is a heartbeat, not work worth announcing. */
const MIN_WORK_MS = 1_500;

export type PaneActivity = "idle" | "working" | "settled";

export interface PaneTiming {
  /** When output was first seen in the current burst. Null when never. */
  startedAt: number | null;
  /** When output last arrived. Null when never. */
  lastOutputAt: number | null;
  /**
   * The submission this pane still owes an announcement for. Null when there
   * is nothing owed — either the user has submitted nothing, or the answer to
   * what they did submit has already been announced.
   */
  awaiting: number | null;
  /** The latest submission seen, so the same one never re-arms the pane. */
  submittedAt: number | null;
}

export function emptyTiming(): PaneTiming {
  return {
    startedAt: null,
    lastOutputAt: null,
    awaiting: null,
    submittedAt: null,
  };
}

/**
 * Folds one chunk of output into a pane's timing.
 *
 * A chunk arriving after the pane had already settled starts a new burst, so
 * the work that follows a second prompt is measured on its own.
 */
export function recordOutput(timing: PaneTiming, now: number): PaneTiming {
  const settled =
    timing.lastOutputAt !== null && now - timing.lastOutputAt >= QUIET_MS;

  if (timing.startedAt === null || settled) {
    return { ...timing, startedAt: now, lastOutputAt: now };
  }
  return { ...timing, lastOutputAt: now };
}

/**
 * Folds the user submitting something — a typed Enter, or a prompt sent from
 * elsewhere in the app — into a pane's timing. This is what arms the pane:
 * until it happens, no amount of output will be announced.
 *
 * The burst is deliberately left alone. This is applied by a sweep that may
 * notice the submission a second or two late, by which time real output has
 * already started, and resetting would throw that away.
 */
export function recordPrompt(timing: PaneTiming, at: number): PaneTiming {
  if (timing.submittedAt !== null && at <= timing.submittedAt) return timing;
  return { ...timing, submittedAt: at, awaiting: at };
}

/**
 * ProofSwarm missions are submitted by Rust after the CLI starts, so the
 * renderer never sees an Enter key to record. Rust's persisted dispatch time
 * is the authority: a session start or CLI banner is not a submission.
 */
export function recordAutomatedPrompt(
  timing: PaneTiming,
  dispatchedAt: number | null,
): PaneTiming {
  if (dispatchedAt === null) return timing;
  return recordPrompt(timing, dispatchedAt);
}

/** What a pane is doing right now, from its timing alone. */
export function paneActivity(timing: PaneTiming, now: number): PaneActivity {
  if (timing.lastOutputAt === null) return "idle";
  return now - timing.lastOutputAt < QUIET_MS ? "working" : "settled";
}

/**
 * Whether this pane has just gone quiet and should be announced.
 *
 * Three things have to hold. The user asked for something (`awaiting`); the
 * output being measured came *after* they asked, not before; and it lasted
 * long enough to be work rather than the CLI echoing the Enter key.
 */
export function shouldAnnounce(timing: PaneTiming, now: number): boolean {
  if (timing.awaiting === null) return false;
  if (timing.startedAt === null || timing.lastOutputAt === null) return false;
  if (timing.lastOutputAt < timing.awaiting) return false;
  if (timing.lastOutputAt - timing.startedAt < MIN_WORK_MS) return false;
  return now - timing.lastOutputAt >= QUIET_MS;
}

/**
 * The debt is paid. The pane stays silent — however much it redraws — until
 * the user submits something to it again.
 */
export function markAnnounced(timing: PaneTiming): PaneTiming {
  return { ...timing, awaiting: null };
}

export interface FinishedNotice {
  id: string;
  /** The pane that went quiet. */
  terminalId: string;
  paneName: string;
  workspaceId: string;
  workspaceName: string;
  /** True when the pane is in a workspace other than the one on screen. */
  elsewhere: boolean;
  /**
   * Why the pane needs attention. Missing means the legacy quiet/waiting case.
   *
   * `completed` is a verified result. `ended` is a process that stopped — it
   * may have finished the work, and it may have given up silently; FlagForge AI
   * does not know. Collapsing the two is what let a squad announce five
   * successes when what actually happened was five exits.
   */
  kind?:
    | "waiting"
    | "completed"
    | "ended"
    | "stopped"
    | "failed"
    | "attention"
    | "stalled";
  /** An exact app-level message, when this is not a pane transition. */
  message?: string;
  /**
   * Whether the operator has seen this notice. Missing means unread: notices
   * are born unread, and the titlebar bell's red dot is exactly the count of
   * entries without this flag.
   */
  read?: boolean;
  /** App-level errors stay in the bell until the operator dismisses them. */
  persistent?: boolean;
  at: number;
}

/** Creates a bell notice for an error or warning with no pane to jump to. */
export function appNotice(
  message: string,
  kind: "failed" | "attention" = "failed",
): FinishedNotice {
  const text = message.trim() || "FlagForge AI reported an issue.";
  const key = `app:${kind}:${text}`;
  return {
    id: key,
    terminalId: key,
    paneName: "FlagForge AI",
    workspaceId: "",
    workspaceName: "",
    elsewhere: false,
    kind,
    message: text,
    persistent: true,
    at: Date.now(),
  };
}

/** A just-finished session may be adopted first in its terminal state. */
export function shouldNotifyTerminalTransition(
  previous: string | undefined,
  status: string,
  completedAt: number | null,
  mountedAt: number,
): boolean {
  if (status !== "completed" && status !== "failed") return false;
  if (previous !== undefined) return previous !== status;
  return completedAt !== null && completedAt >= mountedAt - 1_000;
}

/** Runtime and dashboard views of one event may arrive a heartbeat apart. */
export function shouldChimeForNotice(
  lastAt: number | undefined,
  now: number,
  dedupeMs = QUIET_MS,
): boolean {
  return lastAt === undefined || now - lastAt >= dedupeMs;
}

/**
 * The one line the notification bell shows.
 *
 * Says where, and says "waiting" rather than "done": FlagForge AI does not know
 * that the work finished, only that the pane stopped talking.
 */
export function noticeText(notice: FinishedNotice): string {
  if (notice.message !== undefined) return notice.message;
  const suffix = notice.elsewhere ? ` in ${notice.workspaceName}` : "";
  switch (notice.kind ?? "waiting") {
    case "completed":
      return `${notice.paneName} completed its run${suffix}`;
    case "ended":
      // Not "finished" and not "completed": the process is gone, and whether
      // it did the work is a separate question nothing here has answered.
      return `${notice.paneName} stopped running — check what it left${suffix}`;
    case "stopped":
      // The operator asked for this. Reporting their own Stop as a failure
      // needing recovery — in red, assertively — was telling them something
      // had gone wrong when nothing had.
      return `${notice.paneName} was stopped${suffix}`;
    case "stalled":
      // Not about one pane: FlagForge AI has stopped being able to advance the
      // whole swarm, so nothing in it is being briefed, delivered or parsed.
      return `${notice.paneName} is not responding — its agents are not being updated`;
    case "failed":
      return `${notice.paneName} needs recovery${suffix}`;
    case "attention":
      return `${notice.paneName} needs your attention${suffix}`;
    default:
      return `${notice.paneName} is waiting${suffix}`;
  }
}

/** Newest first, and never more than a handful stacked on screen. */
export function addNotice(
  notices: readonly FinishedNotice[],
  notice: FinishedNotice,
  // A five-agent squad may settle together. Keep the whole squad visible,
  // with a little room for another workspace, instead of silently dropping 2.
  limit = 8,
): FinishedNotice[] {
  const kind = notice.kind ?? "waiting";
  return [
    notice,
    ...notices.filter(
      (entry) =>
        entry.id !== notice.id
        && !(
          entry.terminalId === notice.terminalId
          && (entry.kind ?? "waiting") === kind
        ),
    ),
  ].slice(0, limit);
}

export function dismissNotice(
  notices: readonly FinishedNotice[],
  id: string,
): FinishedNotice[] {
  return notices.filter((entry) => entry.id !== id);
}

/** How many notices the operator has not seen yet. */
export function unreadCount(notices: readonly FinishedNotice[]): number {
  return notices.reduce((total, entry) => total + (entry.read ? 0 : 1), 0);
}

/**
 * Marks every notice as read. Returns the *same array* when nothing is
 * unread, for the same reason `expireNotices` does: a fresh array holding
 * identical notices would re-render the list for no change at all.
 */
export function markAllRead(
  notices: readonly FinishedNotice[],
): FinishedNotice[] {
  if (unreadCount(notices) === 0) return notices as FinishedNotice[];
  return notices.map((entry) => ({ ...entry, read: true }));
}

/**
 * Drops notices older than the cutoff, and returns the *same array* when there
 * is nothing to drop.
 *
 * The identity matters. This runs from an effect keyed on the notice list, so
 * a fresh array — even one holding exactly the same notices — schedules the
 * next expiry, which produces another fresh array and re-renders the bell for
 * no change at all.
 */
export function expireNotices(
  notices: FinishedNotice[],
  cutoff: number,
): FinishedNotice[] {
  const kept = notices.filter((entry) => entry.persistent || entry.at > cutoff);
  return kept.length === notices.length ? notices : kept;
}

/**
 * Whether the quiet sweep should announce a pane that has gone silent.
 *
 * A blocked agent goes quiet *because* it is blocked, so the sweep sees the
 * same halt the dashboard already reported — and "is waiting" arriving eight
 * seconds after "needs your attention" is the same news told twice, with a
 * second chime. The dashboard's reading is the specific one, so it wins: the
 * generic waiting notice is only for a pane nothing else has explained.
 */
export function shouldAnnounceWaiting(
  notices: readonly FinishedNotice[],
  terminalId: string,
): boolean {
  return !notices.some(
    (entry) =>
      entry.terminalId === terminalId && (entry.kind ?? "waiting") !== "waiting",
  );
}
