/**
 * What the Manager screen is allowed to say.
 *
 * Mostly negative: no invented progress, no "complete" from a process exiting,
 * and no model described as launched that was never sent.
 */

import assert from "node:assert/strict";
import { test } from "node:test";
import type {
  ManagerState,
  ManagerTask,
  ManagerTaskGraph,
  PromptDispatchRecord,
} from "../types";
import {
  approvalBlockers,
  assignmentViews,
  dependencyTitles,
  launchSummary,
  modelLabel,
  orderedTasks,
  overallStatus,
  reasoningLabel,
  teamHeadline,
  writesFiles,
} from "./manager.ts";

/* --- fixtures --- */

function task(overrides: Partial<ManagerTask> = {}): ManagerTask {
  return {
    id: "t0",
    managerRequestId: "mgr_1",
    title: "Implement the change",
    objective: "Add a settings page with a theme toggle.",
    role: "generalBuilder",
    status: "ready",
    priority: 0,
    dependencies: [],
    canRunInParallel: true,
    estimatedComplexity: "medium",
    estimatedFiles: 4,
    relevantFiles: ["src/pages/Settings.tsx"],
    allowedScope: ["src/pages/Settings.tsx"],
    prohibitedScope: ["Anything else"],
    acceptanceCriteria: ["The toggle survives a restart."],
    expectedDeliverables: ["The change and the files touched."],
    proofRequirements: ["Build result"],
    assignedTerminalConfigurationId: "trm_0",
    routing: {
      selectedRuntimeId: "codex-cli",
      selectedRuntimeReason: "A contained implementation task.",
      fallbackRuntimeId: "claude-code",
      confidence: 0.75,
      runtimeCapabilitiesUsed: [],
    },
    model: {
      runtimeId: "codex-cli",
      recommendedModelId: null,
      selectedModelTier: "balanced",
      selectedReasoningLevel: null,
      fallbackModelId: null,
      reasons: [],
      confidence: 0.8,
      estimatedContextSize: 20_000,
      upgradeConditions: [],
      source: "FlagForge AI local model catalog",
      confirmedModelId: null,
      confirmedReasoningLevel: null,
      launchNotes: [],
    },
    generatedPrompt: "ROLE\nYou are the Builder.",
    promptVersion: 1,
    promptQuality: {
      isSpecific: true,
      hasClearObjective: true,
      hasBoundedScope: true,
      hasAcceptanceCriteria: true,
      hasVerificationInstructions: true,
      hasExpectedDeliverable: true,
      avoidsConflictingInstructions: true,
      avoidsUnnecessaryContext: true,
      warnings: [],
      score: 100,
    },
    ...overrides,
  };
}

function graph(tasks: ManagerTask[]): ManagerTaskGraph {
  return {
    managerRequestId: "mgr_1",
    tasks,
    criterionAssignments: [],
    requiresSharedFolderAcknowledgement: false,
    sharedFolderNotes: [],
  };
}

function state(
  tasks: ManagerTask[],
  overrides: Partial<ManagerState> = {},
): ManagerState {
  return {
    request: {
      id: "mgr_1",
      workspaceConfigurationId: "wsc_1",
      projectId: "prj_1",
      userRequest: "Add a settings page.",
      createdAt: 1,
      updatedAt: 1,
      status: "approved",
      constraints: {
        protectedPaths: [],
        preferredRuntimeIds: [],
        requireIndependentReview: null,
        requireTests: null,
      },
      maximumAgents: null,
      userBudgetPreference: "balanced",
      sharedFolderAcknowledged: false,
      approvedAt: 2,
    },
    graph: graph(tasks),
    dispatches: [],
    events: [],
    capacity: {
      availableTerminals: 6,
      totalTerminals: 6,
      maximumConcurrent: 8,
      readyRuntimeIds: ["claude-code", "codex-cli"],
    },
    dispatchStatus: {},
    blockedReasons: {},
    ...overrides,
  };
}

/* --- what may be claimed about a model --- */

