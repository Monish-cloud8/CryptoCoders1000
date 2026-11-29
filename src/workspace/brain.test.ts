/**
 * What the Manager screen may claim about the CLI brain.
 *
 * Nearly all negative: no invented progress, no model called launched that was
 * only recommended, no hidden Manager session in the usage summary, and no
 * promise that the CLI could not have edited the project.
 */

import assert from "node:assert/strict";
import { test } from "node:test";
import type {
  CliManagerProposalVersion,
  ManagerBrainSession,
  ManagerBrainSessionStatus,
  ManagerBrainView,
} from "../types";
import {
  ANALYSIS_STEPS,
  BRAIN_STATUS_LABELS,
  READ_ONLY_NOTICE,
  analysisStep,
  brainActions,
  brainModelLabel,
  failureAdvice,
  isSettled,
  latestVersion,
  needsAttention,
  repairSummary,
  runtimeChoiceLabel,
  usagePlan,
} from "./brain.ts";

/* --- fixtures --- */

function session(
  overrides: Partial<ManagerBrainSession> = {},
): ManagerBrainSession {
  return {
    id: "brn_1",
    managerRequestId: "mgr_1",
    workspaceConfigurationId: "wsc_1",
    projectId: "prj_1",
    runtimeId: "claude-code",
    runtimeSessionId: "ses_1",
    terminalConfigurationId: null,
    status: "analyzing",
    transport: "capturedStdout",
    requestedModelRecommendation: "opus",
    requestedModelTier: "advanced",
    requestedReasoningLevel: "high",
    confirmedLaunchModel: null,
    attempt: 1,
    questionRound: 0,
    startedAt: 1,
    readyAt: null,
    proposalReceivedAt: null,
    endedAt: null,
    failureCode: null,
    failureSummary: null,
    gitBaseline: null,
    launchNotes: [],
    ...overrides,
  };
}

function version(
  overrides: Partial<CliManagerProposalVersion> = {},
): CliManagerProposalVersion {
  return {
    managerRequestId: "mgr_1",
    version: 1,
    brainSessionId: "brn_1",
    runtimeId: "claude-code",
    proposal: {
      schemaVersion: 1,
      requestId: "mgr_1",
      proposalId: "cpr_1",
      summary: "A plan.",
      complexity: "medium",
      riskLevel: "low",
      confidence: 0.8,
      recommendedAgentCount: 2,
      minimumUsefulAgents: 1,
      maximumUsefulAgents: 3,
      unusedTerminalCount: 4,
      teamSizeReasons: ["The work separates cleanly."],
      rejectedExtraAgentReasons: [],
      assumptions: [],
      uncertainties: [],
      userQuestions: [],
      sharedFolderRisk: "",
      requiresSharedFolderAcknowledgement: false,
      overallAcceptanceCriteria: [],
      overallVerificationPlan: [],
    },
    validation: {
      valid: true,
      schemaValid: true,
      requestMatches: true,
      withinCapacity: true,
      teamSizeValid: true,
      rolesValid: true,
      runtimesValid: true,
      modelsValid: true,
      dependenciesValid: true,
      noCycles: true,
      scopesValid: true,
      promptQualityValid: true,
      acceptanceCriteriaValid: true,
      noUnsafeInstructions: true,
      noPermissionBypass: true,
      noArbitraryCommands: true,
      warnings: [],
      errors: [],
      repairs: [],
      fallbackRequired: false,
    },
    comparison: {
      deterministicAgentCount: 2,
      cliAgentCount: 2,
      majorDifferences: [],
      missingSafetyRoles: [],
      unnecessaryRoles: [],
      scopeDisagreements: [],
      dependencyDisagreements: [],
      runtimeDisagreements: [],
      modelTierDisagreements: [],
      riskDisagreements: [],
      reconciliationActions: [],
    },
    createdAt: 10,
    ...overrides,
  };
}

function view(overrides: Partial<ManagerBrainView> = {}): ManagerBrainView {
  return {
    session: session(),
    versions: [],
    events: [],
    graph: null,
    questions: [],
    canRetry: false,
    canFallBack: true,
    ...overrides,
  };
}

/* --- progress --- */

test("progress is a named step, never a percentage", () => {
  const statuses: ManagerBrainSessionStatus[] = [
    "planned",
    "starting",
    "waitingForCli",
    "ready",
    "analyzing",
    "awaitingProposal",
    "proposalReceived",
  ];

  for (const status of statuses) {
    const label = BRAIN_STATUS_LABELS[status];
    assert.ok(label.length > 0, `${status} has no label`);
    assert.ok(!/%/.test(label), `${status} produced a percentage`);
    assert.ok(!/\d+\s*\/\s*\d+/.test(label), `${status} produced a fraction`);
  }

  // The step advances monotonically through the run.
  const steps = statuses.map(analysisStep);
  for (let index = 1; index < steps.length; index += 1) {
    assert.ok(steps[index] >= steps[index - 1], `${statuses[index]} went backwards`);
  }
  assert.equal(steps[steps.length - 1], ANALYSIS_STEPS.length - 1);
});

