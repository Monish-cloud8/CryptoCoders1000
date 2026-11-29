import assert from "node:assert/strict";
import { test } from "node:test";
import type { AgentEventRecord, AgentRunRecord } from "../types";
import {
  builderPaneModel,
  hasActivity,
  plannerPaneModel,
  reviewerPaneModel,
  testerPaneModel,
  type AgentPaneModel,
} from "./panes.ts";

function run(overrides: Partial<AgentRunRecord> = {}): AgentRunRecord {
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
    ...overrides,
  };
}

function event(sequence: number, message: string): AgentEventRecord {
  return {
    id: `evt_${sequence}`,
    projectId: "prj_1",
    taskId: "task_1",
    agentRunId: "run_1",
    sequence,
    eventType: "run_step",
    message,
    createdAt: 1_000 + sequence,
    metadata: {},
  };
}

/** Nothing an agent has not produced may be filled in. */
function assertNoFabricatedActivity(model: AgentPaneModel) {
  assert.deepEqual(model.events, [], `${model.role} showed events`);
  assert.deepEqual(model.filesChanged, [], `${model.role} showed files`);
  assert.deepEqual(model.evidence, [], `${model.role} showed evidence`);
  assert.deepEqual(model.permissionRequests, []);
  assert.equal(model.runId, null);
  assert.equal(model.runtimeId, null);
  assert.equal(model.sessionId, null);
  assert.equal(model.providerId, null);
  assert.equal(model.modelId, null);
  assert.equal(model.tier, null);
  assert.equal(model.startedAt, null);
  assert.equal(model.durationMs, null);
  assert.equal(model.estimatedCostUsd, null);
  assert.equal(model.tokenUsage, null);
  assert.equal(model.commandSummary, null);
  assert.equal(hasActivity(model), false);
}

test("the builder pane reports not started with no runtime or model", () => {
  const model = builderPaneModel();

  assert.equal(model.status, "notStarted");
  assert.equal(model.statusLabel, "Not started");
  assertNoFabricatedActivity(model);
  assert.match(model.message, /own official interface/i);
});

test("starting the builder is disabled and says why", () => {
  const [action] = builderPaneModel().actions;

  assert.equal(action.id, "start-builder");
  assert.equal(action.disabled, true);
  assert.match(action.hint ?? "", /own official interface/i);
});

test("the tester pane claims no runs, results or evidence", () => {
  const model = testerPaneModel();

  assert.equal(model.status, "waiting");
  assert.equal(model.statusLabel, "Waiting");
  assertNoFabricatedActivity(model);
  assert.match(model.message, /no verification evidence yet/i);
  assert.doesNotMatch(model.message, /passed|failed \d|\d+ tests/i);
});

test("the reviewer pane approves nothing", () => {
  const model = reviewerPaneModel();

  assert.equal(model.status, "waiting");
  assertNoFabricatedActivity(model);
  assert.doesNotMatch(model.message, /ready to merge|review complete/i);
  assert.match(model.message, /no review findings/i);
  assert.match(model.message, /nothing has been approved/i);
});

test("inactive agents offer no controls the backend cannot honour", () => {
  for (const model of [
    builderPaneModel(),
    testerPaneModel(),
    reviewerPaneModel(),
  ]) {
    for (const action of model.actions) {
      assert.equal(action.disabled, true, `${model.role}.${action.id}`);
    }
  }
});

test("the planner pane shows a real run, its model and its events", () => {
  const events = [event(1, "Planner run created"), event(2, "Plan saved")];

  const model = plannerPaneModel({
    run: run(),
    events,
    hasPlan: true,
    workingDirectory: "/projects/alpha",
  });

  assert.equal(model.status, "completed");
  assert.equal(model.runId, "run_1");
  assert.equal(model.providerId, "mock");
  assert.equal(model.modelId, "mock-balanced");
  assert.equal(model.tier, "balanced");
  assert.equal(model.durationMs, 400);
  assert.equal(model.estimatedCostUsd, 0);
  assert.equal(model.events.length, 2);
  assert.equal(hasActivity(model), true);
  // The latest operational line, by sequence rather than array order.
  assert.equal(model.message, "Plan saved");
});

test("the planner pane never invents a runtime or token usage", () => {
  const model = plannerPaneModel({
    run: run(),
    events: [event(1, "Planner run created")],
    hasPlan: true,
    workingDirectory: "/projects/alpha",
  });

  assert.equal(model.runtimeId, null);
  assert.equal(model.sessionId, null);
  assert.equal(model.tokenUsage, null);
  assert.deepEqual(model.filesChanged, []);
});

test("a plan without run history says so instead of showing an empty run", () => {
  const model = plannerPaneModel({
    run: null,
    events: [],
    hasPlan: true,
    workingDirectory: "/projects/alpha",
  });

  assert.equal(model.status, "historyUnavailable");
  assert.equal(model.statusLabel, "History unavailable");
  assert.equal(model.events.length, 0);
  assert.match(model.message, /before FlagForge AI recorded planner runs/);
});

test("no task and no run leaves the planner idle", () => {
  const model = plannerPaneModel({
    run: null,
    events: [],
    hasPlan: false,
    workingDirectory: null,
  });

  assert.equal(model.status, "notStarted");
  assertNoFabricatedActivity(model);
  assert.deepEqual(model.actions, []);
});

test("a failed run surfaces its error and keeps its events", () => {
  const model = plannerPaneModel({
    run: run({ status: "failed", errorSummary: "No routable model." }),
    events: [event(1, "Planner run created"), event(2, "No routable model.")],
    hasPlan: false,
    workingDirectory: "/projects/alpha",
  });

  assert.equal(model.status, "failed");
  assert.equal(model.statusLabel, "Failed");
  assert.equal(model.message, "No routable model.");
  assert.equal(model.events.length, 2);
});

test("viewing a plan is disabled until one exists", () => {
  const withoutPlan = plannerPaneModel({
    run: run({ status: "failed" }),
    events: [],
    hasPlan: false,
    workingDirectory: null,
  });
  const withPlan = plannerPaneModel({
    run: run(),
    events: [],
    hasPlan: true,
    workingDirectory: null,
  });

  assert.equal(
    withoutPlan.actions.find((action) => action.id === "view-plan")?.disabled,
    true,
  );
  assert.equal(
    withPlan.actions.find((action) => action.id === "view-plan")?.disabled,
    false,
  );
});

test("no pane offers pause or cancel, which the backend cannot do", () => {
  for (const model of [
    plannerPaneModel({
      run: run(),
      events: [],
      hasPlan: true,
      workingDirectory: null,
    }),
    builderPaneModel(),
    testerPaneModel(),
    reviewerPaneModel(),
  ]) {
    for (const action of model.actions) {
      assert.doesNotMatch(action.id, /pause|cancel|stop/i);
    }
  }
});