test("a model is only called launched once Rust confirms it was sent", () => {
  // Codex documents no model names, so nothing was chosen for it.
  const codex = task();
  assert.equal(modelLabel(codex), "Balanced tier · recommendation only");
  assert.equal(reasoningLabel(codex), null);

  // Claude has an alias, but before launch it is still only a recommendation.
  const claude = task({
    model: {
      ...codex.model,
      runtimeId: "claude-code",
      recommendedModelId: "opus",
      selectedModelTier: "advanced",
      selectedReasoningLevel: "high",
    },
  });
  assert.equal(modelLabel(claude), "opus · recommended");
  assert.equal(reasoningLabel(claude), "High effort · recommended");

  // After launch, and only then, it reports what really went on the line.
  const launched = task({
    model: {
      ...claude.model,
      confirmedModelId: "opus",
      confirmedReasoningLevel: "high",
    },
  });
  assert.equal(modelLabel(launched), "opus · launched");
  assert.equal(reasoningLabel(launched), "High effort");
});

test("a recommendation the CLI would not take is reported as its default", () => {
  const fellBack = task({
    model: {
      ...task().model,
      recommendedModelId: "opus",
      launchNotes: ["Codex CLI launches with its own configured model."],
    },
  });
  assert.equal(modelLabel(fellBack), "Balanced tier · CLI default used");
  assert.ok(!modelLabel(fellBack).includes("opus"));
});

/* --- the dependency graph --- */

test("the graph reads in dependency order", () => {
  const built = graph([
    task({ id: "review", role: "reviewer", dependencies: ["build"] }),
    task({ id: "build" }),
    task({ id: "test", role: "tester", dependencies: ["build"] }),
  ]);

  const order = orderedTasks(built).map((entry) => entry.id);
  assert.equal(order[0], "build");
  assert.ok(order.indexOf("review") > order.indexOf("build"));
  assert.ok(order.indexOf("test") > order.indexOf("build"));
  assert.equal(order.length, 3);

  assert.deepEqual(
    dependencyTitles(built, built.tasks[0]),
    ["Implement the change"],
  );
});

test("a cyclic graph still renders every task rather than losing one", () => {
  // Rust refuses to approve this; the screen must not silently drop a card.
  const cyclic = graph([
    task({ id: "a", dependencies: ["b"] }),
    task({ id: "b", dependencies: ["a"] }),
  ]);
  assert.equal(orderedTasks(cyclic).length, 2);
});

/* --- the launch summary --- */

test("the final confirmation counts exactly what will start", () => {
  const built = graph([
    task({ id: "fe", role: "frontendBuilder", routing: { ...task().routing, selectedRuntimeId: "codex-cli" } }),
    task({ id: "be", role: "backendBuilder", routing: { ...task().routing, selectedRuntimeId: "codex-cli" } }),
    task({
      id: "rev",
      role: "reviewer",
      dependencies: ["fe", "be"],
      routing: { ...task().routing, selectedRuntimeId: "claude-code" },
    }),
  ]);

  const summary = launchSummary(built, 8);
  assert.equal(summary.agents, 3);
  assert.equal(summary.parallel, 2);
  assert.equal(summary.waiting, 1);
  assert.equal(summary.unusedTerminals, 5);
  assert.deepEqual(summary.byRuntime, [
    { runtimeId: "codex-cli", count: 2 },
    { runtimeId: "claude-code", count: 1 },
  ]);
});

test("the team headline names the terminals that stay idle", () => {
  assert.equal(
    teamHeadline({
      recommendedAgentCount: 2,
      minimumUsefulAgents: 1,
      maximumUsefulAgents: 4,
      availableTerminalCount: 6,
      reasons: [],
      rejectedExtraAgents: [],
      confidence: 0.8,
      parallelizableWorkstreams: 1,
      sequentialWorkstreams: 1,
    }),
    "2 agents, with 4 ready terminals left idle",
  );
});

/* --- what the dashboard may say --- */

test("nothing is called complete because a process exited", () => {
  const ended = state([task({ status: "ended" })]);
  const summary = overallStatus(ended);

  assert.ok(summary.includes("ended"));
  assert.ok(!summary.includes("verified"));
  assert.ok(!summary.includes("complete"));

  // Verified is a separate, stronger word and only appears for that status.
  assert.ok(overallStatus(state([task({ status: "completed" })])).includes("verified"));
});

