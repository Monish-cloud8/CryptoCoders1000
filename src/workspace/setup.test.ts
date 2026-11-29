import assert from "node:assert/strict";
import { test } from "node:test";
import { detectionFixture } from "./detectionFixture.ts";
import type {
  ProjectContext,
  ProjectRecord,
  RuntimeDetection,
  RuntimeSessionRecord,
  TerminalConfiguration,
  WorkspaceConfiguration,
} from "../types";
import { PRODUCT_MODES } from "./home.ts";
import {
  allocationProgress,
  CUSTOM_PRESET_ID,
  LAYOUT_CHOICES,
  MAX_TERMINALS,
  MAX_CONCURRENT_SESSIONS,
  USAGE_LIMIT_NOTICE,
  UNASSIGNED_LABEL,
  WORKSPACE_PRESETS,
  addPaneChoices,
  addPaneRefusal,
  allocationFor,
  emptyAssignments,
  allocationSummary,
  assignableRuntimes,
  assignedTotal,
  canLeaveStep,
  capacityLabel,
  customLayoutError,
  draftIssues,
  emptyDraft,
  failedTerminals,
  fillWith,
  gridLabel,
  isCramped,
  lastOpenedLabel,
  oneOfEach,
  paneStartAvailability,
  resizeAssignments,
  setAllocation,
  setPaneRole,
  setPaneRuntime,
  splitEvenly,
  startableTerminals,
  startupPlan,
  stepAfter,
  stepBefore,
  terminalPreviews,
  terminalRuntimeLabel,
  toWorkspaceDraft,
  unassignedTotal,
  uniformRuntime,
  workspaceSessionCounts,
  withLayout,
  withPreset,
  withProject,
  type SetupContext,
  type WorkspaceSetupDraft,
} from "./setup.ts";

/* --- fixtures --- */

const runtime = detectionFixture;

const CLAUDE = runtime();
const CODEX = runtime({
  runtimeId: "codex-cli",
  displayName: "Codex CLI",
  iconKey: "codex",
  version: "0.55.0",
  executablePath: "/usr/local/bin/codex",
});
const BOTH = [CLAUDE, CODEX];

function project(overrides: Partial<ProjectRecord> = {}): ProjectRecord {
  return {
    id: "prj_1",
    canonicalPath: "/projects/proofstack",
    name: "proofstack",
    createdAt: 1_000,
    lastOpenedAt: 2_000,
    languages: ["TypeScript", "Rust"],
    frameworks: ["Tauri"],
    isGitRepository: true,
    lastDetectionAt: 2_000,
    detectionWarnings: [],
    folderAccessible: true,
    ...overrides,
  };
}

/** Only the Git fields matter here; the rest of the context is never read. */
function context(dirty: boolean): ProjectContext {
  return {
    git: { hasUncommittedChanges: dirty },
  } as unknown as ProjectContext;
}

function setupContext(overrides: Partial<SetupContext> = {}): SetupContext {
  return {
    project: project(),
    runtimes: BOTH,
    context: context(false),
    ...overrides,
  };
}

/** A draft that has already cleared the Start step. */
function started(count = 8): WorkspaceSetupDraft {
  const layout = LAYOUT_CHOICES.find((entry) => entry.terminalCount === count);
  assert.ok(layout, `no layout for ${count}`);
  return withLayout(withProject(emptyDraft(), project()), {
    presetId: layout.id,
    rows: layout.rows,
    columns: layout.columns,
    terminalCount: layout.terminalCount,
  });
}

function terminal(
  overrides: Partial<TerminalConfiguration> = {},
): TerminalConfiguration {
  return {
    id: "trm_wsc_1_0",
    paneId: "pane_0",
    position: 0,
    runtimeId: "claude-code",
    role: null,
    displayName: "Terminal 1",
    autoStart: false,
    createdAt: 1_000,
    ...overrides,
  };
}

function session(
  overrides: Partial<RuntimeSessionRecord> = {},
): RuntimeSessionRecord {
  return {
    id: "ses_1",
    projectId: "prj_1",
    taskId: null,
    agentRole: "builder",
    runtimeId: "claude-code",
    runtimeName: "Claude Code",
    runtimeVersion: "2.1.220",
    executablePath: "/usr/local/bin/claude",
    workingDirectory: "/projects/proofstack",
    status: "running",
    startedAt: 1_000,
    completedAt: null,
    exitCode: null,
    terminationReason: null,
    terminalColumns: 80,
    terminalRows: 24,
    parentSessionId: null,
    agentRunId: null,
    workspaceConfigurationId: "wsc_1",
    terminalConfigurationId: "trm_wsc_1_0",
    ...overrides,
  };
}

/* --- home --- */

test("home offers exactly ProofSpace, ProofSwarm and ProofCheck", () => {
  assert.deepEqual(
    PRODUCT_MODES.map((mode) => mode.id),
    ["proofspace", "proofswarm", "proofcheck"],
  );
  assert.ok(PRODUCT_MODES.every((mode) => mode.note.length > 0));
});

test("every product mode names what it is for", () => {
  assert.ok(
    PRODUCT_MODES.every((mode) => mode.description.trim().length > 0),
  );
});

/* --- step 1: start --- */

