/**
 * What the Manager screen renders, and what it will not.
 *
 * Every decision worth arguing with is made in Rust; this is the reading of it.
 * The rules that matter here are negative ones: no progress is invented, an
 * assignment is never described as complete because its process exited, and a
 * model is only ever called "launched" when Rust confirmed it put it on the
 * command line.
 *
 * Pure and dependency-free (types only) so it can be unit tested with
 * `node --test`.
 */

import type {
  ManagerRole,
  ManagerState,
  ManagerTask,
  ManagerTaskGraph,
  ManagerTaskStatus,
  ModelTier,
  PromptDispatchStatus,
  ReasoningLevel,
  TeamSizeDecision,
} from "../types";

export const ROLE_LABELS: Record<ManagerRole, string> = {
  coordinator: "Coordinator",
  planner: "Planner",
  researcher: "Researcher",
  scout: "Scout",
  frontendBuilder: "Frontend builder",
  backendBuilder: "Backend builder",
  generalBuilder: "Builder",
  tester: "Tester",
  reviewer: "Reviewer",
  securityReviewer: "Security reviewer",
  integrationAgent: "Integration",
};

/** Spelled out, so status never depends on colour alone. */
export const TASK_STATUS_LABELS: Record<ManagerTaskStatus, string> = {
  waitingForDependency: "Waiting on another agent",
  ready: "Ready to start",
  dispatched: "Assignment sent",
  running: "Running",
  blocked: "Blocked",
  failed: "Failed",
  ended: "Session ended",
  completed: "Verified complete",
  cancelled: "Cancelled",
};

export const DISPATCH_STATUS_LABELS: Record<PromptDispatchStatus, string> = {
  waitingForDependency: "Waiting on another agent",
  waitingForTerminal: "Not started",
  startingSession: "Waiting for CLI",
  waitingForUser: "Waiting on you in its terminal",
  readyToDispatch: "Ready to send",
  dispatched: "Sent",
  failed: "Failed",
  cancelled: "Cancelled",
};

export const TIER_LABELS_SHORT: Record<ModelTier, string> = {
  economy: "Economy",
  balanced: "Balanced",
  advanced: "Advanced",
};

export const REASONING_LABELS: Record<ReasoningLevel, string> = {
  low: "Low effort",
  medium: "Medium effort",
  high: "High effort",
};

/** Roles that change files. Two of them at once is the shared-folder risk. */
export function writesFiles(role: ManagerRole): boolean {
  return (
    role === "frontendBuilder" ||
    role === "backendBuilder" ||
    role === "generalBuilder" ||
    role === "integrationAgent"
  );
}

/**
 * How the model is described on an agent card.
 *
 * Before launch this is a recommendation and says so. After launch it reports
 * only what Rust confirmed it sent — which for a CLI that documents no model
 * names is nothing at all, stated plainly rather than dressed up.
 */
export function modelLabel(task: ManagerTask): string {
  const tier = TIER_LABELS_SHORT[task.model.selectedModelTier];
  if (task.model.confirmedModelId !== null) {
    return `${task.model.confirmedModelId} · launched`;
  }
  if (task.model.launchNotes.length > 0) {
    return `${tier} tier · CLI default used`;
  }
  if (task.model.recommendedModelId === null) {
    return `${tier} tier · recommendation only`;
  }
  return `${task.model.recommendedModelId} · recommended`;
}

export function reasoningLabel(task: ManagerTask): string | null {
  const level = task.model.confirmedReasoningLevel ?? task.model.selectedReasoningLevel;
  if (level === null) return null;
  return task.model.confirmedReasoningLevel === null
    ? `${REASONING_LABELS[level]} · recommended`
    : REASONING_LABELS[level];
}

/** The titles this task waits on, for the dependency line on its card. */
export function dependencyTitles(
  graph: ManagerTaskGraph,
  task: ManagerTask,
): string[] {
  return task.dependencies
    .map((id) => graph.tasks.find((entry) => entry.id === id)?.title)
    .filter((title): title is string => title !== undefined);
}

/**
 * The tasks in dependency order, so the graph reads top to bottom.
 *
 * A cycle would make this impossible; Rust refuses to approve one, and whatever
 * is left over is appended rather than dropped so nothing disappears from view.
 */
export function orderedTasks(graph: ManagerTaskGraph): ManagerTask[] {
  const done = new Set<string>();
  const ordered: ManagerTask[] = [];
  let remaining = [...graph.tasks];

  while (remaining.length > 0) {
    const ready = remaining.filter((task) =>
      task.dependencies.every(
        (id) => done.has(id) || !graph.tasks.some((entry) => entry.id === id),
      ),
    );
    if (ready.length === 0) break;
    for (const task of ready) {
      ordered.push(task);
      done.add(task.id);
    }
    remaining = remaining.filter((task) => !done.has(task.id));
  }
  return [...ordered, ...remaining];
}

