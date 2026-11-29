import type { StackTaskRecord, StackTaskStatus } from "../types";

/**
 * The attempts a merge queue could land, oldest first — everything still open
 * and not tied up in an unfinished race. Order is the order they were started,
 * which is also the order the queue will replay them in.
 */
export function queueableTasks(tasks: StackTaskRecord[]): StackTaskRecord[] {
  const racing = new Set(
    activeRaces(tasks).flatMap((race) =>
      race.candidates.map((candidate) => candidate.id),
    ),
  );
  return tasks
    .filter(
      (task) =>
        task.status !== "merged" &&
        task.status !== "discarded" &&
        task.status !== "preparing" &&
        !racing.has(task.id),
    )
    .sort((a, b) => a.createdAt - b.createdAt);
}

export interface StackRace {
  raceId: string;
  /** Every candidate still worth comparing, oldest first. */
  candidates: StackTaskRecord[];
}

/**
 * The races still in play: groups of attempts sharing a race id where at
 * least two candidates are neither merged nor discarded. Failed candidates
 * stay listed — "this one broke" is part of the comparison.
 */
export function activeRaces(tasks: StackTaskRecord[]): StackRace[] {
  const groups = new Map<string, StackTaskRecord[]>();
  for (const task of tasks) {
    if (task.raceId === null) continue;
    const list = groups.get(task.raceId) ?? [];
    list.push(task);
    groups.set(task.raceId, list);
  }
  const races: StackRace[] = [];
  for (const [raceId, candidates] of groups) {
    const open = candidates.filter(
      (task) => task.status !== "merged" && task.status !== "discarded",
    );
    if (open.length < 2) continue;
    races.push({
      raceId,
      candidates: open.sort((a, b) => a.createdAt - b.createdAt),
    });
  }
  return races.sort((a, b) => a.candidates[0].createdAt - b.candidates[0].createdAt);
}

/** How long the inline undo stays after a discard. */
export const UNDO_WINDOW_MS = 10_000;

const GONE: ReadonlyArray<StackTaskStatus> = ["discarded", "merged"];

/** The task a pane shows: its newest attempt that has not been closed out. */
export function activeTaskForTerminal(
  tasks: StackTaskRecord[],
  terminalId: string,
): StackTaskRecord | null {
  const open = tasks
    .filter(
      (task) =>
        task.terminalConfigurationId === terminalId &&
        !GONE.includes(task.status),
    )
    .sort((a, b) => b.createdAt - a.createdAt);
  return open[0] ?? null;
}