test("a project choice fills the name in and can be replaced by the user", () => {
  const chosen = withProject(emptyDraft(), project());
  assert.equal(chosen.selectedProjectId, "prj_1");
  assert.equal(chosen.selectedProjectPath, "/projects/proofstack");
  assert.equal(chosen.workspaceName, "1 terminal");

  const renamed = { ...chosen, workspaceName: "Review team" };
  const swapped = withProject(
    renamed,
    project({ id: "prj_2", name: "beta", canonicalPath: "/projects/beta" }),
    "proofstack",
  );
  assert.equal(swapped.workspaceName, "Review team", "a typed name survives");
});

test("an unreadable or missing folder blocks progress", () => {
  const nothing = emptyDraft();
  assert.equal(canLeaveStep(nothing, setupContext({ project: null })), false);

  const chosen = withProject(emptyDraft(), project());
  assert.equal(
    canLeaveStep(
      chosen,
      setupContext({ project: project({ folderAccessible: false }) }),
    ),
    false,
  );
  assert.equal(canLeaveStep(chosen, setupContext()), true);
});

test("a folder with uncommitted changes never blocks the wizard", () => {
  const chosen = withProject(emptyDraft(), project());
  const dirty = setupContext({ context: context(true) });

  // The step says so — see StepLayout — but saying so is all it does.
  assert.deepEqual(draftIssues(chosen, dirty), []);
  assert.equal(canLeaveStep(chosen, dirty), true);
});

test("a workspace cannot be created without a name", () => {
  const nameless = { ...withProject(emptyDraft(), project()), workspaceName: " " };
  assert.equal(canLeaveStep(nameless, setupContext()), false);
});

test("the wizard opens on layout, and the folder gate is on that step", () => {
  // Choosing a product on the launcher is what "Start" asks, so it is already
  // answered by the time the wizard opens.
  assert.equal(emptyDraft().currentStep, "layout");

  // The folder field lives on the layout step, so its gate has to fire there —
  // otherwise Continue refuses with a message about a field that is not on
  // screen.
  const noFolder = emptyDraft();
  const folderIssues = draftIssues(noFolder, setupContext({ project: null }));
  assert.ok(
    folderIssues.some(
      (issue) => issue.step === "layout" && issue.message.includes("folder"),
    ),
    "the missing-folder issue belongs to the layout step",
  );
  assert.equal(canLeaveStep(noFolder, setupContext({ project: null })), false);
});

/* --- step 2: layout --- */

test("the offered layouts are the ones this build can lay out", () => {
  assert.deepEqual(
    LAYOUT_CHOICES.map((choice) => choice.terminalCount),
    [1, 2, 4, 6, 8, 16],
  );
  // Ten and twelve are deliberately absent: they do not fill a grid this
  // build can draw.
  assert.ok(
    LAYOUT_CHOICES.every((choice) => choice.terminalCount <= MAX_TERMINALS),
  );
  // Every grid has room for the panes it claims.
  for (const choice of LAYOUT_CHOICES) {
    assert.ok(choice.rows * choice.columns >= choice.terminalCount);
  }
});

test("choosing a terminal count sets the grid and the pane list", () => {
  const eight = started(8);
  assert.equal(eight.terminalCount, 8);
  assert.equal(eight.rows, 2);
  assert.equal(eight.columns, 4);
  assert.equal(eight.terminalAssignments.length, 8);
  assert.equal(gridLabel(2, 4), "2 rows × 4 columns");
  assert.equal(gridLabel(1, 1), "1 row × 1 column");
});

test("a custom layout may not exceed the terminal limit", () => {
  assert.equal(customLayoutError(2, 4), null);
  assert.equal(customLayoutError(3, 2), null);
  // The full 4 x 4 is exactly the limit, and is allowed.
  assert.equal(customLayoutError(4, 4), null);
  assert.ok(customLayoutError(5, 4, 16));
  assert.ok(customLayoutError(5, 1, 4));
  assert.ok(customLayoutError(1, 5, 4));
  assert.ok(customLayoutError(0, 2));
  assert.ok(customLayoutError(1.5, 2));

  const custom = withLayout(withProject(emptyDraft(), project()), {
    presetId: CUSTOM_PRESET_ID,
    rows: 5,
    columns: 4,
    terminalCount: 20,
  });
  assert.ok(draftIssues(custom, setupContext()).length > 0);
});

test("going back and forward keeps the layout and the allocation", () => {
  const eight = started(8);
  const allocated = {
    ...eight,
    terminalAssignments: splitEvenly(8, ["claude-code", "codex-cli"]),
  };

  // Back to Start, then forward again: nothing is rebuilt.
  const back = { ...allocated, currentStep: stepBefore("agents") ?? "start" };
  assert.equal(back.currentStep, "layout");
  const forward = { ...back, currentStep: stepAfter("layout") ?? "agents" };

  assert.equal(forward.terminalCount, 8);
  assert.equal(allocationFor(forward.terminalAssignments, "claude-code"), 4);
  assert.equal(allocationFor(forward.terminalAssignments, "codex-cli"), 4);
});