test("waiting for a CLI is never described as analyzing", () => {
  assert.equal(BRAIN_STATUS_LABELS.waitingForCli, "Waiting for CLI");
  assert.notEqual(
    BRAIN_STATUS_LABELS.waitingForCli,
    BRAIN_STATUS_LABELS.analyzing,
  );
  // And a session blocked on a login is not described as working either.
  assert.equal(
    BRAIN_STATUS_LABELS.authenticationRequired,
    "Manager requires attention",
  );
  assert.ok(needsAttention(session({ status: "authenticationRequired" })));
  assert.ok(!needsAttention(session({ status: "analyzing" })));
});

test("a settled session stops the poll without being called successful", () => {
  for (const status of [
    "invalidProposal",
    "authenticationRequired",
    "usageLimitReached",
    "failed",
    "cancelled",
  ] as const) {
    assert.ok(isSettled(status), `${status} should stop the poll`);
    assert.notEqual(BRAIN_STATUS_LABELS[status], BRAIN_STATUS_LABELS.proposalReceived);
  }
  for (const status of ["waitingForCli", "analyzing", "awaitingProposal"] as const) {
    assert.ok(!isSettled(status), `${status} must keep waiting`);
  }
});

/* --- what may be said about a model --- */

test("the Manager's model is only called launched when Rust confirmed it", () => {
  assert.equal(brainModelLabel(session()), "opus · recommended");
  assert.equal(
    brainModelLabel(session({ confirmedLaunchModel: "opus" })),
    "opus · launched",
  );
  // A runtime FlagForge AI has no model name for says so, rather than naming one.
  assert.equal(
    brainModelLabel(
      session({
        runtimeId: "codex-cli",
        requestedModelRecommendation: null,
        requestedModelTier: "balanced",
      }),
    ),
    "Balanced tier · CLI default used",
  );
});

/* --- usage --- */

test("the usage summary counts the Manager session rather than hiding it", () => {
  const plan = usagePlan("claude-code", ["codex-cli", "codex-cli", "claude-code"]);

  assert.equal(plan.managerSessions, 1);
  assert.equal(plan.workerSessions, 3);
  assert.deepEqual(plan.byRuntime, [
    { runtimeId: "claude-code", count: 2 },
    { runtimeId: "codex-cli", count: 2 },
  ]);
  // The Manager is inside the per-runtime totals, not beside them.
  const total = plan.byRuntime.reduce((sum, entry) => sum + entry.count, 0);
  assert.equal(total, plan.managerSessions + plan.workerSessions);
});

test("the usage notice never promises free or unlimited, and never quotes money", () => {
  const plan = usagePlan("claude-code", ["codex-cli"]);
  const lower = plan.notice.toLowerCase();

  assert.ok(lower.includes("no api key"));
  assert.ok(!lower.includes("free"));
  assert.ok(!lower.includes("unlimited"));
  assert.ok(!/\$|usd|cost|price/.test(lower), "a currency estimate appeared");
});

test("FlagForge AI's own planner consumes no session at all", () => {
  const plan = usagePlan(null, []);
  assert.equal(plan.managerSessions, 0);
  assert.deepEqual(plan.byRuntime, []);
});

/* --- repairs --- */

test("repairs are concise decision summaries, never reasoning", () => {
  const repaired = version({
    comparison: {
      ...version().comparison,
      reconciliationActions: [
        "FlagForge AI reduced the proposed team from 5 to 3 because two assignments covered the same writable scope.",
        "FlagForge AI added an independent security review.",
      ],
    },
    validation: {
      ...version().validation,
      warnings: ["An agent prompt described work as already done."],
    },
  });

  const summary = repairSummary(view({ versions: [repaired] }));
  assert.ok(summary !== null);
  assert.equal(summary.actions.length, 2);
  assert.equal(summary.warnings.length, 1);
  assert.equal(summary.fellBack, false);
  for (const action of summary.actions) {
    assert.ok(action.length < 240, `an action read like a transcript: ${action}`);
  }
});

test("a rejected proposal is reported as a fallback rather than a plan", () => {
  const rejected = version({
    validation: {
      ...version().validation,
      valid: false,
      fallbackRequired: true,
      errors: ["An agent prompt asked for something FlagForge AI will not send."],
    },
  });

  const summary = repairSummary(view({ versions: [rejected] }));
  assert.ok(summary !== null);
  assert.equal(summary.fellBack, true);
  assert.equal(summary.errors.length, 1);
});

