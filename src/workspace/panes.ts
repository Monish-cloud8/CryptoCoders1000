/**
 * The model every agent pane renders from.
 *
 * `AgentPane` knows nothing about the planner: it reads this shape and nothing
 * else, so a later milestone can fill the same fields from a Claude Code or
 * Codex CLI session without touching the component.
 *
 * Pure and dependency-free (types only) so it can be unit tested with
 * `node --test`. Every field an agent has not produced is `null` or empty —
 * an inactive agent must never look like a busy one.
 */

import type {
  AgentEventRecord,
  AgentRole,
  AgentRunRecord,
  ModelTier,
  RunStatus,
  RuntimeDetection,
} from "../types";
import type { PaneId } from "./layout";
import { builderRuntimeMessage, runtimeSummary } from "./runtimes.ts";

export type AgentPaneStatus =
  | "notStarted"
  | "waiting"
  | "queued"
  | "running"
  | "completed"
  | "failed"
  | "cancelled"
  /** Finished with nothing verifying what it achieved. */
  | "ended"
  /** A stored plan that predates run history. Not a failure, just unknown. */
  | "historyUnavailable";

export interface TokenUsage {
  input: number;
  output: number;
}

export interface AgentPaneAction {
  id: string;
  label: string;
  disabled: boolean;
  /** Shown as a tooltip and as text, so the reason is never colour-only. */
  hint: string | null;
}

export interface AgentPaneModel {
  paneId: PaneId;
  role: AgentRole;
  title: string;
  status: AgentPaneStatus;
  /** Human-readable status. Never rely on colour alone to convey it. */
  statusLabel: string;
  /** Why the pane looks the way it does. Always honest about what is missing. */
  message: string;

  /* Filled by a real run; null until one exists. */
  runId: string | null;
  /** Future: the CLI runtime that owns the session, e.g. a Claude Code run. */
  runtimeId: string | null;
  sessionId: string | null;
  providerId: string | null;
  modelId: string | null;
  tier: ModelTier | null;
  startedAt: number | null;
  durationMs: number | null;
  estimatedCostUsd: number | null;
  tokenUsage: TokenUsage | null;
  commandSummary: string | null;
  workingDirectory: string | null;
  errorSummary: string | null;
  /** What is installed locally. Never a claim that this pane can run it. */
  runtimeSummary: string | null;

  /* Streams and evidence. Empty means empty — never a placeholder row. */
  events: AgentEventRecord[];
  filesChanged: string[];
  permissionRequests: string[];
  evidence: string[];

  actions: AgentPaneAction[];
}

const RUN_STATUS_TO_PANE: Record<RunStatus, AgentPaneStatus> = {
  queued: "queued",
  running: "running",
  waiting: "waiting",
  completed: "completed",
  failed: "failed",
  cancelled: "cancelled",
  ended: "ended",
};

export const PANE_STATUS_LABELS: Record<AgentPaneStatus, string> = {
  notStarted: "Not started",
  waiting: "Waiting",
  queued: "Queued",
  running: "Running",
  completed: "Completed",
  failed: "Failed",
  cancelled: "Cancelled",
  ended: "Ended without verification",
  historyUnavailable: "History unavailable",
};

/** What a Builder session actually is, said once and appended to the message. */
export const CLI_PENDING_HINT =
  "Sessions run each agent's own official interface, in this project folder.";

/** An agent with no runtime behind it yet. Nothing here is invented. */
function idleModel(
  paneId: PaneId,
  role: AgentRole,
  title: string,
  status: AgentPaneStatus,
  message: string,
): AgentPaneModel {
  return {
    paneId,
    role,
    title,
    status,
    statusLabel: PANE_STATUS_LABELS[status],
    message,
    runId: null,
    runtimeId: null,
    sessionId: null,
    providerId: null,
    modelId: null,
    tier: null,
    startedAt: null,
    durationMs: null,
    estimatedCostUsd: null,
    tokenUsage: null,
    commandSummary: null,
    workingDirectory: null,
    errorSummary: null,
    runtimeSummary: null,
    events: [],
    filesChanged: [],
    permissionRequests: [],
    evidence: [],
    actions: [],
  };
}