test("shrinking the grid drops the panes that no longer exist", () => {
  const eight = {
    ...started(8),
    terminalAssignments: fillWith(8, "claude-code"),
  };
  const four = withLayout(eight, {
    presetId: "agent-team",
    rows: 2,
    columns: 2,
    terminalCount: 4,
  });

  assert.equal(four.terminalAssignments.length, 4);
  assert.equal(allocationFor(four.terminalAssignments, "claude-code"), 4);

  // And growing again leaves the new panes honestly unassigned.
  const grown = resizeAssignments(four.terminalAssignments, 6);
  assert.equal(grown.length, 6);
  assert.equal(unassignedTotal(grown), 2);
});

test("a window too small for the grid is warned about, not refused", () => {
  assert.equal(isCramped(2, 4, 1440, 900), false);
  assert.equal(isCramped(2, 4, 1100, 720), true);
  assert.equal(isCramped(1, 1, 1100, 720), false);
});

test("the presets are FlagForge AI's own and cover one through eight", () => {
  assert.deepEqual(
    WORKSPACE_PRESETS.map((preset) => preset.name),
    [
      "Solo Builder",
      "Builder + Reviewer",
      "Agent Team",
      "Dual Runtime Team",
      "Custom preset",
    ],
  );
  assert.equal(
    WORKSPACE_PRESETS.find((preset) => preset.id === CUSTOM_PRESET_ID)?.layout,
    null,
  );
  assert.equal(
    WORKSPACE_PRESETS.find((preset) => preset.id === "dual-runtime-team")
      ?.layout?.terminalCount,
    8,
  );
});

test("a named preset arrives with its team assigned, not an empty grid", () => {
  const team = WORKSPACE_PRESETS.find((preset) => preset.id === "agent-team");
  assert.ok(team?.layout);
  const readyIds = BOTH.map((runtime) => runtime.runtimeId);

  const applied = withPreset(
    withProject(emptyDraft(), project()),
    {
      presetId: team.id,
      rows: team.layout.rows,
      columns: team.layout.columns,
      terminalCount: team.layout.terminalCount,
    },
    readyIds,
  );

  // Four panes, all four assigned: the preset produces the team it names, so
  // the primary button reads "Create and start 4 terminals" rather than
  // "Create workspace".
  assert.equal(applied.terminalCount, 4);
  assert.equal(assignedTotal(applied.terminalAssignments), 4);
  assert.equal(unassignedTotal(applied.terminalAssignments), 0);
  // And "Dual Runtime Team" actually applies the split it describes.
  assert.deepEqual(
    [...new Set(applied.terminalAssignments.map((entry) => entry.runtimeId))].sort(),
    [...readyIds].sort(),
  );

  // Nothing detected as ready leaves the panes honestly empty.
  const nothingReady = withPreset(
    withProject(emptyDraft(), project()),
    {
      presetId: team.id,
      rows: team.layout.rows,
      columns: team.layout.columns,
      terminalCount: team.layout.terminalCount,
    },
    [],
  );
  assert.equal(assignedTotal(nothingReady.terminalAssignments), 0);
});

test("ticking an agent takes every free pane; a second one takes the rest", () => {
  // The checkbox is "give this one everything still unassigned". This is the
  // arithmetic behind it, which is what the row actually calls.
  const fill = (
    assignments: ReturnType<typeof emptyAssignments>,
    runtimeId: string,
  ) =>
    setAllocation(
      assignments,
      runtimeId,
      allocationFor(assignments, runtimeId) + unassignedTotal(assignments),
    );

  const empty = emptyAssignments(8);

  // Tick Claude on an empty grid of 8: Claude gets all 8.
  const allClaude = fill(empty, "claude");
  assert.equal(allocationFor(allClaude, "claude"), 8);
  assert.equal(unassignedTotal(allClaude), 0);

  // Step Claude down to 6, then tick Codex: Codex takes the 2 that freed up
  // and Claude is left alone.
  const reduced = setAllocation(allClaude, "claude", 6);
  assert.equal(unassignedTotal(reduced), 2);

  const withCodex = fill(reduced, "codex");
  assert.equal(allocationFor(withCodex, "claude"), 6, "Claude keeps its panes");
  assert.equal(allocationFor(withCodex, "codex"), 2, "Codex takes what was free");
  assert.equal(unassignedTotal(withCodex), 0);

  // Ticking one when nothing is free is a no-op rather than a theft.
  const noRoom = fill(withCodex, "grok");
  assert.equal(allocationFor(noRoom, "grok"), 0);
  assert.equal(allocationFor(noRoom, "claude"), 6);

  // Unticking sets it to zero and frees those panes for the next tick.
  const off = setAllocation(withCodex, "claude", 0);
  assert.equal(allocationFor(off, "claude"), 0);
  assert.equal(unassignedTotal(off), 6);
});

/* --- step 3: agents --- */

test("allocation can never exceed the terminal count", () => {
  const panes = fillWith(0, "claude-code");
  assert.equal(panes.length, 0);

  let assignments = setAllocation(resizeAssignments(panes, 4), "claude-code", 9);
  assert.equal(allocationFor(assignments, "claude-code"), 4);
  assert.equal(assignedTotal(assignments), 4);

  // A second runtime can only take panes that are still free.
  assignments = setAllocation(resizeAssignments([], 4), "claude-code", 3);
  assignments = setAllocation(assignments, "codex-cli", 3);
  assert.equal(allocationFor(assignments, "claude-code"), 3);
  assert.equal(allocationFor(assignments, "codex-cli"), 1);
  assert.equal(assignedTotal(assignments), 4);
});

