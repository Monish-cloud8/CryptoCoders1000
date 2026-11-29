import assert from "node:assert/strict";
import { test } from "node:test";
import type { AgentRunRecord, PlanResult } from "../types";
import { deriveProof, type ProofSummary } from "./proof.ts";

/** Only the fields the proof view reads. Cast because the record is large. */
function planResult(overrides: Record<string, unknown> = {}): PlanResult {
  return {
    context: { totalEntriesScanned: 120, totalContextChars: 4_200 },
    classification: { complexity: "medium", confidence: 0.82 },
    decision: {
      selectedProviderId: "mock",
      selectedModelId: "mock-balanced",
      selectedTier: "balanced",
    },
    plan: {
      implementationSteps: [{}, {}, {}],
      acceptanceCriteria: [{}, {}],
      risks: [{}],
      changedFiles: [],
    },
    ...overrides,
  } as unknown as PlanResult;
}

function plannerRun(): AgentRunRecord {
  return {
    id: "run_1",
    projectId: "prj_1",
    taskId: "task_1",
    role: "planner",
    status: "completed",
    selectedModelTier: "balanced",
    providerId: "mock",
    modelId: "mock-balanced",
    startedAt: 1_000,
    completedAt: 1_400,
    durationMs: 400,
    estimatedCostUsd: 0,
    parentRunId: null,
    errorSummary: null,
  };
}

function section(summary: ProofSummary, id: string) {
  const found = summary.sections.find((entry) => entry.id === id);
  assert.ok(found, `missing the ${id} section`);
  return found;
}

/** Every string the proof pane actually puts on screen. */
function visibleText(summary: ProofSummary): string {
  return [
    summary.headline,
    summary.readiness,
    summary.statement,
    ...summary.sections.flatMap((entry) => [
      entry.title,
      entry.statusLabel,
      entry.summary,
      ...entry.items.flatMap((item) => [item.label, item.detail]),
    ]),
  ].join(" | ");
}

test("nothing is verified and nothing is shippable without evidence", () => {
  for (const summary of [
    deriveProof({ result: null, plannerRun: null, plannerEventCount: 0 }),
    deriveProof({
      result: planResult(),
      plannerRun: plannerRun(),
      plannerEventCount: 9,
    }),
  ]) {
    assert.equal(summary.readyToShip, false);
    assert.equal(summary.verified, false);

    const rendered = visibleText(summary);
    assert.doesNotMatch(rendered, /verified/i);
    assert.doesNotMatch(rendered, /ready to merge/i);
    // "Ready to ship" may only ever appear as "Not ready to ship".
    assert.doesNotMatch(rendered, /(?<!not )ready to ship/i);
    assert.doesNotMatch(rendered, /all tests pass|tests passed/i);
    assert.doesNotMatch(rendered, /approved\b(?! or rejected)/i);
  }
});

test("build, test, visual and review proof are unavailable at this milestone", () => {
  const summary = deriveProof({
    result: planResult(),
    plannerRun: plannerRun(),
    plannerEventCount: 9,
  });

  for (const id of ["build", "test", "visual", "review"]) {
    const found = section(summary, id);
    assert.equal(found.status, "notAvailable", id);
    assert.equal(found.statusLabel, "Not available yet.", id);
    assert.deepEqual(found.items, [], `${id} listed evidence`);
  }
});

test("with no plan there is no proof at all", () => {
  const summary = deriveProof({
    result: null,
    plannerRun: null,
    plannerEventCount: 0,
  });

  assert.equal(summary.headline, "No proof recorded yet");
  assert.equal(summary.readiness, "Awaiting planning");
  assert.ok(summary.sections.every((entry) => entry.status === "notAvailable"));
});

test("a real plan yields planning proof and a not-ready verdict", () => {
  const summary = deriveProof({
    result: planResult(),
    plannerRun: plannerRun(),
    plannerEventCount: 9,
  });
  const planning = section(summary, "planning");

  assert.equal(summary.headline, "Planning only");
  assert.equal(summary.readiness, "Not ready to ship");
  assert.equal(planning.status, "recorded");
  assert.ok(planning.items.every((item) => item.recorded));

  const labels = planning.items.map((item) => item.label);
  assert.deepEqual(labels, [
    "Context prepared",
    "Task classified",
    "Model selected",
    "Plan generated",
    "Planner run recorded",
    "Files modified",
    "Commands executed",
  ]);
});

test("planning proof states plainly that nothing was changed or executed", () => {
  const planning = section(
    deriveProof({
      result: planResult(),
      plannerRun: plannerRun(),
      plannerEventCount: 9,
    }),
    "planning",
  );
  const detail = (label: string) =>
    planning.items.find((item) => item.label === label)?.detail ?? "";

  assert.match(detail("Files modified"), /^None\./);
  assert.match(detail("Commands executed"), /^None\./);
  assert.match(detail("Planner run recorded"), /9 ordered events/);
});

test("a legacy plan without a run does not claim run history", () => {
  const planning = section(
    deriveProof({
      result: planResult(),
      plannerRun: null,
      plannerEventCount: 0,
    }),
    "planning",
  );
  const item = planning.items.find(
    (entry) => entry.label === "Planner run recorded",
  );

  assert.equal(item?.recorded, false);
  assert.match(item?.detail ?? "", /No run history/);
});

test("the differentiator stays visible", () => {
  const summary = deriveProof({
    result: null,
    plannerRun: null,
    plannerEventCount: 0,
  });

  assert.equal(
    summary.statement,
    "Agents do not claim work is complete. They provide proof.",
  );
});