export interface PlannerPaneInput {
  /** The most recent planner run for this task, or null when none is stored. */
  run: AgentRunRecord | null;
  events: AgentEventRecord[];
  hasPlan: boolean;
  workingDirectory: string | null;
}

/**
 * The planner is the one agent that really runs today, so this is the only
 * builder that reads stored run and event records.
 */
export function plannerPaneModel({
  run,
  events,
  hasPlan,
  workingDirectory,
}: PlannerPaneInput): AgentPaneModel {
  const base = idleModel(
    "planner",
    "planner",
    "Planner Agent",
    "notStarted",
    "No planning run yet. Describe a request and create a plan to start one.",
  );

  if (run === null) {
    if (!hasPlan) return base;
    return {
      ...base,
      status: "historyUnavailable",
      statusLabel: PANE_STATUS_LABELS.historyUnavailable,
      message:
        "This plan was saved before FlagForge AI recorded planner runs, so there is no activity history for it. Re-run planning to record one.",
      workingDirectory,
      actions: plannerActions(true),
    };
  }

  const status = RUN_STATUS_TO_PANE[run.status];
  return {
    ...base,
    status,
    statusLabel: PANE_STATUS_LABELS[status],
    message:
      status === "failed"
        ? (run.errorSummary ?? "The planning run failed.")
        : (latestEventMessage(events) ??
          "The run was recorded without any events."),
    runId: run.id,
    providerId: run.providerId || null,
    modelId: run.modelId || null,
    tier: run.selectedModelTier,
    startedAt: run.startedAt,
    durationMs: run.durationMs,
    estimatedCostUsd: run.estimatedCostUsd,
    workingDirectory,
    errorSummary: run.errorSummary,
    events,
    actions: plannerActions(hasPlan),
  };
}

/** Only controls the backend actually supports. No pause, no cancel. */
function plannerActions(hasPlan: boolean): AgentPaneAction[] {
  return [
    {
      id: "view-plan",
      label: "View plan",
      disabled: !hasPlan,
      hint: hasPlan ? null : "No plan has been generated for this task yet.",
    },
    {
      id: "re-run",
      label: "Re-run",
      disabled: false,
      hint: "Re-run planning with the current request.",
    },
  ];
}

/** The newest operational line, used as the pane's one-line status. */
function latestEventMessage(events: AgentEventRecord[]): string | null {
  if (events.length === 0) return null;
  return events.reduce((latest, event) =>
    event.sequence > latest.sequence ? event : latest,
  ).message;
}

/**
 * Detection changes what the pane knows, never what it does: the builder stays
 * "Not started" and its one action stays disabled whatever is installed.
 */
export function builderPaneModel(
  runtimes: RuntimeDetection[] | null = null,
): AgentPaneModel {
  return {
    ...idleModel(
      "builder",
      "builder",
      "Builder Agent",
      "notStarted",
      `Not started. No runtime is selected and no code has been written. ${builderRuntimeMessage(runtimes)} ${CLI_PENDING_HINT}`,
    ),
    runtimeSummary: runtimeSummary(runtimes),
    actions: [
      {
        id: "start-builder",
        label: "Start builder",
        disabled: true,
        hint: CLI_PENDING_HINT,
      },
    ],
  };
}

export function testerPaneModel(): AgentPaneModel {
  return idleModel(
    "tester",
    "tester",
    "Tester Agent",
    "waiting",
    "Waiting for an implementation. No commands have been run, no tests have been executed and there is no verification evidence yet.",
  );
}

export function reviewerPaneModel(): AgentPaneModel {
  return idleModel(
    "reviewer",
    "reviewer",
    "Reviewer Agent",
    "waiting",
    "Waiting for an implementation. There are no review findings and nothing has been approved.",
  );
}

/** True when this pane has anything real to show in its activity stream. */
export function hasActivity(model: AgentPaneModel): boolean {
  return model.events.length > 0;
}