test("allocation may sit below the terminal count", () => {
  const assignments = setAllocation(resizeAssignments([], 8), "claude-code", 3);
  assert.equal(assignedTotal(assignments), 3);
  assert.equal(unassignedTotal(assignments), 5);
  assert.equal(capacityLabel(assignments), "3 of 8 terminal panes assigned");

  const draft = {
    ...started(8),
    terminalAssignments: assignments,
  };
  assert.equal(draftIssues(draft, setupContext()).length, 0, "under is allowed");
});

test("minus releases panes and never goes below zero", () => {
  let assignments = fillWith(4, "claude-code");
  assignments = setAllocation(assignments, "claude-code", 2);
  assert.equal(allocationFor(assignments, "claude-code"), 2);

  assignments = setAllocation(assignments, "claude-code", -3);
  assert.equal(allocationFor(assignments, "claude-code"), 0);
  assert.equal(unassignedTotal(assignments), 4);
});

test("split evenly gives four and four across eight panes", () => {
  const assignments = splitEvenly(8, ["claude-code", "codex-cli"]);
  assert.equal(assignments.length, 8);
  assert.equal(allocationFor(assignments, "claude-code"), 4);
  assert.equal(allocationFor(assignments, "codex-cli"), 4);

  // An odd count splits without losing or inventing a pane.
  const odd = splitEvenly(5, ["claude-code", "codex-cli"]);
  assert.equal(odd.length, 5);
  assert.equal(assignedTotal(odd), 5);
  assert.equal(allocationFor(odd, "claude-code"), 3);
  assert.equal(allocationFor(odd, "codex-cli"), 2);

  // With nothing ready, splitting assigns nothing rather than guessing.
  assert.equal(assignedTotal(splitEvenly(4, [])), 0);
});

test("Claude only, Codex only and one of each each fill honestly", () => {
  const claude = fillWith(8, "claude-code");
  assert.equal(allocationFor(claude, "claude-code"), 8);
  assert.equal(allocationFor(claude, "codex-cli"), 0);

  const codex = fillWith(8, "codex-cli");
  assert.equal(allocationFor(codex, "codex-cli"), 8);

  const each = oneOfEach(8, ["claude-code", "codex-cli"]);
  assert.equal(allocationFor(each, "claude-code"), 1);
  assert.equal(allocationFor(each, "codex-cli"), 1);
  assert.equal(unassignedTotal(each), 6, "the rest stay unassigned, not filled");

  const cleared = resizeAssignments([], 8);
  assert.equal(assignedTotal(cleared), 0);
});

test("uniformRuntime returns runtimeId when all terminals share it, and null otherwise", () => {
  assert.equal(uniformRuntime(fillWith(4, "claude-code")), "claude-code");
  assert.equal(uniformRuntime(splitEvenly(4, ["claude-code", "codex-cli"])), null);
  assert.equal(uniformRuntime(emptyAssignments(4)), null);
  assert.equal(uniformRuntime([]), null);
});

test("a runtime that is not ready cannot be assigned", () => {
  const notReady = [CLAUDE, runtime({ ...CODEX, readiness: "authenticationRequired" })];
  assert.deepEqual(
    assignableRuntimes(notReady).map((entry) => entry.runtimeId),
    ["claude-code"],
  );
  assert.deepEqual(assignableRuntimes(null), []);

  // An allocation made while it was ready is kept, and blocks with a reason
  // rather than being silently cleared behind the user's back.
  const draft = {
    ...started(8),
    terminalAssignments: splitEvenly(8, ["claude-code", "codex-cli"]),
  };
  const issues = draftIssues(draft, setupContext({ runtimes: notReady }));

  assert.equal(allocationFor(draft.terminalAssignments, "codex-cli"), 4);
  assert.equal(issues.length, 1);
  assert.equal(issues[0].step, "agents");
  assert.ok(issues[0].message.includes("Codex CLI is not ready"));
  assert.ok(issues[0].message.includes("Settings"));
  assert.equal(canLeaveStep({ ...draft, currentStep: "agents" }, setupContext({ runtimes: notReady })), false);
});

test("an installed runtime with unconfirmed sign-in can be assigned and started", () => {
  const opencode = runtime({
    runtimeId: "opencode",
    displayName: "OpenCode",
    readiness: "unverified",
    authenticationStatus: "unsupported",
  });

  assert.deepEqual(
    assignableRuntimes([opencode]).map((entry) => entry.runtimeId),
    ["opencode"],
  );

  const availability = paneStartAvailability({
    terminal: terminal({ runtimeId: "opencode" }),
    projectAccessible: true,
    runtimes: [opencode],
    session: null,
    starting: false,
    liveCount: 0,
    maximumConcurrent: 8,
  });

  assert.equal(availability.state, "ready");
  assert.equal(availability.enabled, true);
  assert.equal(availability.reason, null);
});

test("nothing is assignable while detection is still running", () => {
  const draft = { ...started(4), currentStep: "agents" as const };
  const pending = setupContext({ runtimes: null });
  assert.deepEqual(assignableRuntimes(null), []);
  // Unassigned panes are fine while detection runs; an assignment is not.
  assert.equal(canLeaveStep(draft, pending), true);
  assert.equal(
    canLeaveStep(
      { ...draft, terminalAssignments: fillWith(4, "claude-code") },
      pending,
    ),
    false,
  );
});