test("the newest version wins and older ones are kept", () => {
  const first = version({ version: 1, createdAt: 10 });
  const second = version({ version: 2, createdAt: 20 });
  // Deliberately out of order: recency is the version number, not the array.
  const latest = latestVersion(view({ versions: [second, first] }));

  assert.equal(latest?.version, 2);
  assert.equal(latestVersion(view({ versions: [] })), null);
});

/* --- actions --- */

test("opening the Manager terminal is always offered while a session exists", () => {
  // Because a login or a permission prompt is answered there, by the person.
  for (const status of [
    "analyzing",
    "authenticationRequired",
    "failed",
    "proposalReceived",
  ] as const) {
    const actions = brainActions(view({ session: session({ status }) }));
    assert.ok(actions.canOpenTerminal, `${status} should offer the terminal`);
  }

  // And never when there is no session to open.
  const none = brainActions(view({ session: session({ runtimeSessionId: null }) }));
  assert.ok(!none.canOpenTerminal);
});

test("falling back to FlagForge AI's own planner is offered whenever the CLI did not deliver", () => {
  const failed = brainActions(
    view({ session: session({ status: "failed" }), canFallBack: true, canRetry: true }),
  );
  assert.ok(failed.canFallBack);
  assert.ok(failed.canRetry);
  assert.ok(failed.canSwitchRuntime);
  assert.ok(!failed.canCancel, "a settled session has nothing to cancel");

  const running = brainActions(view({ session: session({ status: "analyzing" }) }));
  assert.ok(running.canCancel);
  assert.ok(!running.canRetry, "retry is bounded by Rust, not offered mid-run");
});

test("questions are only answerable when the Manager actually asked one", () => {
  const asked = brainActions(
    view({
      session: session({ status: "needsUserInput" }),
      questions: ["Should the theme apply to the terminal panes too?"],
    }),
  );
  assert.ok(asked.canAnswerQuestions);

  const none = brainActions(
    view({ session: session({ status: "needsUserInput" }), questions: [] }),
  );
  assert.ok(!none.canAnswerQuestions);
});

test("no action is offered when FlagForge AI's own planner made the plan", () => {
  const actions = brainActions(view({ session: null }));
  assert.deepEqual(actions, {
    canRetry: false,
    canSwitchRuntime: false,
    canFallBack: false,
    canOpenTerminal: false,
    canCancel: false,
    canAnswerQuestions: false,
  });
});

/* --- failure --- */

test("every failure names a cause and something to do about it", () => {
  const codes = [
    "authenticationRequired",
    "usageLimit",
    "noProposalProduced",
    "proposalNotJson",
    "proposalRejected",
    "proposalTooLarge",
    "contextTooLarge",
    "managerModifiedProject",
    "launchRefused",
    "runtimeNotReady",
    "processExited",
  ] as const;

  for (const failureCode of codes) {
    const advice = failureAdvice(session({ failureCode, status: "failed" }));
    assert.ok(advice !== null && advice.length > 20, `${failureCode} has no advice`);
  }
  // A cancellation is not a failure and needs no advice.
  assert.equal(failureAdvice(session({ failureCode: "cancelled" })), null);
  assert.equal(failureAdvice(session()), null);
  assert.equal(failureAdvice(null), null);
});

test("signing in is described as the user's job, never FlagForge AI's", () => {
  const advice = failureAdvice(
    session({ failureCode: "authenticationRequired", status: "authenticationRequired" }),
  );
  assert.ok(advice !== null);
  assert.ok(advice.includes("never signs in for you"));
  assert.ok(advice.toLowerCase().includes("never reads your credentials"));
});

/* --- honesty about read-only --- */

test("FlagForge AI never claims the Manager could not have edited the project", () => {
  const lower = READ_ONLY_NOTICE.toLowerCase();
  assert.ok(lower.includes("not a guarantee"));
  assert.ok(!lower.includes("cannot edit"));
  assert.ok(!lower.includes("prevents"));
  // And it says what FlagForge AI does instead of promising.
  assert.ok(lower.includes("before and after"));
});

test("the runtime choice reads as a name, and FlagForge AI's own planner says so", () => {
  const names: Record<string, string> = {
    "claude-code": "Claude Code",
    "codex-cli": "Codex CLI",
  };
  const display = (id: string) => names[id] ?? id;

  assert.equal(
    runtimeChoiceLabel(
      {
        runtimeId: "codex-cli",
        reason: "ready",
        alternativeRuntimeId: null,
        authenticationMayBeRequired: false,
      },
      display,
    ),
    "Codex CLI",
  );
  assert.equal(
    runtimeChoiceLabel(
      {
        runtimeId: null,
        reason: "none ready",
        alternativeRuntimeId: null,
        authenticationMayBeRequired: false,
      },
      display,
    ),
    "FlagForge AI's own planner",
  );
});
