/**
 * What the conversational Manager screen is allowed to say.
 *
 * Mostly negative: one active planner and never two contradictory ones, no
 * model called launched that was only recommended, no percentage, no session
 * that exited described as complete, and no worker started before approval.
 */

import assert from "node:assert/strict";
import { test } from "node:test";
import type {
  ConversationView,
  ManagerBrainSession,
  ManagerBrainView,
  ManagerConversation,
  ManagerConversationMessage,
  ManagerState,
  ManagerTask,
  ManagerTaskGraph,
  ModelConfirmation,
  PromptDispatchStatus,
  AgentCompletionReport,
  VerificationResult,
  VerificationStatus,
  VerificationType,
} from "../types";
import type { ClarificationQuestion } from "../types";
import {
  ACTIVITY_LABELS,
  AUTONOMY_LABELS,
  COMPOSER_PLACEHOLDER,
  EMPTY_BODY,
  EMPTY_HEADING,
  STARTER_CHIPS,
  activeConstraints,
  activityRows,
  awaitingApproval,
  canSend,
  composerAction,
  conversationHeadline,
  idleTerminals,
  looksLikeLog,
  managerModelLine,
  managerSource,
  messageBlocks,
  plannerLabel,
  proposalCard,
  referencedFiles,
  canSkip,
  canSubmitAnswer,
  clarificationBlocker,
  emptyDraft,
  openQuestions,
  optionKeyMove,
  SUBMIT_LABELS,
  allocationNote,
  allocationSummary,
  scrollBehavior,
  settingsSummary,
  toggleOption,
  workingLine,
  shouldPoll,
  timeline,
  assignmentVerdict,
  verificationLines,
  VERDICT_LABELS,
  VERIFICATION_LABELS,
} from "./conversation.ts";

/* --- fixtures --- */

function task(overrides: Partial<ManagerTask> = {}): ManagerTask {
  return {
    id: "t0",
    managerRequestId: "mgr_1",
    title: "Round the Settings button",
    objective: "Increase the border radius and smooth the hover transition.",
    role: "frontendBuilder",
    status: "ready",
    priority: 0,
    dependencies: [],
    canRunInParallel: true,
    estimatedComplexity: "low",
    estimatedFiles: 1,
    relevantFiles: ["src/pages/Settings.tsx"],
    allowedScope: ["src/pages/Settings.tsx"],
    prohibitedScope: ["Anything else"],
    acceptanceCriteria: ["The radius changed and hover and focus still work."],
    expectedDeliverables: ["The change and the files touched."],
    proofRequirements: ["A screenshot of the hover and focus states."],
    assignedTerminalConfigurationId: "trm_0",
    routing: {
      selectedRuntimeId: "claude-code",
      selectedRuntimeReason: "ready",
      fallbackRuntimeId: null,
      confidence: 0.9,
      runtimeCapabilitiesUsed: [],
    },
    model: {
      runtimeId: "claude-code",
      recommendedModelId: "sonnet",
      selectedModelTier: "balanced",
      selectedReasoningLevel: "high",
      fallbackModelId: null,
      reasons: [],
      confidence: 0.8,
      estimatedContextSize: 4_000,
      upgradeConditions: [],
      source: "catalog",
      confirmedModelId: null,
      confirmedReasoningLevel: null,
      launchNotes: [],
    },
    generatedPrompt: "ROLE\n…",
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
      score: 92,
    },
    ...overrides,
  };
}

function graph(tasks: ManagerTask[] = [task()]): ManagerTaskGraph {
  return {
    managerRequestId: "mgr_1",
    tasks,
    criterionAssignments: [],
    requiresSharedFolderAcknowledgement: false,
    sharedFolderNotes: [],
  };
}

function conversation(
  overrides: Partial<ManagerConversation> = {},
): ManagerConversation {
  return {
    id: "cnv_1",
    workspaceConfigurationId: "wsc_1",
    projectId: "prj_1",
    activeRequestId: "mgr_1",
    status: "awaitingApproval",
    createdAt: 1,
    updatedAt: 2,
    summary: {
      currentGoal: "",
      activeConstraints: [],
      previousAttempts: [],
      rejectedApproaches: [],
      activeAssignments: [],
      unresolvedErrors: [],
      latestVerifiedState: "",
      expectedNextStep: "",
    },
    currentGoal: "Make the Settings button more rounded.",
    activeConstraints: [],
    selectedManagerRuntime: "automatic",
    selectedManagerModelPreference: "automatic",
    selectedQualityPreference: "balanced",
    maximumAgents: null,
    autonomyMode: "guided",
    ...overrides,
  };
}

function message(
  overrides: Partial<ManagerConversationMessage> = {},
): ManagerConversationMessage {
  return {
    id: "cms_1",
    conversationId: "cnv_1",
    requestId: "mgr_1",
    author: "manager",
    messageType: "managerSummary",
    content: "I read this as a small, contained change.",
    createdAt: 10,
    relatedAssignmentIds: [],
    relatedEventIds: [],
    proposalVersion: null,
    ...overrides,
  };
}