test("changing one pane updates the totals", () => {
  let assignments = splitEvenly(8, ["claude-code", "codex-cli"]);
  assignments = setPaneRuntime(assignments, 0, "codex-cli");

  assert.equal(allocationFor(assignments, "claude-code"), 3);
  assert.equal(allocationFor(assignments, "codex-cli"), 5);
  assert.equal(assignedTotal(assignments), 8);

  assignments = setPaneRuntime(assignments, 1, null);
  assert.equal(allocationFor(assignments, "claude-code"), 2);
  assert.equal(assignedTotal(assignments), 7);
  assert.equal(unassignedTotal(assignments), 1);
});

test("a role is optional and clearing the runtime clears it", () => {
  let assignments = fillWith(2, "claude-code");
  assert.equal(assignments[0].role, null, "no role is assumed");

  assignments = setPaneRole(assignments, 0, "reviewer");
  assert.equal(assignments[0].role, "reviewer");
  assert.equal(assignments[1].role, null);

  assignments = setPaneRuntime(assignments, 0, null);
  assert.equal(assignments[0].role, null);
});

test("the pane preview names every pane, and unassigned ones honestly", () => {
  const draft = {
    ...started(8),
    terminalAssignments: splitEvenly(8, ["claude-code", "codex-cli"]),
  };
  const previews = terminalPreviews(draft, BOTH);

  assert.equal(previews.length, 8);
  assert.deepEqual(
    previews.map((preview) => preview.runtimeLabel),
    [
      "Claude Code 2.1.220",
      "Claude Code 2.1.220",
      "Claude Code 2.1.220",
      "Claude Code 2.1.220",
      "Codex CLI 0.55.0",
      "Codex CLI 0.55.0",
      "Codex CLI 0.55.0",
      "Codex CLI 0.55.0",
    ],
  );
  assert.equal(previews[0].displayName, "Terminal 1");

  const partial = terminalPreviews(
    { ...draft, terminalAssignments: oneOfEach(3, ["claude-code"]) },
    BOTH,
  );
  assert.equal(partial[1].runtimeLabel, UNASSIGNED_LABEL);
  assert.equal(partial[2].runtimeLabel, UNASSIGNED_LABEL);
});

/* --- creating the workspace --- */

test("the saved draft carries no ids, no autoStart and no path", () => {
  const draft = {
    ...started(8),
    terminalAssignments: splitEvenly(8, ["claude-code", "codex-cli"]),
  };
  const payload = toWorkspaceDraft(draft);

  assert.deepEqual(Object.keys(payload).sort(), [
    "concurrency",
    "layout",
    "name",
    "terminals",
  ]);
  assert.equal(payload.name, "8 terminals");
  assert.equal(payload.layout.terminalCount, 8);
  assert.equal(payload.layout.rows, 2);
  assert.equal(payload.layout.columns, 4);
  assert.equal(payload.layout.custom, false);
  assert.equal(payload.terminals.length, 8);

  // A pane carries a runtime, a role and at most its own starting folder,
  // and nothing else. Rust mints the ids, so none may be sent from here.
  for (const pane of payload.terminals) {
    assert.deepEqual(Object.keys(pane).sort(), [
      "role",
      "runtimeId",
      "workingDir",
    ]);
  }

  const serialized = JSON.stringify(payload);
  for (const forbidden of ["canonicalPath", "executable", "projectId"]) {
    assert.ok(!serialized.includes(forbidden), `${forbidden} was sent`);
  }

  // Auto-start is a workspace policy, never a per-pane flag.
  assert.equal(payload.concurrency.autoStartAssignedTerminals, true);
  assert.equal(payload.concurrency.startupMode, "parallel");
  assert.equal(payload.concurrency.maximumConcurrentSessions, 8);
  assert.equal(payload.concurrency.isolationMode, "sharedProjectFolder");

  // Turning auto-start off leaves nothing to order.
  const manual = toWorkspaceDraft({
    ...draft,
    autoStartAssignedTerminals: false,
  });
  assert.equal(manual.concurrency.autoStartAssignedTerminals, false);
  assert.equal(manual.concurrency.startupMode, "manual");

  // And a workspace with nothing assigned never claims it will start panes.
  const empty = toWorkspaceDraft({
    ...draft,
    terminalAssignments: resizeAssignments([], 8),
  });
  assert.equal(empty.concurrency.autoStartAssignedTerminals, false);
  assert.equal(empty.concurrency.startupMode, "manual");

  // The name is trimmed before it leaves the wizard.
  assert.equal(
    toWorkspaceDraft({ ...draft, workspaceName: "  Team  " }).name,
    "Team",
  );
});

test("a valid eight-pane draft has nothing blocking Create workspace", () => {
  const draft = {
    ...started(8),
    currentStep: "agents" as const,
    terminalAssignments: splitEvenly(8, ["claude-code", "codex-cli"]),
  };
  assert.deepEqual(draftIssues(draft, setupContext()), []);
  assert.equal(canLeaveStep(draft, setupContext()), true);
});

