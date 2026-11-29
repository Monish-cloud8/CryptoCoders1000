import assert from "node:assert/strict";
import { test } from "node:test";
import {
  activeRaces,
  activeTaskForTerminal,
  queueableTasks,
} from "./stackTasks.ts";
import type { StackTaskRecord, StackTaskStatus } from "../types";

function task(
  id: string,
  terminal: string,
  status: StackTaskStatus,
  createdAt: number,
  raceId: string | null = null,
): StackTaskRecord {
  return {
    id,
    projectId: "proj",
    workspaceConfigurationId: "ws",
    terminalConfigurationId: terminal,
    prompt: "Do the thing.",
    runtimeId: "claude-code",
    worktreePath: `/repo/.proofstack/wt/${id}`,
    branch: `agent/${id}`,
    baseCommit: "abc",
    port: null,
    status,
    createdAt,
    preparedMs: null,
    setupSummary: null,
    setupEvidence: null,
    snapshotCommit: null,
    mergeCommit: null,
    gate: null,
    gateOverride: null,
    raceId,
    sessionId: null,
  };
}

test("a pane shows its newest open attempt", () => {
  const tasks = [
    task("a", "t1", "failed", 1),
    task("b", "t1", "running", 2),
    task("c", "t2", "running", 3),
  ];
  assert.equal(activeTaskForTerminal(tasks, "t1")?.id, "b");
  assert.equal(activeTaskForTerminal(tasks, "t2")?.id, "c");
});

test("a race is alive while two candidates still stand", () => {
  const tasks = [
    task("a", "t1", "running", 1, "race1"),
    task("b", "t2", "failed", 2, "race1"),
    task("c", "t3", "passed", 3, "race1"),
    // A finished race: winner merged, loser discarded.
    task("d", "t4", "merged", 4, "race2"),
    task("e", "t5", "discarded", 5, "race2"),
    // A lone survivor is not a race any more.
    task("f", "t6", "running", 6, "race3"),
    task("g", "t7", "discarded", 7, "race3"),
    task("h", "t8", "running", 8, null),
  ];
  const races = activeRaces(tasks);
  assert.equal(races.length, 1);
  assert.equal(races[0].raceId, "race1");
  // Failed candidates stay in the comparison; order is oldest first.
  assert.deepEqual(
    races[0].candidates.map((candidate) => candidate.id),
    ["a", "b", "c"],
  );
});

test("the queue offers open attempts in start order, never live race candidates", () => {
  const tasks = [
    task("c", "t3", "passed", 30),
    task("a", "t1", "failed", 10),
    task("b", "t2", "running", 20),
    task("gone", "t4", "merged", 5),
    task("dead", "t5", "discarded", 6),
    task("busy", "t6", "preparing", 40),
    // An unfinished race is picked from, not queued.
    task("r1", "t7", "running", 50, "race1"),
    task("r2", "t8", "passed", 51, "race1"),
  ];
  assert.deepEqual(
    queueableTasks(tasks).map((entry) => entry.id),
    ["a", "b", "c"],
  );
  // Once the race is settled, its survivor is queueable like anything else.
  const settled = [
    task("r1", "t7", "merged", 50, "race1"),
    task("r2", "t8", "passed", 51, "race1"),
  ];
  assert.deepEqual(
    queueableTasks(settled).map((entry) => entry.id),
    ["r2"],
  );
});

test("discarded and merged attempts no longer claim the pane", () => {
  const tasks = [
    task("a", "t1", "discarded", 5),
    task("b", "t1", "merged", 4),
    task("c", "t1", "idle", 1),
  ];
  assert.equal(activeTaskForTerminal(tasks, "t1")?.id, "c");
  assert.equal(
    activeTaskForTerminal([task("a", "t1", "discarded", 5)], "t1"),
    null,
  );
});