function state(overrides: Partial<ManagerState> = {}): ManagerState {
  return {
    request: {
      id: "mgr_1",
      workspaceConfigurationId: "wsc_1",
      projectId: "prj_1",
      userRequest: "Make the Settings button more rounded.",
      createdAt: 1,
      updatedAt: 2,
      status: "proposed",
      constraints: {
        protectedPaths: [],
        preferredRuntimeIds: [],
        requireIndependentReview: null,
        requireTests: null,
      },
      maximumAgents: null,
      userBudgetPreference: "balanced",
      sharedFolderAcknowledged: false,
      approvedAt: null,
    },
    graph: graph(),
    dispatches: [],
    events: [],
    capacity: {
      availableTerminals: 4,
      totalTerminals: 4,
      maximumConcurrent: 4,
      readyRuntimeIds: ["claude-code"],
    },
    dispatchStatus: {},
    blockedReasons: {},
    reports: {},
    verifications: {},
    ...overrides,
  };
}

const SONNET: ModelConfirmation = {
  recommendedLabel: "Claude Sonnet 5",
  requestedModelId: null,
  confirmedModelId: null,
  note: "FlagForge AI asked for Claude Sonnet 5 by sending the documented `sonnet` alias.",
};

function brainSession(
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
    requestedModelRecommendation: "sonnet",
    requestedModelTier: "balanced",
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

function brain(session: ManagerBrainSession | null): ManagerBrainView {
  return {
    session,
    versions: [],
    events: [],
    graph: null,
    questions: [],
    canRetry: false,
    canFallBack: true,
  };
}

function view(overrides: Partial<ConversationView> = {}): ConversationView {
  return {
    conversation: conversation(),
    messages: [message()],
    brain: brain(brainSession()),
    state: state(),
    options: {
      choice: {
        runtimeId: "claude-code",
        reason: "Ready, and FlagForge AI can ask it to think harder for planning.",
        alternativeRuntimeId: null,
        authenticationMayBeRequired: false,
      },
      capacity: state().capacity,
      recommendedTier: "balanced",
      tierReasons: [],
      recommendedModelId: "sonnet",
      usageNotice:
        "This starts one Claude Code or Codex CLI session using your signed-in account allowance.",
      apiKeyNotice:
        "Uses your signed-in Claude Code or Codex CLI allowance. No API key required.",
    },
    managerModel: SONNET,
    clarifications: [],
    allocation: null,
    working: false,
    ...overrides,
  };
}

function question(
  overrides: Partial<ClarificationQuestion> = {},
): ClarificationQuestion {
  return {
    id: "clq_mgr_1_0",
    conversationId: "cnv_1",
    requestId: "mgr_1",
    question: "Before I plan this, what should be preserved?",
    description: "Deleting the whole project would take the build setup with it.",
    type: "singleChoice",
    options: [
      { id: "keep-structure", label: "Keep the project structure", description: "" },
      { id: "keep-branding", label: "Keep branding and navigation", description: "" },
      { id: "clean-module", label: "Start from a clean app module", description: "" },
    ],
    allowCustomAnswer: true,
    blocking: true,
    createdAt: 5,
    answeredAt: null,
    selectedOptionIds: [],
    customAnswer: null,
    ...overrides,
  };
}

const name = (id: string) => (id === "claude-code" ? "Claude Code" : "Codex CLI");
const terminal = (id: string | null) => (id === null ? "No terminal" : "Terminal 1");

/* --- the empty state --- */

test("the empty state asks one question and shows no settings", () => {
  assert.equal(EMPTY_HEADING, "What are you building?");
  assert.match(EMPTY_BODY, /smallest useful agent team/);
  assert.equal(STARTER_CHIPS.length, 4);
  // Compact starters, not finished requests the user did not write.
  for (const chip of STARTER_CHIPS) {
    assert.ok(chip.label.length <= 24, `${chip.label} is a chip, not a paragraph`);
    assert.ok(chip.seed.length > 0);
  }
  assert.match(COMPOSER_PLACEHOLDER, /paste an error/);
});

test("an empty conversation reads as new rather than as finished", () => {
  const empty = view({
    conversation: conversation({ status: "idle", activeRequestId: null }),
    messages: [],
    brain: null,
    state: state({ request: null, graph: null }),
  });
  assert.equal(conversationHeadline(empty), "New conversation");
  assert.equal(awaitingApproval(empty), false);
  assert.equal(shouldPoll(empty), false);
});

/* --- the composer --- */

test("Enter sends and Shift+Enter breaks the line", () => {
  assert.equal(composerAction({ key: "Enter", shiftKey: false }), "send");
  assert.equal(composerAction({ key: "Enter", shiftKey: true }), "newline");
  assert.equal(composerAction({ key: "a", shiftKey: false }), "ignore");
});

test("Enter mid-composition belongs to the input method, not the composer", () => {
  assert.equal(
    composerAction({ key: "Enter", shiftKey: false, isComposing: true }),
    "ignore",
  );
});

test("a modifier held with Enter never commits a half-typed line", () => {
  for (const held of [{ metaKey: true }, { ctrlKey: true }, { altKey: true }]) {
    assert.equal(
      composerAction({ key: "Enter", shiftKey: false, ...held }),
      "newline",
    );
  }
});

test("nothing is sent while the Manager is working or the draft is blank", () => {
  assert.equal(canSend("Add a settings page", false), true);
  assert.equal(canSend("   ", false), false);
  assert.equal(canSend("Add a settings page", true), false);
});

/* --- message rendering --- */

test("a fenced code block is separated from the prose around it", () => {
  const blocks = messageBlocks("Here is the bug:\n```ts\nconst a = 1;\n```\nFix it.");
  assert.deepEqual(
    blocks.map((block) => block.kind),
    ["text", "code", "text"],
  );
  assert.equal(blocks[1].content, "const a = 1;");
  assert.equal(blocks[0].content, "Here is the bug:");
});

test("a pasted stack trace renders as code even with no fence around it", () => {
  const pasted =
    "TypeError: undefined is not a function\n    at render (src/App.tsx:42)\n    at run (src/main.tsx:9)";
  assert.ok(looksLikeLog(pasted));
  const blocks = messageBlocks(pasted);
  assert.equal(blocks.length, 1);
  assert.equal(blocks[0].kind, "code");
});

test("ordinary prose is never mistaken for a log", () => {
  const prose =
    "Make the Settings button more rounded. There is an error in how it looks at the moment.";
  assert.equal(looksLikeLog(prose), false);
  assert.equal(messageBlocks(prose)[0].kind, "text");
});

test("a long message keeps every line rather than being truncated", () => {
  const long = Array.from({ length: 200 }, (_, i) => `line ${i}`).join("\n");
  const rendered = messageBlocks(long)
    .map((block) => block.content)
    .join("\n");
  assert.ok(rendered.includes("line 199"));
});

test("files named in a message are surfaced back to the user", () => {
  const files = referencedFiles(
    "The bug is in src/pages/Settings.tsx and maybe src-tauri/src/session.rs too.",
  );
  assert.deepEqual(files, ["src/pages/Settings.tsx", "src-tauri/src/session.rs"]);
});

test("the timeline is ordered oldest first whatever order it arrives in", () => {
  const ordered = timeline([
    message({ id: "b", createdAt: 20 }),
    message({ id: "a", createdAt: 10 }),
  ]);
  assert.deepEqual(
    ordered.map((entry) => entry.id),
    ["a", "b"],
  );
});

/* --- one honest Manager source --- */

test("the local planner never claims to use a CLI allowance", () => {
  const local = view({
    brain: null,
    options: {
      ...view().options,
      choice: {
        runtimeId: null,
        reason: "You chose FlagForge AI's own planner.",
        alternativeRuntimeId: null,
        authenticationMayBeRequired: false,
      },
    },
  });
  const source = managerSource(local, name);
  assert.equal(source.label, "FlagForge AI's own planner");
  assert.equal(source.usesCli, false);
  // The contradiction this test exists to prevent.
  assert.equal(source.apiKeyNote, null);
  assert.ok(!/allowance is used|Claude/.test(source.usageNote.replace(/none of your account allowance is used/, "")));
  assert.match(source.usageNote, /No CLI session is started/);
});

test("a CLI Manager says whose allowance it spends and that no key is needed", () => {
  const source = managerSource(view(), name);
  assert.equal(source.label, "Claude Code");
  assert.equal(source.usesCli, true);
  assert.match(source.apiKeyNote ?? "", /No API key required/);
  assert.equal(source.attention, null);
});

test("a CLI that wants a login says so instead of pretending to work", () => {
  const source = managerSource(
    view({ brain: brain(brainSession({ status: "authenticationRequired" })) }),
    name,
  );
  assert.match(source.attention ?? "", /requires attention/);
  assert.match(source.attention ?? "", /never signs in for you/);
  // And it never offers an API key as the way out.
  assert.ok(!/api key/i.test(source.attention ?? "") || /No API key/.test(source.attention ?? ""));
});

/* --- the model --- */

test("Claude Sonnet 5 is recommended, and an alias is never called confirmed", () => {
  assert.equal(managerModelLine(SONNET), "Claude Sonnet 5 · recommended");
  assert.equal(
    managerModelLine({ ...SONNET, requestedModelId: "sonnet" }),
    "Claude Sonnet 5 · requested, not confirmed",
  );
  // Only a real confirmation from a CLI could produce this line.
  assert.equal(
    managerModelLine({ ...SONNET, confirmedModelId: "claude-sonnet-5" }),
    "claude-sonnet-5 · confirmed",
  );
});

test("the compact summary names the model, the mode and the ceiling", () => {
  const label = plannerLabel(managerSource(view(), name), SONNET);
  assert.equal(
    settingsSummary(conversation({ maximumAgents: 4 }), label),
    "Claude Sonnet 5 · recommended · Guided · Up to 4 agents",
  );
  assert.match(
    settingsSummary(conversation(), label),
    /Team size chosen per request/,
  );
  assert.equal(AUTONOMY_LABELS.guided, "Guided");
});

test("the local planner is named in the summary, and no model is", () => {
  const local = view({
    brain: null,
    options: {
      ...view().options,
      choice: {
        runtimeId: null,
        reason: "No coding-agent CLI is ready.",
        alternativeRuntimeId: null,
        authenticationMayBeRequired: false,
      },
    },
  });
  const label = plannerLabel(managerSource(local, name), SONNET);
  assert.equal(label, "FlagForge AI's own planner");
  // The contradiction this exists to prevent: a model beside the local planner.
  assert.ok(!/Sonnet|model/i.test(settingsSummary(local.conversation, label)));
});

/* --- the inline proposal --- */

test("the proposal card shows the team, the runtime, the model and the idle terminals", () => {
  const card = proposalCard(view(), name, terminal);
  assert.ok(card !== null);
  assert.equal(card.agentCount, 1);
  assert.equal(card.agents[0].roleLabel, "Frontend builder");
  assert.equal(card.agents[0].runtimeLabel, "Claude Code");
  assert.equal(card.agents[0].modelLabel, "sonnet · recommended");
  assert.equal(card.agents[0].effortLabel, "high effort");
  assert.equal(card.unusedTerminals, 3);
  assert.deepEqual(card.agents[0].dependsOn, []);
  assert.ok(card.verificationPlan.length > 0);
});

test("the card carries the Manager's own reasons rather than a stock sentence", () => {
  const card = proposalCard(
    view({
      messages: [
        message({
          content:
            "I read this as a small, contained change.\n· Both changes are in the same component.\n· A separate tester would add usage for no gain.",
        }),
      ],
    }),
    name,
    terminal,
  );
  assert.deepEqual(card?.reasons, [
    "Both changes are in the same component.",
    "A separate tester would add usage for no gain.",
  ]);
});

test("there is no card once the plan has been approved", () => {
  const approved = view({
    state: state({ request: { ...state().request!, status: "running" } }),
  });
  assert.equal(proposalCard(approved, name, terminal), null);
  assert.equal(awaitingApproval(approved), false);
});

test("dependencies are named on the assignment that waits for them", () => {
  const first = task({ id: "t0", title: "Build the API" });
  const second = task({ id: "t1", title: "Test the API", dependencies: ["t0"] });
  const card = proposalCard(
    view({ state: state({ graph: graph([first, second]) }) }),
    name,
    terminal,
  );
  assert.deepEqual(card?.agents[1].dependsOn, ["Build the API"]);
});

/* --- agent activity --- */

test("nothing is running before approval, whatever else is true", () => {
  const rows = activityRows(view(), name, SONNET);
  const workers = rows.filter((row) => row.taskId !== null);
  assert.equal(workers.length, 1);
  assert.equal(workers[0].state, "awaitingApproval");
  assert.equal(ACTIVITY_LABELS.awaitingApproval, "Waiting for your approval");
});

test("a session that exited is awaiting verification, never complete", () => {
  const ended = view({
    conversation: conversation({ status: "running" }),
    state: state({
      request: { ...state().request!, status: "running" },
      graph: graph([task({ status: "ended" })]),
      dispatchStatus: { t0: "dispatched" as PromptDispatchStatus },
    }),
  });
  const row = activityRows(ended, name, SONNET).find((entry) => entry.taskId === "t0");
  assert.equal(row?.state, "awaitingVerification");
  assert.match(row?.detail ?? "", /not treat that as proof/);
  assert.notEqual(row?.state, "completed");
});

test("only a verified assignment is ever called complete", () => {
  const done = view({
    state: state({
      request: { ...state().request!, status: "running" },
      graph: graph([task({ status: "completed" })]),
    }),
  });
  const row = activityRows(done, name, SONNET).find((entry) => entry.taskId === "t0");
  assert.equal(row?.state, "completed");
});

test("the states track what the dispatcher really reports", () => {
  const cases: Array<[PromptDispatchStatus, string]> = [
    ["waitingForDependency", "waitingForDependency"],
    ["waitingForTerminal", "waitingForTerminal"],
    ["startingSession", "waitingForCli"],
    ["readyToDispatch", "starting"],
    ["dispatched", "promptDispatched"],
    ["failed", "failed"],
  ];
  for (const [dispatch, expected] of cases) {
    const running = view({
      state: state({
        request: { ...state().request!, status: "running" },
        dispatchStatus: { t0: dispatch },
      }),
    });
    const row = activityRows(running, name, SONNET).find((entry) => entry.taskId === "t0");
    assert.equal(row?.state, expected, `${dispatch} should read as ${expected}`);
  }
});

test("in manual mode a ready CLI waits for the user rather than being sent to", () => {
  const manual = view({
    conversation: conversation({ status: "running", autonomyMode: "manual" }),
    state: state({
      request: { ...state().request!, status: "running" },
      dispatchStatus: { t0: "readyToDispatch" },
    }),
  });
  const row = activityRows(manual, name, SONNET).find((entry) => entry.taskId === "t0");
  assert.equal(row?.state, "needsAttention");
});

test("the Manager's own row is listed first and owns no terminal", () => {
  const rows = activityRows(view(), name, SONNET);
  assert.equal(rows[0].title, "Manager Brain");
  assert.equal(rows[0].terminalConfigurationId, null);
  assert.equal(rows[0].state, "planning");
  assert.equal(rows[0].modelLabel, "Claude Sonnet 5 · recommended");
});

test("no activity row ever carries a percentage", () => {
  const rows = activityRows(
    view({
      state: state({
        request: { ...state().request!, status: "running" },
        dispatchStatus: { t0: "dispatched" },
      }),
    }),
    name,
    SONNET,
  );
  for (const row of rows) {
    assert.ok(!/%/.test(row.detail), `${row.detail} must not claim progress`);
    assert.ok(!/\d+ of \d+ done/.test(row.detail));
  }
});

/* --- polling and constraints --- */

test("polling stops when nothing is in flight and never because output went quiet", () => {
  assert.equal(shouldPoll(view({ working: true })), true);
  assert.equal(
    shouldPoll(
      view({ state: state({ request: { ...state().request!, status: "running" } }) }),
    ),
    true,
  );
  assert.equal(shouldPoll(view({ working: false })), false);
});

test("an approved ProofSwarm proposal is saved planning state, not running work", () => {
  const approved = view({
    state: state({ request: { ...state().request!, status: "approved" } }),
    swarmProposal: {
      status: "approved",
    } as NonNullable<ConversationView["swarmProposal"]>,
  });
  assert.equal(shouldPoll(approved), false);
});

test("a constraint the user stated is shown, not silently applied", () => {
  const constrained = view({
    conversation: conversation({
      activeConstraints: ["Do not change src-tauri/src/session.rs."],
      summary: {
        ...conversation().summary,
        activeConstraints: ["Keep the team as small as possible."],
      },
    }),
  });
  assert.deepEqual(activeConstraints(constrained), [
    "Do not change src-tauri/src/session.rs.",
    "Keep the team as small as possible.",
  ]);
});

test("idle terminals are counted from the plan rather than assumed to be busy", () => {
  assert.equal(idleTerminals(state()), 3);
  assert.equal(idleTerminals(state({ graph: null })), 4);
});

test("a viewer who asked for less motion gets no scripted scroll animation", () => {
  assert.equal(scrollBehavior(true), "auto");
  assert.equal(scrollBehavior(false), "smooth");
});


/* --- inline clarification --- */

test("a single-choice question keeps exactly one answer", () => {
  const single = question();
  let draft = emptyDraft();
  draft = toggleOption(single, draft, "keep-structure");
  assert.deepEqual(draft.selected, ["keep-structure"]);
  draft = toggleOption(single, draft, "clean-module");
  assert.deepEqual(draft.selected, ["clean-module"], "the first choice is replaced");
  // Clicking the chosen one again clears it rather than trapping the user.
  draft = toggleOption(single, draft, "clean-module");
  assert.deepEqual(draft.selected, []);
});

test("a multiple-choice question accumulates and removes answers", () => {
  const many = question({
    type: "multipleChoice",
    options: [
      { id: "daily", label: "Daily completion tracking", description: "" },
      { id: "streaks", label: "Streaks", description: "" },
      { id: "stats", label: "Statistics", description: "" },
    ],
  });
  let draft = emptyDraft();
  draft = toggleOption(many, draft, "daily");
  draft = toggleOption(many, draft, "streaks");
  assert.deepEqual(draft.selected, ["daily", "streaks"]);
  draft = toggleOption(many, draft, "daily");
  assert.deepEqual(draft.selected, ["streaks"]);
});

test("an option the question never offered cannot be selected", () => {
  const draft = toggleOption(question(), emptyDraft(), "not-an-option");
  assert.deepEqual(draft.selected, [], "the renderer cannot invent an answer");
});

test("an answer needs a choice or words, and a free-text question takes words", () => {
  const single = question();
  assert.equal(canSubmitAnswer(single, emptyDraft()), false);
  assert.equal(
    canSubmitAnswer(single, { selected: ["keep-structure"], custom: "" }),
    true,
  );
  assert.equal(canSubmitAnswer(single, { selected: [], custom: "  " }), false);
  assert.equal(
    canSubmitAnswer(single, { selected: [], custom: "keep the icons" }),
    true,
  );

  const free = question({ type: "freeText", options: [] });
  assert.equal(
    canSubmitAnswer(free, { selected: [], custom: "a habit tracker" }),
    true,
  );
});

test("an already-answered question cannot be answered twice", () => {
  const done = question({ answeredAt: 9, selectedOptionIds: ["keep-structure"] });
  assert.equal(canSubmitAnswer(done, { selected: ["clean-module"], custom: "" }), false);
});

test("only a question the Manager called optional may be skipped", () => {
  assert.equal(canSkip(question({ blocking: true })), false);
  assert.equal(canSkip(question({ blocking: false })), true);
  assert.equal(canSkip(question({ blocking: false, answeredAt: 3 })), false);
});

test("arrow keys move between options and wrap at both ends", () => {
  assert.equal(optionKeyMove("ArrowDown", 0, 3), 1);
  assert.equal(optionKeyMove("ArrowDown", 2, 3), 0);
  assert.equal(optionKeyMove("ArrowUp", 0, 3), 2);
  assert.equal(optionKeyMove("ArrowRight", 1, 3), 2);
  assert.equal(optionKeyMove("Home", 2, 3), 0);
  assert.equal(optionKeyMove("End", 0, 3), 2);
  assert.equal(optionKeyMove("Enter", 0, 3), null, "not a movement key");
  assert.equal(optionKeyMove("ArrowDown", 0, 0), null);
});

test("a blocking question stops approval and says why", () => {
  const blocked = view({ clarifications: [question()] });
  assert.equal(openQuestions(blocked).length, 1);
  assert.match(clarificationBlocker(blocked) ?? "", /Answer the Manager/);

  // Answered: nothing is blocked any more.
  const answered = view({
    clarifications: [question({ answeredAt: 9, selectedOptionIds: ["keep-structure"] })],
  });
  assert.equal(openQuestions(answered).length, 0);
  assert.equal(clarificationBlocker(answered), null);
});

test("an optional question never blocks approval", () => {
  const optional = view({ clarifications: [question({ blocking: false })] });
  assert.equal(openQuestions(optional).length, 1);
  assert.equal(clarificationBlocker(optional), null);
});

test("two blocking questions are counted rather than reported one at a time", () => {
  const two = view({
    clarifications: [question(), question({ id: "clq_mgr_1_1", createdAt: 6 })],
  });
  assert.match(clarificationBlocker(two) ?? "", /2 questions/);
});

test("the working line names a stage and never a percentage", () => {
  const working = view({ working: true });
  for (let tick = 0; tick < 6; tick += 1) {
    const line = workingLine(working, tick);
    assert.ok(line.length > 0);
    assert.ok(!/%|\d+ of \d+/.test(line), `${line} must not claim progress`);
  }
  // A question outranks every other stage: that is what is really happening.
  assert.equal(
    workingLine(view({ working: true, clarifications: [question()] }), 0),
    "I need one detail before planning",
  );
});

test("an open question outranks a stale plan in the header", () => {
  const waiting = view({
    conversation: conversation({ status: "awaitingApproval" }),
    clarifications: [question()],
  });
  assert.equal(conversationHeadline(waiting), "I need one detail before planning");

  // Answered, and the ordinary status is back.
  const done = view({
    conversation: conversation({ status: "awaitingApproval" }),
    clarifications: [question({ answeredAt: 9, selectedOptionIds: ["keep-structure"] })],
  });
  assert.equal(done.clarifications.length, 1);
  assert.equal(conversationHeadline(done), "Plan ready for your approval");
});

/* --- terminal allocation --- */

function allocation(
  overrides: Partial<import("../types").AllocationPlan> = {},
): import("../types").AllocationPlan {
  return {
    decisions: [
      {
        assignmentId: "t0",
        requestedRuntime: "claude-code",
        selectedTerminalConfigurationId: "trm_0",
        allocationType: "reusedExisting",
        reuseReason: "Terminal 1 was idle and already set to this runtime.",
        creationReason: null,
        previousTerminalState: "idle",
        requiresNewTerminal: false,
        warnings: [],
        displayName: "Agent 1 · Frontend Builder",
      },
    ],
    reused: 1,
    created: 0,
    blocked: 0,
    leftAlone: 3,
    byRuntime: [["claude-code", 1]],
    capacityProblem: null,
    ...overrides,
  };
}

test("the approval summary says what will be reused and what will be created", () => {
  const lines = allocationSummary(
    allocation({ reused: 2, created: 2, byRuntime: [["claude-code", 3], ["codex-cli", 1]] }),
    (id) => (id === "claude-code" ? "Claude Code" : "Codex CLI"),
  );
  const text = lines.join(" | ");
  assert.match(text, /start 4 agents/);
  assert.match(text, /reuse 2 existing terminals/);
  assert.match(text, /create 2 new terminals/);
  assert.match(text, /3 Claude Code sessions/);
  assert.match(text, /1 Codex CLI session\b/);
  assert.match(text, /signed-in CLI allowances/);
  assert.match(text, /leave 3 existing terminals unchanged/);
});

test("terminal creation is never hidden from the approval card", () => {
  const card = proposalCard(
    view({ allocation: allocation({ reused: 0, created: 2 }) }),
    name,
    terminal,
  );
  assert.ok(card !== null);
  assert.ok(card.willDo.some((line) => line.includes("create 2 new terminals")));
});

test("a plan that does not fit blocks approval and says why", () => {
  const tight = view({
    allocation: allocation({
      created: 1,
      blocked: 3,
      capacityProblem:
        "3 of 4 assignments cannot be started right now. Reduce the team, or stop a session you no longer need.",
    }),
  });
  const card = proposalCard(tight, name, terminal);
  assert.match(card?.capacityProblem ?? "", /cannot be started/);
  assert.match(card?.capacityProblem ?? "", /Reduce the team/);
});

test("an absent allocation is nothing to report rather than a crash", () => {
  assert.deepEqual(allocationSummary(null, name), []);
  const card = proposalCard(view({ allocation: null }), name, terminal);
  assert.deepEqual(card?.willDo, []);
  assert.equal(card?.capacityProblem, null);
});

test("how a terminal was obtained is shown on its activity row", () => {
  assert.match(
    allocationNote(allocation(), "t0") ?? "",
    /idle and already set to this runtime/,
  );
  assert.match(
    allocationNote(
      allocation({
        decisions: [
          {
            ...allocation().decisions[0],
            allocationType: "createdNew",
            reuseReason: null,
            creationReason: "No idle terminal was free, so FlagForge AI is creating one.",
          },
        ],
      }),
      "t0",
    ) ?? "",
    /creating one/,
  );
  assert.equal(allocationNote(allocation(), "nobody"), null);
});

test("the prompt's own progress is reported separately from the dispatcher's", () => {
  // "Sent" and "accepted" are different facts and stay different words.
  assert.equal(SUBMIT_LABELS.submissionSent, "Assignment submitted");
  assert.equal(SUBMIT_LABELS.submissionConfirmed, "Assignment accepted");
  assert.notEqual(SUBMIT_LABELS.submissionSent, SUBMIT_LABELS.submissionConfirmed);
  assert.equal(SUBMIT_LABELS.promptWritten, "Assignment written");
});

test("no message anywhere tells the user to press Enter", () => {
  // The whole milestone: FlagForge AI submits, the user does not.
  const everything = [
    ...Object.values(SUBMIT_LABELS),
    ...Object.values(ACTIVITY_LABELS),
    ...allocationSummary(allocation(), name),
    EMPTY_BODY,
    COMPOSER_PLACEHOLDER,
  ].join(" ");
  for (const banned of ["press enter", "hit enter", "send enter", "switch to the terminals tab"]) {
    assert.ok(
      !everything.toLowerCase().includes(banned),
      `the UI still asks the user to "${banned}"`,
    );
  }
});

/* --- a claim is not a result --- */

function check(
  status: VerificationStatus,
  kind: VerificationType = "testCommand",
  command = "npm test",
): VerificationResult {
  return {
    id: `vrf_${status}_${command}`,
    managerRequestId: "mgr_1",
    assignmentId: "mgr_1_t0",
    criterionId: "c1",
    verificationType: kind,
    command,
    status,
    summary: "",
    evidenceReference: "",
    source: "proofStack",
    note: null,
    startedAt: 1,
    finishedAt: 2,
  };
}

function report(
  overrides: Partial<AgentCompletionReport> = {},
): AgentCompletionReport {
  return {
    id: "acr_1",
    managerRequestId: "mgr_1",
    assignmentId: "mgr_1_t0",
    promptVersion: 1,
    summary: "Rounded the Settings button.",
    filesChanged: ["src/Settings.tsx"],
    commandsRun: ["npm run build"],
    checksReported: ["build passed"],
    unresolvedProblems: [],
    claimedEvidence: [],
    runInstructionsSuggested: [],
    status: "claimed",
    outputTruncated: false,
    createdAt: 5,
    ...overrides,
  };
}

/** An approved plan whose single agent has stopped running. */
function ended(
  results: VerificationResult[],
  extras: Partial<AgentCompletionReport> = {},
) {
  const stopped = { ...task(), status: "ended" as const };
  return view({
    state: state({
      request: { ...state().request!, status: "running" },
      graph: graph([stopped]),
      dispatchStatus: { [stopped.id]: "dispatched" },
      reports: { [stopped.id]: report(extras) },
      verifications: results.length === 0 ? {} : { [stopped.id]: results },
    }),
  });
}

test("a process that exited is never reported as completed", () => {
  const rows = activityRows(ended([]), (id) => id, SONNET);
  assert.equal(rows.at(-1)?.state, "awaitingVerification");
  assert.equal(
    ACTIVITY_LABELS[rows.at(-1)!.state],
    "Ended — not yet verified",
  );
});

test("an agent claiming success is shown as a claim and nothing more", () => {
  const rows = activityRows(ended([]), (id) => id, SONNET);
  const row = rows.at(-1)!;
  assert.match(row.reportLabel ?? "", /claims/);
  assert.match(row.reportLabel ?? "", /Unverified/);
  assert.notEqual(row.state, "completed");
});

test("a completion report FlagForge AI could not read says so", () => {
  const rows = activityRows(
    ended([], { status: "malformed" }),
    (id) => id,
    SONNET,
  );
  assert.match(rows.at(-1)?.reportLabel ?? "", /could not be read/);
});

test("verification running is its own state, not completion", () => {
  const rows = activityRows(ended([check("running")]), (id) => id, SONNET);
  assert.equal(rows.at(-1)?.state, "verifying");
  assert.equal(
    rows.at(-1)?.verificationLabel,
    "Implementation finished. Running verification.",
  );
});

test("a failed check blocks completion and offers a retry", () => {
  const rows = activityRows(
    ended([check("passed", "buildCommand", "npm run build"), check("failed")]),
    (id) => id,
    SONNET,
  );
  const row = rows.at(-1)!;
  assert.equal(row.state, "verificationFailed");
  assert.equal(
    row.verificationLabel,
    "Implementation finished, but verification failed.",
  );
  assert.equal(row.canRetry, true);
});

test("every check passing is the only route to verified complete", () => {
  const rows = activityRows(
    ended([
      check("passed", "buildCommand", "npm run build"),
      check("passed"),
      check("passed", "diffInspection", "git diff --stat"),
    ]),
    (id) => id,
    SONNET,
  );
  assert.equal(rows.at(-1)?.state, "completed");
  assert.equal(rows.at(-1)?.verificationLabel, "Task completed and verified.");
});

test("a manual criterion waits for a person rather than passing itself", () => {
  const rows = activityRows(
    ended([check("passed"), check("requiresUserCheck", "manualCheck", "Look at it")]),
    (id) => id,
    SONNET,
  );
  assert.notEqual(rows.at(-1)?.state, "completed");
  assert.equal(
    rows.at(-1)?.verificationLabel,
    VERDICT_LABELS.awaitingUserConfirmation,
  );
});

test("a check the project cannot run leaves the work unverified", () => {
  assert.equal(assignmentVerdict([check("notAvailable")]), "unverified");
  assert.equal(assignmentVerdict([check("blocked")]), "unverified");
  assert.equal(assignmentVerdict(undefined), "notStarted");
  assert.equal(assignmentVerdict([]), "notStarted");
});

test("every check FlagForge AI ran is listed by name and outcome", () => {
  const lines = verificationLines([
    check("passed", "buildCommand", "npm run build"),
    check("failed"),
  ]);
  assert.deepEqual(lines, [
    `npm run build — ${VERIFICATION_LABELS.passed}`,
    `npm test — ${VERIFICATION_LABELS.failed}`,
  ]);
});

/* --- the visible terminal --- */

test("every worker row names the visible terminal it runs in", () => {
  const rows = activityRows(
    ended([]),
    (id) => id,
    SONNET,
    (terminalId) => (terminalId === null ? "No terminal" : "Settings Button · Codex"),
  );
  const worker = rows.at(-1)!;
  assert.equal(worker.terminalLabel, "Settings Button · Codex");
  assert.equal(worker.promptVersion, 1);
  // The Manager's own session never occupies one of the workspace's panes.
  assert.equal(rows[0].terminalConfigurationId, null);
  assert.equal(rows[0].terminalLabel, "Manager session");
});

/* --- polling --- */

test("the screen keeps looking while a check is still running", () => {
  const idle = view({
    state: state({ request: { ...state().request!, status: "completed" } }),
    brain: null,
  });
  assert.equal(shouldPoll(idle), false);

  const checking = view({
    state: state({
      request: { ...state().request!, status: "completed" },
      verifications: { "mgr_1_t0": [check("running")] },
    }),
    brain: null,
  });
  assert.equal(shouldPoll(checking), true);
});

/* --- the plan a person approves --- */

test("the plan card states the agent count and requires approval", () => {
  const card = proposalCard(view(), (id) => id, () => "Terminal 1");
  assert.notEqual(card, null);
  assert.equal(card!.agentCount, 1);
  // Nothing has started: the card only exists while approval is outstanding.
  assert.equal(awaitingApproval(view()), true);
  assert.equal(card!.agents[0].task.generatedPrompt.length > 0, true);
});

test("the plan card spells out the terminals it would create", () => {
  const card = proposalCard(
    view({
      allocation: {
        decisions: [
          {
            assignmentId: "t0",
            requestedRuntime: "claude-code",
            selectedTerminalConfigurationId: null,
            allocationType: "createdNew",
            reuseReason: null,
            creationReason: "No idle terminal was free.",
            previousTerminalState: null,
            requiresNewTerminal: true,
            warnings: [],
            displayName: "Agent 1 · Builder",
          },
        ],
        reused: 1,
        created: 2,
        blocked: 0,
        leftAlone: 3,
        byRuntime: [["claude-code", 3]],
        capacityProblem: null,
      },
    }),
    (id) => id,
    () => "Terminal 1",
  );

  const willDo = card!.willDo.join(" | ");
  assert.match(willDo, /create 2 new terminals/);
  assert.match(willDo, /reuse 1 existing terminal/);
  assert.match(willDo, /leave 3 existing terminals unchanged/);
  assert.match(willDo, /use your signed-in CLI allowances/);
});

test("a plan that does not fit is never partially approvable", () => {
  const card = proposalCard(
    view({
      allocation: {
        decisions: [],
        reused: 0,
        created: 0,
        blocked: 2,
        leftAlone: 0,
        byRuntime: [],
        capacityProblem: "2 of 3 assignments cannot be started right now.",
      },
    }),
    (id) => id,
    () => "Terminal 1",
  );
  assert.match(card!.capacityProblem ?? "", /cannot be started/);
});

/* --- a CLI asking the user something --- */

test("an agent whose CLI is asking something is never described as working", () => {
  const asking = view({
    state: state({
      request: { ...state().request!, status: "running" },
      dispatchStatus: { t0: "waitingForUser" },
      blockedReasons: {
        t0: "That agent is waiting for you to answer something in its own terminal.",
      },
    }),
  });

  const row = activityRows(asking, (id) => id, SONNET).at(-1)!;
  assert.equal(row.state, "awaitingPermission");
  assert.equal(ACTIVITY_LABELS[row.state], "Waiting on a permission prompt");
  assert.match(row.detail, /answer something in its own terminal/);
  // And the way out is that terminal, which the row can open.
  assert.notEqual(row.terminalConfigurationId, null);
});

/* --- a criterion only a person can judge --- */

test("only checks waiting on a person are offered for confirmation", () => {
  const manual = {
    ...check("requiresUserCheck", "manualCheck", "Look at the greeting"),
    criterionId: "c_visual",
  };
  const ran = check("failed", "testCommand", "npm test");

  const rows = activityRows(ended([manual, ran]), (id) => id, SONNET);
  const row = rows.at(-1)!;

  // A command FlagForge AI ran is never offered: a button must not overrule a
  // failing test.
  assert.equal(row.awaitingConfirmation.length, 1);
  assert.equal(row.awaitingConfirmation[0].criterionId, "c_visual");
  assert.equal(row.confirmationHistory.length, 0);
});

test("a person's decision is shown as theirs, with its note and history", () => {
  const confirmed: VerificationResult = {
    ...check("passed", "manualCheck", "Look at the greeting"),
    criterionId: "c_visual",
    source: "user",
    note: "Exclamation mark is there.",
    finishedAt: 9,
  };

  const rows = activityRows(ended([confirmed]), (id) => id, SONNET);
  const row = rows.at(-1)!;

  assert.equal(row.awaitingConfirmation.length, 0);
  assert.equal(row.confirmationHistory.length, 1);
  assert.equal(row.confirmationHistory[0].note, "Exclamation mark is there.");
  // The line says who decided it, so a confirmation is never mistaken for a
  // command FlagForge AI ran.
  assert.match(row.verificationLines[0], /\(you\)$/);
});

test("one confirmation never satisfies another criterion", () => {
  const confirmed: VerificationResult = {
    ...check("passed", "manualCheck", "Look at the greeting"),
    id: "vrf_a",
    criterionId: "c_a",
    source: "user",
  };
  const stillWaiting: VerificationResult = {
    ...check("requiresUserCheck", "manualCheck", "Check the formal greeting"),
    id: "vrf_b",
    criterionId: "c_b",
  };

  assert.equal(
    assignmentVerdict([confirmed, stillWaiting]),
    "awaitingUserConfirmation",
  );
  assert.equal(assignmentVerdict([confirmed]), "completed");
});

test("a rejected criterion blocks completion as hard as a failing build", () => {
  const rejected: VerificationResult = {
    ...check("failed", "manualCheck", "Look at the greeting"),
    source: "user",
    note: "Still no exclamation mark.",
  };
  const rows = activityRows(
    ended([check("passed", "testCommand", "npm test"), rejected]),
    (id) => id,
    SONNET,
  );
  assert.equal(rows.at(-1)?.state, "verificationFailed");
  assert.equal(assignmentVerdict([rejected]), "verificationFailed");
});