/* --- the open workspace --- */

function configuration(
  terminals: TerminalConfiguration[],
): WorkspaceConfiguration {
  return {
    id: "wsc_1",
    projectId: "prj_1",
    name: "proofstack — 8 terminals",
    createdAt: 1_000,
    updatedAt: 1_000,
    lastOpenedAt: 1_000,
    productMode: "proofspace",
    layout: {
      presetId: "dual-runtime-team",
      rows: 2,
      columns: 4,
      terminalCount: terminals.length,
      custom: false,
      paneSizes: [],
    },
    terminals,
    setupVersion: 2,
    concurrency: {
      maximumConcurrentSessions: 8,
      autoStartAssignedTerminals: true,
      startupMode: "parallel",
      startupDelayMs: 200,
      stopAllOnWorkspaceClose: false,
      isolationMode: "sharedProjectFolder",
    },
  };
}

test("an unassigned pane offers no Start action at all", () => {
  const availability = paneStartAvailability({
    terminal: terminal({ runtimeId: null }),
    projectAccessible: true,
    runtimes: BOTH,
    session: null,
    starting: false,
    liveCount: 0,
    maximumConcurrent: 8,
  });

  assert.equal(availability.state, "unassigned");
  assert.equal(availability.startable, false);
  assert.equal(availability.enabled, false);
  assert.ok(availability.reason);
});

/** The guarantee this milestone replaces: panes no longer block each other. */
test("a running pane does not stop other panes from starting", () => {
  const first = terminal({ id: "trm_a" });
  const second = terminal({ id: "trm_b", position: 1, runtimeId: "codex-cli" });
  const base = {
    projectAccessible: true,
    runtimes: BOTH,
    starting: false,
    maximumConcurrent: 6,
  };

  // Nothing running: both are ready.
  assert.equal(
    paneStartAvailability({ ...base, terminal: first, session: null, liveCount: 0 })
      .enabled,
    true,
  );

  // One pane running leaves the other free — and says nothing about it.
  const other = paneStartAvailability({
    ...base,
    terminal: second,
    session: null,
    liveCount: 1,
  });
  assert.equal(other.enabled, true, "a neighbour's session blocked this pane");
  assert.equal(other.state, "ready");
  assert.equal(other.reason, null);

  // The running pane describes itself, and offers no second Start.
  const running = paneStartAvailability({
    ...base,
    terminal: first,
    session: session(),
    liveCount: 1,
  });
  assert.equal(running.state, "running");
  assert.equal(running.enabled, false);

  // No message anywhere claims another session is in the way.
  for (const availability of [other, running]) {
    assert.ok(
      !(availability.reason ?? "").includes("Another terminal session"),
      "the one-session message is back",
    );
  }
});

test("a pane at the concurrency limit waits for a slot, honestly", () => {
  const availability = paneStartAvailability({
    terminal: terminal(),
    projectAccessible: true,
    runtimes: BOTH,
    session: null,
    starting: false,
    liveCount: 4,
    maximumConcurrent: 4,
  });

  assert.equal(availability.state, "waitingForSlot");
  assert.equal(availability.enabled, false);
  assert.equal(availability.reason, "Workspace session limit reached.");

  // A policy above the loading fallback is not silently reduced to 16.
  assert.equal(
    paneStartAvailability({
      terminal: terminal(),
      projectAccessible: true,
      runtimes: BOTH,
      session: null,
      starting: false,
      liveCount: MAX_CONCURRENT_SESSIONS,
      maximumConcurrent: 24,
    }).state,
    "ready",
  );
});

test("the application-wide limit disables a pane before backend refusal", () => {
  const availability = paneStartAvailability({
    terminal: terminal(),
    projectAccessible: true,
    runtimes: BOTH,
    session: null,
    starting: false,
    liveCount: 0,
    maximumConcurrent: 24,
    applicationLiveCount: 24,
    applicationMaximum: 24,
  });

  assert.equal(availability.state, "waitingForSlot");
  assert.equal(availability.enabled, false);
  assert.match(availability.reason ?? "", /another workspace/i);
});

test("a stopped or failed pane can be started again", () => {
  const base = {
    terminal: terminal(),
    projectAccessible: true,
    runtimes: BOTH,
    starting: false,
    liveCount: 0,
    maximumConcurrent: 8,
  };

  const ended = paneStartAvailability({
    ...base,
    session: session({ status: "stopped" }),
  });
  assert.equal(ended.state, "ended");
  assert.equal(ended.enabled, true);

  const failed = paneStartAvailability({
    ...base,
    session: session({ status: "failed" }),
  });
  assert.equal(failed.state, "failed");
  assert.equal(failed.enabled, true, "a failed pane cannot be retried");
});

test("a pane whose runtime stopped being ready is disabled with a reason", () => {
  const base = {
    terminal: terminal(),
    projectAccessible: true,
    session: null,
    starting: false,
    liveCount: 0,
    maximumConcurrent: 8,
  };
  const availability = paneStartAvailability({
    ...base,
    runtimes: [runtime({ readiness: "authenticationRequired" }), CODEX],
  });

  assert.equal(availability.state, "runtimeUnavailable");
  assert.equal(availability.startable, true);
  assert.equal(availability.enabled, false);
  assert.ok(availability.reason?.includes("Settings"));

  // As is one whose runtime is gone entirely, or whose folder is unreachable.
  assert.equal(
    paneStartAvailability({ ...base, runtimes: [CODEX] }).enabled,
    false,
  );
  assert.equal(
    paneStartAvailability({ ...base, runtimes: BOTH, projectAccessible: false })
      .enabled,
    false,
  );
});

