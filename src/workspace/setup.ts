/**
 * The workspace setup wizard: layout presets, runtime allocation and the panes
 * a saved workspace is built from.
 *
 * Pure and dependency-free (types only) so it can be unit tested with
 * `node --test`. Nothing here starts, or can start, a process: it produces a
 * description of a grid, and every pane in that grid begins unstarted.
 */

import type {
  ProjectContext,
  ProjectRecord,
  RuntimeDetection,
  RuntimeSessionRecord,
  TerminalConfiguration,
  WorkspaceConfiguration,
  WorkspaceDraftInput,
} from "../types";
import { AGENT_STATE_LABELS, agentState, launchable } from "./agents.ts";
// Explicit extension: the unit tests run this module on Node's own runner,
// which resolves relative imports exactly as written.
import { isSessionLive } from "./session.ts";

/**
 * The UI fallback while the native capacity query is loading. The actual
 * ceiling is returned by Rust from the machine's available CPU/memory.
 */
export const MAX_TERMINALS = 16;
export const MAX_GRID_ROWS = 64;
export const MAX_GRID_COLUMNS = 64;

/** A pane smaller than this stops being a usable terminal. */
export const MIN_PANE_WIDTH = 300;
export const MIN_PANE_HEIGHT = 190;

/** UI fallback; native capacity is authoritative once loaded. */
export const MAX_CONCURRENT_SESSIONS = MAX_TERMINALS;

export function terminalLimit(machineLimit?: number): number {
  return Number.isFinite(machineLimit) && machineLimit !== undefined
    ? Math.max(1, Math.floor(machineLimit))
    : MAX_TERMINALS;
}

export const USAGE_LIMIT_NOTICE =
  "Each terminal uses your existing Claude or ChatGPT account limits. More simultaneous sessions may use those limits faster.";

export const UNASSIGNED_LABEL = "Unassigned terminal";

export type SetupStep = "start" | "layout" | "agents";

export const SETUP_STEPS: ReadonlyArray<SetupStep> = ["start", "layout", "agents"];

export const STEP_LABELS: Record<SetupStep, string> = {
  start: "Start",
  layout: "Layout",
  agents: "Agents",
};

export const STEP_TITLES: Record<SetupStep, string> = {
  start: "Create your workspace",
  layout: "Set up your workspace",
  agents: "Assign coding agents",
};

export const STEP_LEDES: Record<SetupStep, string> = {
  start: "Choose the project folder where your terminal sessions will work.",
  layout: "Pick a folder to work in and choose how many terminals you want.",
  agents: "Choose which runtime should be available in each terminal.",
};

/** Optional and descriptive. Nothing routes work by role yet. */
export type TerminalRole =
  | "planner"
  | "builder"
  | "tester"
  | "reviewer"
  | "general";

export const TERMINAL_ROLES: ReadonlyArray<TerminalRole> = [
  "planner",
  "builder",
  "tester",
  "reviewer",
  "general",
];

export const TERMINAL_ROLE_LABELS: Record<TerminalRole, string> = {
  planner: "Planner",
  builder: "Builder",
  tester: "Tester",
  reviewer: "Reviewer",
  general: "General",
};

/* --- layouts --- */

export interface LayoutChoice {
  id: string;
  terminalCount: number;
  rows: number;
  columns: number;
}

/**
 * The grids this build lays out at a usable pane size. Ten and twelve are
 * deliberately absent: they neither fit the pane minimum on a 1440-wide window
 * nor have a PTY architecture behind them yet.
 */
export const LAYOUT_CHOICES: ReadonlyArray<LayoutChoice> = [
  { id: "one", terminalCount: 1, rows: 1, columns: 1 },
  { id: "two", terminalCount: 2, rows: 1, columns: 2 },
  { id: "four", terminalCount: 4, rows: 2, columns: 2 },
  { id: "six", terminalCount: 6, rows: 2, columns: 3 },
  { id: "eight", terminalCount: 8, rows: 2, columns: 4 },
  { id: "sixteen", terminalCount: 16, rows: 4, columns: 4 },
];

export const CUSTOM_PRESET_ID = "custom";

export interface WorkspacePreset {
  id: string;
  name: string;
  description: string;
  /** Null for the custom preset, which takes whatever the layout step holds. */
  layout: LayoutChoice | null;
}

function choice(id: string): LayoutChoice {
  const found = LAYOUT_CHOICES.find((entry) => entry.id === id);
  if (found === undefined) throw new Error(`unknown layout ${id}`);
  return found;
}