export interface LaunchSummary {
  agents: number;
  byRuntime: Array<{ runtimeId: string; count: number }>;
  /** Agents that could start at once, if the user starts them all. */
  parallel: number;
  waiting: number;
  unusedTerminals: number;
  requiresAcknowledgement: boolean;
}

/** The final-confirmation figures. Counted from the plan, never estimated. */
export function launchSummary(
  graph: ManagerTaskGraph,
  totalTerminals: number,
): LaunchSummary {
  const byRuntime: Array<{ runtimeId: string; count: number }> = [];
  for (const task of graph.tasks) {
    const entry = byRuntime.find(
      (candidate) => candidate.runtimeId === task.routing.selectedRuntimeId,
    );
    if (entry === undefined) {
      byRuntime.push({ runtimeId: task.routing.selectedRuntimeId, count: 1 });
    } else {
      entry.count += 1;
    }
  }

  const parallel = graph.tasks.filter(
    (task) => task.dependencies.length === 0,
  ).length;

  return {
    agents: graph.tasks.length,
    byRuntime,
    parallel,
    waiting: graph.tasks.length - parallel,
    unusedTerminals: Math.max(0, totalTerminals - graph.tasks.length),
    requiresAcknowledgement: graph.requiresSharedFolderAcknowledgement,
  };
}

/** One honest sentence about the team, for the top of the approval screen. */
export function teamHeadline(team: TeamSizeDecision): string {
  const agents = `${team.recommendedAgentCount} agent${
    team.recommendedAgentCount === 1 ? "" : "s"
  }`;
  const idle = team.availableTerminalCount - team.recommendedAgentCount;
  return idle > 0
    ? `${agents}, with ${idle} ready terminal${idle === 1 ? "" : "s"} left idle`
    : agents;
}

export interface AssignmentView {
  task: ManagerTask;
  status: PromptDispatchStatus;
  /** Why the prompt cannot be sent yet, or null when it can. */
  blockedReason: string | null;
  /** A dispatch failed and may be tried again. */
  canRetry: boolean;
  sent: boolean;
}

/** What each assignment row shows after launch. */
export function assignmentViews(state: ManagerState): AssignmentView[] {
  if (state.graph === null) return [];
  return orderedTasks(state.graph).map((task) => {
    const status = state.dispatchStatus[task.id] ?? "waitingForTerminal";
    const failed = state.dispatches.some(
      (entry) => entry.managerTaskId === task.id && entry.status === "failed",
    );
    return {
      task,
      status,
      blockedReason: state.blockedReasons[task.id] ?? null,
      canRetry: failed && status !== "dispatched",
      sent: status === "dispatched",
    };
  });
}

/**
 * The one-line status of the whole run.
 *
 * There is deliberately no percentage: FlagForge AI does not know how far through
 * an agent is, and a made-up number would be the most misleading thing on the
 * screen.
 */
export function overallStatus(state: ManagerState): string {
  if (state.request === null) return "No plan yet";
  if (state.graph === null) return "No assignments";

  const tasks = state.graph.tasks;
  const running = tasks.filter((task) => task.status === "running").length;
  const waiting = tasks.filter(
    (task) => task.status === "waitingForDependency",
  ).length;
  const failed = tasks.filter((task) => task.status === "failed").length;
  const ended = tasks.filter((task) => task.status === "ended").length;
  const verified = tasks.filter((task) => task.status === "completed").length;

  const parts: string[] = [];
  if (running > 0) parts.push(`${running} running`);
  if (waiting > 0) parts.push(`${waiting} waiting`);
  if (failed > 0) parts.push(`${failed} failed`);
  // "Ended" and "verified" are different things and stay different things.
  if (ended > 0) parts.push(`${ended} ended`);
  if (verified > 0) parts.push(`${verified} verified`);

  if (parts.length === 0) {
    return state.request.status === "approved"
      ? "Approved — nothing started yet"
      : "Waiting for approval";
  }
  return parts.join(" · ");
}

/**
 * Whether the plan may be approved from the UI's point of view. Rust checks all
 * of this again; this only decides whether the button is offered.
 */
/**
 * A missing terminal is deliberately not a blocker any more: approval allocates
 * one, creating it when nothing is free. What *is* still a blocker is a plan
 * that cannot fit at all, and that comes from Rust's own allocation preview.
 */
export function approvalBlockers(
  graph: ManagerTaskGraph,
  acknowledged: boolean,
): string[] {
  const blockers: string[] = [];
  if (graph.tasks.length === 0) {
    blockers.push("This plan has no agents in it.");
  }
  for (const task of graph.tasks) {
    if (!task.promptQuality.hasAcceptanceCriteria) {
      blockers.push(`“${task.title}” has no acceptance criteria.`);
    } else if (task.promptQuality.score < 70) {
      blockers.push(`The prompt for “${task.title}” needs more detail.`);
    }
  }
  if (graph.requiresSharedFolderAcknowledgement && !acknowledged) {
    blockers.push(
      "Accept that several agents will write in the same folder before launching.",
    );
  }
  return blockers;
}