test("no progress percentage is ever produced", () => {
  for (const status of ["running", "ended", "failed", "waitingForDependency"] as const) {
    const summary = overallStatus(state([task({ status })]));
    assert.ok(!/%/.test(summary), `${status} produced a percentage`);
    assert.ok(!/\d+\s*\/\s*\d+/.test(summary), `${status} produced a fraction`);
  }
});

test("an approved plan that has not started says so plainly", () => {
  assert.equal(
    overallStatus(state([task({ status: "ready" })])),
    "Approved — nothing started yet",
  );
});

test("each assignment row shows why it cannot be sent, and offers a retry", () => {
  const failed: PromptDispatchRecord = {
    id: "dsp_1",
    managerRequestId: "mgr_1",
    managerTaskId: "t0",
    terminalConfigurationId: "trm_0",
    runtimeSessionId: "ses_1",
    promptVersion: 1,
    status: "failed",
    createdAt: 1,
    dispatchedAt: null,
    failureSummary: "The session did not accept that input.",
  };
  const views = assignmentViews(
    state([task()], {
      dispatches: [failed],
      dispatchStatus: { t0: "readyToDispatch" },
      blockedReasons: {},
    }),
  );

  assert.equal(views.length, 1);
  assert.equal(views[0].status, "readyToDispatch");
  assert.equal(views[0].canRetry, true);
  assert.equal(views[0].sent, false);

  const waiting = assignmentViews(
    state([task({ status: "waitingForDependency" })], {
      dispatchStatus: { t0: "waitingForDependency" },
      blockedReasons: { t0: "This assignment is still waiting on another one." },
    }),
  );
  assert.equal(
    waiting[0].blockedReason,
    "This assignment is still waiting on another one.",
  );
  assert.equal(waiting[0].canRetry, false);
});

test("a sent assignment is not offered a second send", () => {
  const views = assignmentViews(
    state([task()], { dispatchStatus: { t0: "dispatched" } }),
  );
  assert.equal(views[0].sent, true);
  assert.equal(views[0].canRetry, false);
});

/* --- approval --- */

test("a plan cannot be approved past a weak prompt or an empty team", () => {
  assert.deepEqual(approvalBlockers(graph([task()]), false), []);

  const weak = task({
    promptQuality: { ...task().promptQuality, hasAcceptanceCriteria: false, score: 40 },
  });
  assert.deepEqual(approvalBlockers(graph([weak]), false), [
    "“Implement the change” has no acceptance criteria.",
  ]);

  assert.deepEqual(approvalBlockers(graph([]), false), [
    "This plan has no agents in it.",
  ]);
});

test("an assignment with no terminal yet is approvable, because one gets made", () => {
  // This used to block approval outright, which made any plan bigger than the
  // workspace unapprovable. Allocation now creates the shortfall at approval,
  // and a plan that genuinely cannot fit is refused by Rust's own preview.
  const homeless = task({ assignedTerminalConfigurationId: null });
  assert.deepEqual(approvalBlockers(graph([homeless]), false), []);
});

test("several writable agents in one folder must be accepted first", () => {
  const shared: ManagerTaskGraph = {
    ...graph([task({ id: "fe", role: "frontendBuilder" }), task({ id: "be", role: "backendBuilder" })]),
    requiresSharedFolderAcknowledgement: true,
  };

  assert.ok(
    approvalBlockers(shared, false).some((entry) =>
      entry.includes("same folder"),
    ),
  );
  assert.deepEqual(approvalBlockers(shared, true), []);
});

test("only the roles that change files count as writers", () => {
  assert.equal(writesFiles("generalBuilder"), true);
  assert.equal(writesFiles("frontendBuilder"), true);
  assert.equal(writesFiles("integrationAgent"), true);
  assert.equal(writesFiles("reviewer"), false);
  assert.equal(writesFiles("tester"), false);
  assert.equal(writesFiles("securityReviewer"), false);
});