export const WORKSPACE_PRESETS: ReadonlyArray<WorkspacePreset> = [
  {
    id: "solo-builder",
    name: "Solo Builder",
    description: "One terminal for one agent.",
    layout: choice("one"),
  },
  {
    id: "builder-reviewer",
    name: "Builder + Reviewer",
    description: "Two terminals, so a second pass has somewhere to run.",
    layout: choice("two"),
  },
  {
    id: "agent-team",
    name: "Agent Team",
    description: "Four terminals for parallel work on one project.",
    layout: choice("four"),
  },
  {
    id: "dual-runtime-team",
    name: "Dual Runtime Team",
    description: "Eight terminals, split between the agents you have.",
    layout: choice("eight"),
  },
  {
    id: CUSTOM_PRESET_ID,
    name: "Custom preset",
    description: "Pick the rows and columns yourself.",
    layout: null,
  },
];

/** Whether a custom grid is one the renderer and Rust will both accept. */
export function customLayoutError(
  rows: number,
  columns: number,
  machineLimit?: number,
): string | null {
  if (!Number.isInteger(rows) || rows < 1 || rows > MAX_GRID_ROWS) {
    return `Rows must be between 1 and ${MAX_GRID_ROWS}.`;
  }
  if (!Number.isInteger(columns) || columns < 1 || columns > MAX_GRID_COLUMNS) {
    return `Columns must be between 1 and ${MAX_GRID_COLUMNS}.`;
  }
  const limit = terminalLimit(machineLimit);
  if (rows * columns > limit) {
    return `That grid is ${rows * columns} panes. This computer supports up to ${limit} terminals.`;
  }
  return null;
}

/** `2 rows × 4 columns`, spelled out rather than left as an ambiguous `4 × 2`. */
export function gridLabel(rows: number, columns: number): string {
  const row = rows === 1 ? "row" : "rows";
  const column = columns === 1 ? "column" : "columns";
  return `${rows} ${row} × ${columns} ${column}`;
}

export function terminalCountLabel(count: number): string {
  return count === 1 ? "1 terminal" : `${count} terminals`;
}

/**
 * Whether the window is too small for the chosen grid. A warning only: the user
 * may still create it, and terminal focus makes a cramped grid workable.
 */
export function isCramped(
  rows: number,
  columns: number,
  viewportWidth: number,
  viewportHeight: number,
): boolean {
  return (
    viewportWidth / columns < MIN_PANE_WIDTH ||
    viewportHeight / rows < MIN_PANE_HEIGHT
  );
}

/* --- the draft --- */

export interface TerminalAssignment {
  /** Null for an unassigned pane. Never a runtime the detector does not know. */
  runtimeId: string | null;
  role: TerminalRole | null;
}

/**
 * Wizard state, deliberately separate from a saved [`WorkspaceConfiguration`]:
 * a half-finished draft is never a workspace.
 */
export interface WorkspaceSetupDraft {
  selectedProjectId: string | null;
  selectedProjectPath: string | null;
  workspaceName: string;
  selectedPreset: string;
  rows: number;
  columns: number;
  terminalCount: number;
  terminalAssignments: TerminalAssignment[];
  currentStep: SetupStep;
  /** Start the assigned panes once the workspace exists — after confirmation. */
  autoStartAssignedTerminals: boolean;
  /**
   * The folder every terminal starts in. Null means the project folder.
   * Chosen once here; each terminal can still be pointed elsewhere after the
   * workspace exists.
   */
  workingDir: string | null;
}

const UNASSIGNED: TerminalAssignment = { runtimeId: null, role: null };

export function emptyAssignments(count: number): TerminalAssignment[] {
  return Array.from({ length: count }, () => ({ ...UNASSIGNED }));
}

export function emptyDraft(): WorkspaceSetupDraft {
  const start = choice("one");
  return {
    selectedProjectId: null,
    selectedProjectPath: null,
    workspaceName: "",
    selectedPreset: "solo-builder",
    rows: start.rows,
    columns: start.columns,
    terminalCount: start.terminalCount,
    terminalAssignments: emptyAssignments(start.terminalCount),
    currentStep: "layout",
    // On for a newly created Agent Workspace, but nothing starts until the
    // final confirmation is accepted.
    autoStartAssignedTerminals: true,
    workingDir: null,
  };
}

/**
 * `8 terminals`, unless the user typed their own name. The project is left out
 * on purpose: the sidebar groups workspaces under their directory node, so the
 * directory already says which project this is and the name would say it twice.
 */
export function suggestedName(_projectName: string, count: number): string {
  return terminalCountLabel(count);
}