test("the workspace status area counts real states only", () => {
  const counts = workspaceSessionCounts(
    ["running", "running", "running", "starting", "failed", "ready", "unassigned"],
    24,
  );

  assert.equal(counts.running, 3);
  assert.equal(counts.starting, 1);
  assert.equal(counts.failed, 1);
  assert.equal(counts.ready, 1);
  assert.equal(counts.unassigned, 1);
  assert.equal(counts.live, 4, "live counts starting and stopping too");
  assert.equal(counts.maximumConcurrent, 24);

  // The policy is already capped by the native machine capacity.
  assert.equal(workspaceSessionCounts([], 99).maximumConcurrent, 99);
});

test("Start all launches only assigned panes that are not already running", () => {
  const terminals = [
    terminal({ id: "a" }),
    terminal({ id: "b", runtimeId: "codex-cli" }),
    terminal({ id: "c", runtimeId: null }),
    terminal({ id: "d" }),
    terminal({ id: "e" }),
  ];
  const states = {
    a: "running" as const,
    b: "ready" as const,
    c: "unassigned" as const,
    d: "failed" as const,
    e: "ended" as const,
  };

  assert.deepEqual(
    startableTerminals(terminals, states).map((entry) => entry.id),
    ["b", "d", "e"],
    "Start all skipped a startable pane or included a running one",
  );
  assert.deepEqual(
    failedTerminals(terminals, states).map((entry) => entry.id),
    ["d"],
  );
});

test("a saved pane is labelled by what is really detected", () => {
  assert.equal(terminalRuntimeLabel(terminal(), BOTH), "Claude Code 2.1.220");
  assert.equal(terminalRuntimeLabel(terminal({ runtimeId: null }), BOTH), UNASSIGNED_LABEL);
  // Nothing is invented for a runtime that is no longer installed.
  assert.equal(terminalRuntimeLabel(terminal(), []), "claude-code");
  assert.equal(
    terminalRuntimeLabel(terminal(), [runtime({ version: null })]),
    "Claude Code",
  );
});

test("the sidebar summarises a saved workspace without inventing sessions", () => {
  const eight = configuration([
    ...Array.from({ length: 4 }, (_unused, index) =>
      terminal({ id: `trm_c_${index}`, position: index }),
    ),
    ...Array.from({ length: 3 }, (_unused, index) =>
      terminal({ id: `trm_x_${index}`, position: 4 + index, runtimeId: "codex-cli" }),
    ),
    terminal({ id: "trm_none", position: 7, runtimeId: null }),
  ]);

  assert.equal(
    allocationSummary(eight, BOTH),
    "4 Claude Code · 3 Codex CLI · 1 unassigned",
  );
  assert.equal(
    allocationSummary(configuration([terminal({ runtimeId: null })]), BOTH),
    "1 unassigned",
  );
  assert.equal(allocationSummary(configuration([]), BOTH), "No runtimes assigned");
});

test("every saved pane starts unstarted", () => {
  const draft = {
    ...started(8),
    terminalAssignments: splitEvenly(8, ["claude-code", "codex-cli"]),
  };
  // The wizard never sends autoStart, so nothing can arrive true.
  assert.ok(!("autoStart" in toWorkspaceDraft(draft).terminals[0]));

  const saved = configuration(
    Array.from({ length: 8 }, (_unused, index) =>
      terminal({ id: `trm_${index}`, position: index }),
    ),
  );
  assert.ok(saved.terminals.every((entry) => entry.autoStart === false));
});

test("last opened reads as a hint, not a log", () => {
  const now = 1_000_000_000;
  assert.equal(lastOpenedLabel(now, now), "Just now");
  assert.equal(lastOpenedLabel(now - 5 * 60_000, now), "5m ago");
  assert.equal(lastOpenedLabel(now - 3 * 3_600_000, now), "3h ago");
  assert.equal(lastOpenedLabel(now - 26 * 3_600_000, now), "Yesterday");
  assert.equal(lastOpenedLabel(now - 5 * 86_400_000, now), "5d ago");
});

/* --- auto-start --- */

test("auto-start is on for a new workspace but starts nothing by itself", () => {
  const fresh = emptyDraft();
  assert.equal(fresh.autoStartAssignedTerminals, true);

  // The draft only *describes* a launch. Nothing in this module can start one:
  // its whole output is a record for Rust to save.
  const payload = toWorkspaceDraft({
    ...started(6),
    terminalAssignments: splitEvenly(6, ["claude-code", "codex-cli"]),
  });
  assert.equal(typeof payload, "object");
  assert.ok(!("sessionId" in payload));
  assert.ok(!("start" in payload));
  assert.equal(payload.concurrency.autoStartAssignedTerminals, true);
  assert.equal(payload.concurrency.startupMode, "parallel");
});

