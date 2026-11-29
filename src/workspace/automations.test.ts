import assert from "node:assert/strict";
import { test } from "node:test";
import {
  AUTOMATION_TEMPLATES,
  SCHEDULE_PRESETS,
  describeSchedule,
  isRunLive,
  liveRunFor,
  mergeAutomation,
  mergeRun,
  presetIdFor,
  runStatusPresentation,
  runsFor,
} from "./automations.ts";
import type {
  AutomationRecord,
  AutomationRunRecord,
  AutomationRunStatus,
} from "../types.ts";

function run(
  id: string,
  automationId: string,
  status: AutomationRunStatus,
): AutomationRunRecord {
  return {
    id,
    automationId,
    projectId: "prj",
    trigger: "manual",
    status,
    attempt: 1,
    maxAttempts: 3,
    startedAt: 1_000,
    finishedAt: null,
    worktreePath: "/repo/.proofstack/wt/x",
    branch: "agent/x",
    baseCommit: "abc",
    sessionId: null,
    gate: null,
    filesChanged: null,
    failureReason: null,
    agentSummary: null,
    costUsd: null,
    snapshotCommit: null,
    mergeCommit: null,
    timeline: [],
  };
}

test("every run status presents one word and one tone", () => {
  const statuses: AutomationRunStatus[] = [
    "preparing",
    "skipped",
    "running",
    "verifying",
    "awaitingApproval",
    "passed",
    "failed",
    "cancelled",
    "approved",
    "discarded",
  ];
  for (const status of statuses) {
    const shown = runStatusPresentation(status);
    assert.ok(shown.label.length > 0);
    assert.ok(["run", "ok", "warn", "bad", "mute"].includes(shown.tone));
  }
  assert.equal(runStatusPresentation("awaitingApproval").label, "Needs approval");
  assert.equal(runStatusPresentation("passed").tone, "ok");
  assert.equal(runStatusPresentation("failed").tone, "bad");
});

test("live means the engine still owns the run", () => {
  assert.ok(isRunLive("running"));
  assert.ok(isRunLive("verifying"));
  assert.ok(!isRunLive("awaitingApproval"));
  assert.ok(!isRunLive("passed"));
});

test("schedules describe themselves the way the picker names them", () => {
  for (const preset of SCHEDULE_PRESETS) {
    if (preset.id === "manual") continue;
    assert.equal(describeSchedule(preset.schedule), preset.label);
  }
  assert.equal(describeSchedule(null), "Manual only");
  assert.equal(
    describeSchedule({ days: [2, 4], hour: 23, minute: 30, intervalMinutes: null }),
    "Tuesday, Thursday at 11:30 PM",
  );
  assert.equal(
    describeSchedule({ days: [], hour: 0, minute: 0, intervalMinutes: 120 }),
    "Every 2 hours",
  );
  assert.equal(
    describeSchedule({ days: [0], hour: 0, minute: 5, intervalMinutes: null }),
    "Sundays at 12:05 AM",
  );
});

test("a stored schedule round-trips to its preset id", () => {
  for (const preset of SCHEDULE_PRESETS) {
    assert.equal(presetIdFor(preset.schedule), preset.id);
  }
  assert.equal(
    presetIdFor({ days: [3], hour: 4, minute: 5, intervalMinutes: null }),
    "custom",
  );
});

test("templates prefill a preset the picker actually offers", () => {
  assert.equal(AUTOMATION_TEMPLATES.length, 4);
  for (const template of AUTOMATION_TEMPLATES) {
    assert.ok(
      SCHEDULE_PRESETS.some((preset) => preset.id === template.scheduleId),
      `${template.id} names a real preset`,
    );
    assert.ok(template.prompt.length > 0);
  }
});

test("run filters scope to one automation and find the live run", () => {
  const runs = [
    run("r1", "a1", "passed"),
    run("r2", "a1", "running"),
    run("r3", "a2", "running"),
  ];
  assert.equal(runsFor(runs, "a1").length, 2);
  assert.equal(liveRunFor(runs, "a1")?.id, "r2");
  assert.equal(liveRunFor(runs, "a3"), null);
});

test("merges replace by id and prepend the unknown", () => {
  const runs = [run("r1", "a1", "running")];
  const updated = mergeRun(runs, { ...runs[0], status: "passed" });
  assert.equal(updated.length, 1);
  assert.equal(updated[0].status, "passed");
  const grown = mergeRun(updated, run("r2", "a1", "preparing"));
  assert.equal(grown.length, 2);
  assert.equal(grown[0].id, "r2", "new runs arrive newest-first");

  const automation = {
    id: "a1",
    name: "one",
  } as AutomationRecord;
  const list = mergeAutomation([automation], {
    ...automation,
    name: "renamed",
  });
  assert.equal(list.length, 1);
  assert.equal(list[0].name, "renamed");
});