/**
 * Records the chosen project. A name the user typed is kept; a name this
 * function suggested earlier is re-suggested for the new project.
 *
 * A working folder picked for a different project starts nowhere under the new
 * one, so it goes back to "the project folder" rather than traveling with the
 * draft.
 */
export function withProject(
  draft: WorkspaceSetupDraft,
  project: ProjectRecord,
  previousProjectName?: string,
): WorkspaceSetupDraft {
  const untouched =
    draft.workspaceName.trim() === "" ||
    (previousProjectName !== undefined &&
      draft.workspaceName ===
        suggestedName(previousProjectName, draft.terminalCount));

  const sameProject = draft.selectedProjectPath === project.canonicalPath;

  return {
    ...draft,
    selectedProjectId: project.id,
    selectedProjectPath: project.canonicalPath,
    workspaceName: untouched
      ? suggestedName(project.name, draft.terminalCount)
      : draft.workspaceName,
    workingDir: sameProject ? draft.workingDir : null,
  };
}

/** Grows or shrinks the pane list, keeping the assignments that still fit. */
export function resizeAssignments(
  assignments: TerminalAssignment[],
  count: number,
): TerminalAssignment[] {
  if (count <= assignments.length) return assignments.slice(0, count);
  return [...assignments, ...emptyAssignments(count - assignments.length)];
}

/**
 * Applies a layout choice. Assignments survive the change so going back to the
 * layout step and returning does not silently clear the user's allocation.
 */
export function withLayout(
  draft: WorkspaceSetupDraft,
  layout: { presetId: string; rows: number; columns: number; terminalCount: number },
): WorkspaceSetupDraft {
  const renameToMatch =
    draft.selectedProjectPath !== null &&
    draft.workspaceName ===
      suggestedName(projectNameFromPath(draft.selectedProjectPath), draft.terminalCount);

  return {
    ...draft,
    selectedPreset: layout.presetId,
    rows: layout.rows,
    columns: layout.columns,
    terminalCount: layout.terminalCount,
    terminalAssignments: resizeAssignments(
      draft.terminalAssignments,
      layout.terminalCount,
    ),
    workspaceName: renameToMatch
      ? suggestedName(
          projectNameFromPath(draft.selectedProjectPath ?? ""),
          layout.terminalCount,
        )
      : draft.workspaceName,
  };
}

/**
 * A named preset is a team, not just a grid.
 *
 * Choosing one used to set rows and columns and nothing else, so "Agent Team ·
 * 4 terminals" arrived at the agent step reading "0 of 4 terminal panes
 * assigned" and the primary button still said "Create workspace" — seven
 * clicks for a workspace that starts nothing. Filling the panes here is what
 * makes the preset produce the team it names, and is also what applies the
 * Claude/Codex split "Dual Runtime Team" describes.
 */
export function withPreset(
  draft: WorkspaceSetupDraft,
  layout: { presetId: string; rows: number; columns: number; terminalCount: number },
  readyRuntimeIds: ReadonlyArray<string>,
): WorkspaceSetupDraft {
  const next = withLayout(draft, layout);
  // Nothing detected as ready means there is nothing honest to assign.
  if (readyRuntimeIds.length === 0) return next;
  return {
    ...next,
    terminalAssignments: splitEvenly(layout.terminalCount, readyRuntimeIds),
  };
}