test("the startup plan counts exactly what would launch", () => {
  const draft = {
    ...started(6),
    terminalAssignments: splitEvenly(6, ["claude-code", "codex-cli"]),
  };
  const plan = startupPlan(draft, BOTH);

  assert.equal(plan.total, 6);
  assert.equal(plan.unassigned, 0);
  assert.equal(plan.maximumConcurrent, 6);
  assert.deepEqual(
    plan.byRuntime.map((entry) => [entry.label, entry.count]),
    [
      ["Claude Code", 3],
      ["Codex CLI", 3],
    ],
  );

  // Unassigned panes are never counted as sessions that will start.
  const partial = startupPlan(
    { ...draft, terminalAssignments: oneOfEach(6, ["claude-code"]) },
    BOTH,
  );
  assert.equal(partial.total, 1);
  assert.equal(partial.unassigned, 5);

  // A sixteen-pane workspace may use the full application maximum.
  assert.equal(
    startupPlan(
      { ...started(16), terminalAssignments: fillWith(16, "claude-code") },
      BOTH,
    ).maximumConcurrent,
    MAX_CONCURRENT_SESSIONS,
  );
});

test("several agents in one folder is allowed without a consent step", () => {
  const many = {
    ...started(4),
    currentStep: "agents" as const,
    terminalAssignments: splitEvenly(4, ["claude-code", "codex-cli"]),
  };

  // Sharing a folder is a fact the Startup step states; it is not a gate, so
  // nothing here asks the user to tick a box before continuing.
  assert.deepEqual(draftIssues(many, setupContext()), []);
  assert.equal(canLeaveStep(many, setupContext()), true);
});

test("the usage-limit notice names the account, not a FlagForge AI limit", () => {
  assert.ok(USAGE_LIMIT_NOTICE.includes("your existing Claude or ChatGPT"));
  assert.ok(USAGE_LIMIT_NOTICE.includes("faster"));
  // Nothing here promises to raise, bypass or switch anything.
  for (const forbidden of ["bypass", "unlimited", "switch provider"]) {
    assert.ok(!USAGE_LIMIT_NOTICE.toLowerCase().includes(forbidden));
  }
});

test("the allocation bar says what is left rather than showing 0 of 0", () => {
  const none = allocationProgress([]);
  assert.equal(none.label, "No agents yet");
  assert.equal(none.fraction, 0);
  assert.equal(none.complete, false);

  const empty = allocationProgress([
    { terminalId: "a", runtimeId: null },
    { terminalId: "b", runtimeId: null },
  ] as never);
  assert.equal(empty.label, "No agents yet");
  assert.equal(empty.fraction, 0);

  const partial = allocationProgress([
    { terminalId: "a", runtimeId: "claude" },
    { terminalId: "b", runtimeId: null },
  ] as never);
  assert.equal(partial.label, "1 of 2 panes");
  assert.equal(partial.fraction, 0.5);
  assert.equal(partial.complete, false);

  const full = allocationProgress([
    { terminalId: "a", runtimeId: "claude" },
    { terminalId: "b", runtimeId: "codex" },
  ] as never);
  assert.equal(full.label, "Every pane has an agent");
  assert.equal(full.fraction, 1);
  assert.equal(full.complete, true);
});

/* --- adding a pane to a workspace that is already open --- */

test("the add-pane menu offers only every launchable agent", () => {
  const choices = addPaneChoices([
    CLAUDE,
    runtime({
      runtimeId: "gemini-cli",
      displayName: "Gemini CLI",
      iconKey: "gemini",
      readiness: "unverified",
    }),
    runtime({
      runtimeId: "cursor-agent",
      displayName: "Cursor Agent",
      readiness: "authenticationRequired",
    }),
  ]);

  assert.deepEqual(
    choices.map((choice) => choice.runtimeId),
    // Cursor cannot be launched, so it is not offered a pane it could not start.
    ["claude-code", "gemini-cli"],
  );
  // A ready agent is just its name and its mark; anything else says why not.
  assert.equal(choices[0].note, null);
  assert.equal(choices[0].iconKey, CLAUDE.iconKey);
  assert.equal(choices[1].note, "Unverified");
});

test("the add-pane menu is empty when nothing detected can be launched", () => {
  assert.deepEqual(
    addPaneChoices(null).map((choice) => choice.runtimeId),
    [],
  );
});

test("a pane may be added until the grid holds the maximum", () => {
  const panes = (count: number) =>
    Array.from({ length: count }, (_, index) =>
      terminal({ id: `trm_${index}`, position: index }),
    );

  assert.equal(addPaneRefusal(configuration(panes(6))), null);
  assert.equal(addPaneRefusal(configuration(panes(MAX_TERMINALS - 1))), null);

  const full = addPaneRefusal(configuration(panes(MAX_TERMINALS)));
  assert.ok(full?.includes(String(MAX_TERMINALS)));

  // A resolved native capacity above the loading fallback is honored.
  assert.equal(addPaneRefusal(configuration(panes(16)), 24), null);
  assert.ok(addPaneRefusal(configuration(panes(24)), 24)?.includes("24"));

  // A swarm allocates its own panes when a plan is approved.
  const swarm = addPaneRefusal({
    ...configuration(panes(0)),
    productMode: "proofswarm",
  });
  assert.ok(swarm?.includes("ProofSwarm"));
});