/** The trailing folder name. Only ever used for a suggested display name. */
export function projectNameFromPath(path: string): string {
  const parts = path.split("/").filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/* --- runtime allocation --- */

/**
 * Only agents that could actually be launched may be assigned to a pane —
 * the same rule the start dialog uses, so the wizard never offers a pane an
 * agent that would refuse to start.
 */
export function assignableRuntimes(
  runtimes: RuntimeDetection[] | null,
): RuntimeDetection[] {
  return (runtimes ?? []).filter(launchable);
}

export function allocationFor(
  assignments: ReadonlyArray<TerminalAssignment>,
  runtimeId: string,
): number {
  return assignments.filter((entry) => entry.runtimeId === runtimeId).length;
}

export function assignedTotal(
  assignments: ReadonlyArray<TerminalAssignment>,
): number {
  return assignments.filter((entry) => entry.runtimeId !== null).length;
}

export function unassignedTotal(
  assignments: ReadonlyArray<TerminalAssignment>,
): number {
  return assignments.length - assignedTotal(assignments);
}

/** `6 of 8 terminal panes assigned`. */
export function capacityLabel(
  assignments: ReadonlyArray<TerminalAssignment>,
): string {
  return `${assignedTotal(assignments)} of ${assignments.length} terminal panes assigned`;
}

export interface AllocationProgress {
  assigned: number;
  total: number;
  /** 0 to 1, for the bar's width. Zero panes reads as empty, not as full. */
  fraction: number;
  /** What the bar says when there is nothing to show a proportion of. */
  label: string;
  complete: boolean;
}

/**
 * How much of the grid has an agent, as something drawable.
 *
 * Split out because "no agents yet" and "every pane assigned" are two ends of
 * the same control and reading them off a bare count at the call site is how
 * one of them ends up phrased as `0 of 0`.
 */
export function allocationProgress(
  assignments: ReadonlyArray<TerminalAssignment>,
): AllocationProgress {
  const assigned = assignedTotal(assignments);
  const total = assignments.length;
  return {
    assigned,
    total,
    fraction: total === 0 ? 0 : assigned / total,
    label:
      assigned === 0
        ? "No agents yet"
        : assigned === total
          ? "Every pane has an agent"
          : `${assigned} of ${total} panes`,
    complete: total > 0 && assigned === total,
  };
}

/**
 * Sets how many panes a runtime holds.
 *
 * Growing only ever fills panes that are unassigned, so one runtime can never
 * take a pane from another, and the total can never exceed the pane count.
 * Shrinking releases that runtime's own panes, last first.
 */
export function setAllocation(
  assignments: ReadonlyArray<TerminalAssignment>,
  runtimeId: string,
  next: number,
): TerminalAssignment[] {
  const result = assignments.map((entry) => ({ ...entry }));
  const current = allocationFor(result, runtimeId);
  const target = Math.max(0, Math.min(next, result.length));

  if (target > current) {
    let toAdd = target - current;
    for (const entry of result) {
      if (toAdd === 0) break;
      if (entry.runtimeId !== null) continue;
      entry.runtimeId = runtimeId;
      toAdd -= 1;
    }
    return result;
  }

  let toRemove = current - target;
  for (let index = result.length - 1; index >= 0 && toRemove > 0; index -= 1) {
    if (result[index].runtimeId !== runtimeId) continue;
    result[index] = { runtimeId: null, role: null };
    toRemove -= 1;
  }
  return result;
}

/** Sets one pane directly. A dropdown choice changes the totals with it. */
export function setPaneRuntime(
  assignments: ReadonlyArray<TerminalAssignment>,
  position: number,
  runtimeId: string | null,
): TerminalAssignment[] {
  return assignments.map((entry, index) =>
    index === position
      ? { runtimeId, role: runtimeId === null ? null : entry.role }
      : { ...entry },
  );
}

export function setPaneRole(
  assignments: ReadonlyArray<TerminalAssignment>,
  position: number,
  role: TerminalRole | null,
): TerminalAssignment[] {
  return assignments.map((entry, index) =>
    index === position ? { ...entry, role } : { ...entry },
  );
}

/* Quick fills. Each one produces a whole allocation rather than nudging one. */

/** Contiguous blocks, so the grid reads as groups rather than a chequerboard. */
export function splitEvenly(
  count: number,
  runtimeIds: ReadonlyArray<string>,
): TerminalAssignment[] {
  if (runtimeIds.length === 0) return emptyAssignments(count);

  const base = Math.floor(count / runtimeIds.length);
  const remainder = count % runtimeIds.length;
  const assignments: TerminalAssignment[] = [];

  runtimeIds.forEach((runtimeId, index) => {
    const share = base + (index < remainder ? 1 : 0);
    for (let pane = 0; pane < share; pane += 1) {
      assignments.push({ runtimeId, role: null });
    }
  });
  return assignments;
}

export function fillWith(count: number, runtimeId: string): TerminalAssignment[] {
  return Array.from({ length: count }, () => ({ runtimeId, role: null }));
}

/** One pane each, and the rest left honestly unassigned. */
export function oneOfEach(
  count: number,
  runtimeIds: ReadonlyArray<string>,
): TerminalAssignment[] {
  return Array.from({ length: count }, (_unused, index) => ({
    runtimeId: index < runtimeIds.length ? runtimeIds[index] : null,
    role: null,
  }));
}

/**
 * The CLI the whole workspace is on, or null if they are not all on one.
 *
 * Null is also the answer for an empty workspace or unassigned terminals.
 */
export function uniformRuntime(
  assignments: ReadonlyArray<TerminalAssignment>,
): string | null {
  const first = assignments[0]?.runtimeId;
  if (first === undefined || first === null || first === "") return null;
  return assignments.every((assignment) => assignment.runtimeId === first)
    ? first
    : null;
}

/* --- validation --- */

export interface SetupIssue {
  step: SetupStep;
  message: string;
}

export interface SetupContext {
  project: ProjectRecord | null;
  /** Null while detection is still running. */
  runtimes: RuntimeDetection[] | null;
  /** Null when the project's context has not been read yet. */
  context: ProjectContext | null;
  /** Native machine capacity, with the 16-pane fallback while loading. */
  machineLimit?: number;
}

/**
 * Everything that would stop this draft becoming a workspace. Collected in one
 * place so the wizard's Continue button and its final Create button agree.
 */
export function draftIssues(
  draft: WorkspaceSetupDraft,
  { project, runtimes, machineLimit: configuredMachineLimit }: SetupContext,
): SetupIssue[] {
  const issues: SetupIssue[] = [];

  if (project === null || draft.selectedProjectPath === null) {
    issues.push({ step: "layout", message: "Choose a project folder first." });
  } else if (!project.folderAccessible) {
    issues.push({
      step: "layout",
      message: "That project folder cannot be read right now. Choose another.",
    });
  }

  if (draft.workspaceName.trim() === "") {
    issues.push({ step: "start", message: "Give this workspace a name." });
  }

  const layoutError = customLayoutError(
    draft.rows,
    draft.columns,
    configuredMachineLimit,
  );
  if (layoutError !== null) {
    issues.push({ step: "layout", message: layoutError });
  }
  const machineLimit = terminalLimit(configuredMachineLimit);
  if (draft.terminalCount < 1 || draft.terminalCount > machineLimit) {
    issues.push({
      step: "layout",
      message: `Choose between 1 and ${machineLimit} terminal panes.`,
    });
  }
  if (draft.terminalCount > draft.rows * draft.columns) {
    issues.push({
      step: "layout",
      message: "The grid is too small for that many terminal panes.",
    });
  }
  if (draft.terminalAssignments.length !== draft.terminalCount) {
    issues.push({
      step: "layout",
      message: "The pane list does not match the chosen terminal count.",
    });
  }

  if (assignedTotal(draft.terminalAssignments) > draft.terminalCount) {
    issues.push({
      step: "agents",
      message: "More runtimes are allocated than there are terminal panes.",
    });
  }

  // Readiness is re-checked here rather than by silently clearing panes: an
  // allocation the user made is theirs to change.
  const ready = new Set(
    assignableRuntimes(runtimes).map((runtime) => runtime.runtimeId),
  );
  const unready = new Set(
    draft.terminalAssignments
      .map((entry) => entry.runtimeId)
      .filter((id): id is string => id !== null && !ready.has(id)),
  );
  for (const runtimeId of unready) {
    const detected = (runtimes ?? []).find(
      (runtime) => runtime.runtimeId === runtimeId,
    );
    issues.push({
      step: "agents",
      message:
        runtimes === null
          ? "Still checking which coding-agent CLIs are ready."
          : `${detected?.displayName ?? runtimeId} is not ready to launch. Fix it in Settings, or unassign its panes.`,
    });
  }

  return issues;
}

/** Issues that block leaving `step`. Later steps do not block an earlier one. */
export function issuesForStep(
  issues: ReadonlyArray<SetupIssue>,
  step: SetupStep,
): SetupIssue[] {
  const limit = SETUP_STEPS.indexOf(step);
  return issues.filter((issue) => SETUP_STEPS.indexOf(issue.step) <= limit);
}

export function canLeaveStep(
  draft: WorkspaceSetupDraft,
  context: SetupContext,
): boolean {
  return issuesForStep(draftIssues(draft, context), draft.currentStep).length === 0;
}

export function stepAfter(step: SetupStep): SetupStep | null {
  return SETUP_STEPS[SETUP_STEPS.indexOf(step) + 1] ?? null;
}

export function stepBefore(step: SetupStep): SetupStep | null {
  const index = SETUP_STEPS.indexOf(step);
  return index <= 0 ? null : SETUP_STEPS[index - 1];
}

/* --- what gets saved --- */

export interface TerminalPreview {
  position: number;
  displayName: string;
  runtimeId: string | null;
  /** `Claude Code 2.1.220`, or the unassigned label. Never invented. */
  runtimeLabel: string;
  role: TerminalRole | null;
}

export function terminalPreviews(
  draft: WorkspaceSetupDraft,
  runtimes: RuntimeDetection[] | null,
): TerminalPreview[] {
  return draft.terminalAssignments.map((assignment, index) => {
    const detected = (runtimes ?? []).find(
      (runtime) => runtime.runtimeId === assignment.runtimeId,
    );
    return {
      position: index,
      displayName: `Terminal ${index + 1}`,
      runtimeId: assignment.runtimeId,
      runtimeLabel:
        assignment.runtimeId === null
          ? UNASSIGNED_LABEL
          : detected === undefined
            ? assignment.runtimeId
            : detected.version === null
              ? detected.displayName
              : `${detected.displayName} ${detected.version}`,
      role: assignment.role,
    };
  });
}

/** How many panes each runtime would open, for the confirmation summary. */
export interface StartupPlan {
  /** Runtime id to pane count, only for runtimes that have panes. */
  byRuntime: Array<{ runtimeId: string; label: string; count: number }>;
  total: number;
  unassigned: number;
  maximumConcurrent: number;
}

export function startupPlan(
  draft: WorkspaceSetupDraft,
  runtimes: RuntimeDetection[] | null,
  machineLimit?: number,
): StartupPlan {
  const counts = new Map<string, number>();
  let unassigned = 0;

  for (const assignment of draft.terminalAssignments) {
    if (assignment.runtimeId === null) {
      unassigned += 1;
      continue;
    }
    counts.set(
      assignment.runtimeId,
      (counts.get(assignment.runtimeId) ?? 0) + 1,
    );
  }

  return {
    byRuntime: [...counts.entries()].map(([runtimeId, count]) => ({
      runtimeId,
      label:
        (runtimes ?? []).find((runtime) => runtime.runtimeId === runtimeId)
          ?.displayName ?? runtimeId,
      count,
    })),
    total: draft.terminalAssignments.length - unassigned,
    unassigned,
    maximumConcurrent: Math.min(
      draft.terminalCount,
      terminalLimit(machineLimit),
    ),
  };
}

/**
 * The payload the Rust side validates and saves. It carries no ids and no
 * path: Rust mints the ids and takes the folder from the separately validated
 * project path.
 */
export function toWorkspaceDraft(
  draft: WorkspaceSetupDraft,
  machineLimit?: number,
): WorkspaceDraftInput {
  const assigned = assignedTotal(draft.terminalAssignments);
  const autoStart = draft.autoStartAssignedTerminals && assigned > 0;

  // Picking the project folder itself is the same answer as "the project
  // folder"; send the honest null rather than restating the path.
  const workingDir =
    draft.workingDir !== null &&
    draft.selectedProjectPath !== null &&
    draft.workingDir === draft.selectedProjectPath
      ? null
      : draft.workingDir;

  return {
    name: draft.workspaceName.trim(),
    layout: {
      presetId: draft.selectedPreset,
      rows: draft.rows,
      columns: draft.columns,
      terminalCount: draft.terminalCount,
      custom: draft.selectedPreset === CUSTOM_PRESET_ID,
      paneSizes: [],
    },
    terminals: draft.terminalAssignments.map((assignment) => ({
      runtimeId: assignment.runtimeId,
      role: assignment.role,
      workingDir,
    })),
    concurrency: {
      maximumConcurrentSessions: Math.min(
        draft.terminalCount,
        terminalLimit(machineLimit),
      ),
      autoStartAssignedTerminals: autoStart,
      // Rust refuses auto-start with a manual mode, so the two stay in step.
      startupMode: autoStart ? "parallel" : "manual",
      startupDelayMs: 200,
      stopAllOnWorkspaceClose: false,
      // The only mode that exists. Worktree isolation is refused by Rust.
      isolationMode: "sharedProjectFolder",
    },
  };
}

/* --- the saved grid, once it is open --- */

/** What one pane is doing. Never a percentage — nothing here has progress. */
export type PaneState =
  | "unassigned"
  | "runtimeUnavailable"
  | "ready"
  | "waitingForSlot"
  | "starting"
  | "running"
  | "stopping"
  | "ended"
  | "failed";

export const PANE_STATE_LABELS: Record<PaneState, string> = {
  unassigned: "Unassigned",
  runtimeUnavailable: "Runtime unavailable",
  ready: "Ready to start",
  waitingForSlot: "Waiting for concurrency slot",
  starting: "Starting",
  running: "Running",
  stopping: "Stopping",
  ended: "Ended",
  failed: "Failed",
};

export interface PaneStartAvailability {
  state: PaneState;
  /** False for an unassigned pane: it has no Start button at all. */
  startable: boolean;
  enabled: boolean;
  /** Always spelled out, so a disabled button explains itself. */
  reason: string | null;
}

/** A readiness refusal that tells the operator how to recover the pane. */
function runtimeLaunchReason(detection: RuntimeDetection): string {
  const loginCommand =
    detection.readiness === "authenticationRequired"
      ? detection.loginCommand.trim()
      : "";
  if (loginCommand.length > 0) {
    return `${detection.displayName} is not ready to launch. Run \`${loginCommand}\` in a terminal, then refresh agents in Settings.`;
  }
  return `${detection.displayName} is not ready to launch. Check it in Settings.`;
}

/**
 * Whether one pane of an open workspace may start a session.
 *
 * Panes are independent: another terminal running is *not* a reason to refuse
 * this one. Only this pane's own session, its own runtime, and the workspace's
 * concurrency limit can stop it.
 */
export function paneStartAvailability(input: {
  terminal: TerminalConfiguration;
  projectAccessible: boolean;
  runtimes: RuntimeDetection[] | null;
  /** This pane's own session, found by terminal id. Never a shared "active" one. */
  session: RuntimeSessionRecord | null;
  starting: boolean;
  /** Live sessions across the workspace right now. */
  liveCount: number;
  /** What the workspace policy allows, already capped by Rust. */
  maximumConcurrent: number;
  /** Application-wide live sessions, when the Rust capacity query has resolved. */
  applicationLiveCount?: number;
  /** Hard application ceiling returned with `applicationLiveCount`. */
  applicationMaximum?: number;
}): PaneStartAvailability {
  const { terminal, runtimes, session, starting } = input;

  if (terminal.runtimeId === null) {
    return {
      state: "unassigned",
      startable: false,
      enabled: false,
      reason: "No runtime is assigned to this pane.",
    };
  }

  // This pane's own session comes first: a running pane describes itself.
  if (session !== null && isSessionLive(session.status)) {
    const state: PaneState =
      session.status === "stopping"
        ? "stopping"
        : session.status === "running"
          ? "running"
          : "starting";
    return { state, startable: true, enabled: false, reason: null };
  }
  if (starting) {
    return { state: "starting", startable: true, enabled: false, reason: null };
  }

  if (runtimes === null) {
    return {
      state: "ready",
      startable: true,
      enabled: false,
      reason: "Still checking which CLIs are installed.",
    };
  }
  if (!input.projectAccessible) {
    return {
      state: "runtimeUnavailable",
      startable: true,
      enabled: false,
      reason: "This project folder cannot be reached right now.",
    };
  }

  const detected = runtimes.find(
    (runtime) => runtime.runtimeId === terminal.runtimeId,
  );
  if (detected === undefined) {
    return {
      state: "runtimeUnavailable",
      startable: true,
      enabled: false,
      reason: "That runtime is no longer detected on this machine.",
    };
  }
  if (!launchable(detected)) {
    return {
      state: "runtimeUnavailable",
      startable: true,
      enabled: false,
      reason: runtimeLaunchReason(detected),
    };
  }

  // Global capacity is checked separately from this workspace's policy. A pane
  // must not invite a start that Rust already knows will exceed machine capacity.
  if (
    input.applicationLiveCount !== undefined &&
    input.applicationMaximum !== undefined &&
    input.applicationLiveCount >= input.applicationMaximum
  ) {
    return {
      state: "waitingForSlot",
      startable: true,
      enabled: false,
      reason: "Application session limit reached. Stop a session in another workspace.",
    };
  }

  // Workspace capacity, not "someone else is running": the pane is told the real reason.
  // Rust has already validated this policy against the native machine limit.
  const limit = input.maximumConcurrent;
  if (input.liveCount >= limit) {
    return {
      state: "waitingForSlot",
      startable: true,
      enabled: false,
      reason: "Workspace session limit reached.",
    };
  }

  // A finished session leaves the pane ready to run again, and says how it went.
  const state: PaneState =
    session === null
      ? "ready"
      : session.status === "failed"
        ? "failed"
        : session.status === "stopped" || session.status === "completed"
          ? "ended"
          : "ready";

  return { state, startable: true, enabled: true, reason: null };
}

export interface WorkspaceSessionCounts {
  running: number;
  starting: number;
  stopping: number;
  failed: number;
  ready: number;
  unassigned: number;
  /** Live processes: what the concurrency limit is actually measured against. */
  live: number;
  maximumConcurrent: number;
}

/** The workspace status area. Every number is counted, never estimated. */
export function workspaceSessionCounts(
  states: ReadonlyArray<PaneState>,
  maximumConcurrent: number,
): WorkspaceSessionCounts {
  const count = (state: PaneState) =>
    states.filter((entry) => entry === state).length;

  return {
    running: count("running"),
    starting: count("starting"),
    stopping: count("stopping"),
    failed: count("failed"),
    ready: count("ready") + count("waitingForSlot"),
    unassigned: count("unassigned"),
    live: count("running") + count("starting") + count("stopping"),
    maximumConcurrent,
  };
}

/** Panes a Start all would actually launch, so the button can be honest. */
export function startableTerminals(
  terminals: ReadonlyArray<TerminalConfiguration>,
  paneStates: Record<string, PaneState>,
): TerminalConfiguration[] {
  return terminals.filter((terminal) => {
    const state = paneStates[terminal.id] ?? "ready";
    return (
      terminal.runtimeId !== null &&
      (state === "ready" || state === "ended" || state === "failed")
    );
  });
}

/** Panes whose last attempt failed, for Restart failed. */
export function failedTerminals(
  terminals: ReadonlyArray<TerminalConfiguration>,
  paneStates: Record<string, PaneState>,
): TerminalConfiguration[] {
  return terminals.filter((terminal) => paneStates[terminal.id] === "failed");
}

/** How a saved pane is labelled before anything runs in it. */
export function terminalRuntimeLabel(
  terminal: TerminalConfiguration,
  runtimes: RuntimeDetection[] | null,
): string {
  if (terminal.runtimeId === null) return UNASSIGNED_LABEL;
  const detected = (runtimes ?? []).find(
    (runtime) => runtime.runtimeId === terminal.runtimeId,
  );
  if (detected === undefined) return terminal.runtimeId;
  return detected.version === null
    ? detected.displayName
    : `${detected.displayName} ${detected.version}`;
}

/* --- adding a pane to a workspace that is already open --- */

/** One row of the Add pane menu. */
export interface AddPaneChoice {
  /** What Rust is asked to save. */
  runtimeId: string;
  label: string;
  /** `AgentIcon`'s glyph key. Never a path or a URL. */
  iconKey: string;
  /** What is unusual about this agent, or null when there is nothing to say. */
  note: string | null;
}

/**
 * The agents a new pane may be given, in detection order.
 *
 * Deliberately the same rule as the wizard and the start dialog
 * ([`assignableRuntimes`]): an agent that could not be launched is not offered,
 * because a pane holding it would have a Start button that always refuses.
 */
export function addPaneChoices(
  runtimes: RuntimeDetection[] | null,
): AddPaneChoice[] {
  return [
    ...assignableRuntimes(runtimes).map((detection) => ({
      runtimeId: detection.runtimeId,
      label: detection.displayName,
      iconKey: detection.iconKey,
      // Only the states that are not plainly "installed and ready" say
      // anything, so the common row stays a name and a mark.
      note:
        agentState(detection) === "installed"
          ? null
          : AGENT_STATE_LABELS[agentState(detection)],
    })),
  ];
}

/**
 * Why this workspace cannot take another pane, or null when it can.
 *
 * Mirrors what `workspaces::add_terminal` refuses, so the button explains
 * itself instead of opening a menu whose every row fails.
 */
export function addPaneRefusal(
  configuration: WorkspaceConfiguration,
  machineLimit?: number,
): string | null {
  if (configuration.productMode !== "proofspace") {
    return "A ProofSwarm workspace allocates its own panes when a plan is approved.";
  }
  const limit = terminalLimit(machineLimit);
  if (configuration.terminals.length >= limit) {
    return `This workspace already has ${limit} panes, which is this computer's current terminal capacity.`;
  }
  return null;
}

/** `4 Claude Code · 4 Codex CLI · 1 unassigned`, for the sidebar and recents. */
export function allocationSummary(
  configuration: WorkspaceConfiguration,
  runtimes: RuntimeDetection[] | null,
): string {
  const counts = new Map<string, number>();
  let unassigned = 0;

  for (const terminal of configuration.terminals) {
    if (terminal.runtimeId === null) {
      unassigned += 1;
      continue;
    }
    counts.set(terminal.runtimeId, (counts.get(terminal.runtimeId) ?? 0) + 1);
  }

  const parts = [...counts.entries()].map(([runtimeId, count]) => {
    const detected = (runtimes ?? []).find(
      (runtime) => runtime.runtimeId === runtimeId,
    );
    return `${count} ${detected?.displayName ?? runtimeId}`;
  });
  if (unassigned > 0) parts.push(`${unassigned} unassigned`);

  return parts.length === 0 ? "No runtimes assigned" : parts.join(" · ");
}

/** Relative time for a recents list. Coarse on purpose: it is a hint, not a log. */
export function lastOpenedLabel(timestamp: number, now: number): string {
  const minutes = Math.max(0, Math.round((now - timestamp) / 60_000));
  if (minutes < 1) return "Just now";
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.round(hours / 24);
  return days === 1 ? "Yesterday" : `${days}d ago`;
}
