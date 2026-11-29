/**
 * What the Manager screen may say about the CLI Manager Brain.
 *
 * The rules here are almost all negative. No fake percentage; no "ready"
 * because a process went quiet; no model described as launched that FlagForge AI
 * only recommended; no claim that FlagForge AI stopped the Manager from editing
 * when the CLI does not actually guarantee that.
 *
 * Pure and dependency-free (types only) so it can be unit tested with
 * `node --test`.
 */

import type {
  BrainRuntimeChoice,
  CliManagerProposalVersion,
  ManagerBrainSession,
  ManagerBrainSessionStatus,
  ManagerBrainView,
  ManagerIntelligence,
  ManagerModelPreference,
  ModelTier,
} from "../types";

export const INTELLIGENCE_LABELS: Record<ManagerIntelligence, string> = {
  automatic: "Automatic",
  claudeCode: "Claude Code",
  codexCli: "Codex CLI",
  deterministicOnly: "FlagForge AI only",
};

export const INTELLIGENCE_HINTS: Record<ManagerIntelligence, string> = {
  automatic: "Use whichever CLI is signed in and ready.",
  claudeCode: "Plan with Claude Code.",
  codexCli: "Plan with Codex CLI.",
  deterministicOnly:
    "FlagForge AI's own planner. Runs locally and uses none of your CLI allowance.",
};

export const MODEL_PREFERENCE_LABELS: Record<ManagerModelPreference, string> = {
  automatic: "Automatic",
  economy: "Economy",
  balanced: "Balanced",
  advanced: "Advanced",
};

export const TIER_LABELS: Record<ModelTier, string> = {
  economy: "Economy",
  balanced: "Balanced",
  advanced: "Advanced",
};

/**
 * What the user is told the Manager is doing, in its own words.
 *
 * "Waiting for CLI" and "Analyzing" are different things and stay different:
 * a session that has printed nothing is not thinking, it is starting.
 */
export const BRAIN_STATUS_LABELS: Record<ManagerBrainSessionStatus, string> = {
  planned: "Ready to start",
  starting: "Starting Manager",
  authenticationRequired: "Manager requires attention",
  waitingForCli: "Waiting for CLI",
  ready: "Ready for the request",
  analyzing: "Analyzing project",
  awaitingProposal: "Building team proposal",
  proposalReceived: "Proposal ready",
  invalidProposal: "Proposal could not be used",
  needsUserInput: "The Manager has questions",
  usageLimitReached: "Usage limit reached",
  failed: "Manager failed",
  ended: "Manager ended",
  cancelled: "Cancelled",
};

/** Statuses where nothing more happens without the user. */
export function isSettled(status: ManagerBrainSessionStatus): boolean {
  return (
    status === "proposalReceived" ||
    status === "invalidProposal" ||
    status === "needsUserInput" ||
    status === "usageLimitReached" ||
    status === "authenticationRequired" ||
    status === "failed" ||
    status === "ended" ||
    status === "cancelled"
  );
}

/** Whether the Manager is blocked on something only a person can do. */
export function needsAttention(session: ManagerBrainSession | null): boolean {
  if (session === null) return false;
  return (
    session.status === "authenticationRequired" ||
    session.status === "needsUserInput" ||
    session.status === "usageLimitReached"
  );
}

/**
 * The steps shown while the Manager works, and which one it is on.
 *
 * A step list rather than a percentage: FlagForge AI knows which stage the
 * session reached, and does not know how far through a model is.
 */
export const ANALYSIS_STEPS = [
  "Starting Manager",
  "Waiting for CLI",
  "Analyzing project",
  "Building team proposal",
  "Validating proposal",
] as const;

export function analysisStep(status: ManagerBrainSessionStatus): number {
  switch (status) {
    case "planned":
    case "starting":
      return 0;
    case "waitingForCli":
    case "authenticationRequired":
      return 1;
    case "ready":
    case "analyzing":
      return 2;
    case "awaitingProposal":
      return 3;
    case "proposalReceived":
    case "invalidProposal":
    case "needsUserInput":
      return 4;
    default:
      return -1;
  }
}

/**
 * The model line for the Manager session itself.
 *
 * Recommended and launched are different words for different facts, and the
 * one that is true is the one shown.
 */
export function brainModelLabel(session: ManagerBrainSession): string {
  const tier = TIER_LABELS[session.requestedModelTier];
  if (session.confirmedLaunchModel !== null) {
    return `${session.confirmedLaunchModel} · launched`;
  }
  if (session.requestedModelRecommendation === null) {
    return `${tier} tier · CLI default used`;
  }
  return `${session.requestedModelRecommendation} · recommended`;
}

export interface UsagePlan {
  managerSessions: number;
  workerSessions: number;
  byRuntime: Array<{ runtimeId: string; count: number }>;
  /** Always shown before anything starts. Never a currency estimate. */
  notice: string;
}

/**
 * What starting this plan will actually consume, counted rather than estimated.
 *
 * The Manager session is included: hiding it would make the number wrong in the
 * one direction that matters.
 */
export function usagePlan(
  managerRuntimeId: string | null,
  workerRuntimeIds: string[],
): UsagePlan {
  const byRuntime: Array<{ runtimeId: string; count: number }> = [];
  const add = (runtimeId: string) => {
    const entry = byRuntime.find((candidate) => candidate.runtimeId === runtimeId);
    if (entry === undefined) byRuntime.push({ runtimeId, count: 1 });
    else entry.count += 1;
  };
  if (managerRuntimeId !== null) add(managerRuntimeId);
  for (const runtimeId of workerRuntimeIds) add(runtimeId);

  return {
    managerSessions: managerRuntimeId === null ? 0 : 1,
    workerSessions: workerRuntimeIds.length,
    byRuntime,
    // The exact wording the user is owed: what it costs them, and in whose
    // account. No API key required, and no claim that the allowance is endless.
    notice:
      "These use your signed-in Claude Code or Codex CLI allowances. No API key required, and FlagForge AI does not charge model usage itself.",
  };
}

/** The one-line summary of where the Manager runtime choice landed. */
export function runtimeChoiceLabel(
  choice: BrainRuntimeChoice,
  displayName: (runtimeId: string) => string,
): string {
  return choice.runtimeId === null
    ? "FlagForge AI's own planner"
    : displayName(choice.runtimeId);
}

export interface RepairSummary {
  /** What FlagForge AI changed, in the words the user reads. */
  actions: string[];
  warnings: string[];
  errors: string[];
  /** True when the CLI's plan was not usable and FlagForge AI's was used. */
  fellBack: boolean;
}

/**
 * The repairs and warnings from the newest proposal version.
 *
 * Only the concise decision summaries are surfaced; there is nothing here that
 * could carry a model's reasoning, because nothing stores it.
 */
export function repairSummary(view: ManagerBrainView): RepairSummary | null {
  const latest = latestVersion(view);
  if (latest === null) return null;
  return {
    actions: latest.comparison.reconciliationActions,
    warnings: latest.validation.warnings,
    errors: latest.validation.errors,
    fellBack: latest.validation.fallbackRequired,
  };
}

export function latestVersion(
  view: ManagerBrainView,
): CliManagerProposalVersion | null {
  if (view.versions.length === 0) return null;
  return view.versions.reduce((newest, entry) =>
    entry.version > newest.version ? entry : newest,
  );
}

/**
 * What the user may do right now.
 *
 * Retry is bounded by Rust; this only decides what to offer. Falling back to
 * FlagForge AI's own planner is always offered, because it always works.
 */
export interface BrainActions {
  canRetry: boolean;
  canSwitchRuntime: boolean;
  canFallBack: boolean;
  canOpenTerminal: boolean;
  canCancel: boolean;
  canAnswerQuestions: boolean;
}

export function brainActions(view: ManagerBrainView): BrainActions {
  const session = view.session;
  if (session === null) {
    return {
      canRetry: false,
      canSwitchRuntime: false,
      canFallBack: false,
      canOpenTerminal: false,
      canCancel: false,
      canAnswerQuestions: false,
    };
  }
  return {
    canRetry: view.canRetry,
    canSwitchRuntime: view.canRetry,
    canFallBack: view.canFallBack,
    // Always offered while a session exists: a login or a permission prompt is
    // answered there, by the user, and never by FlagForge AI.
    canOpenTerminal: session.runtimeSessionId !== null,
    canCancel: !isSettled(session.status),
    canAnswerQuestions:
      session.status === "needsUserInput" && view.questions.length > 0,
  };
}

/**
 * What to tell the user about a Manager that stopped.
 *
 * Every failure gets a sentence naming the cause, because "it failed" leaves
 * the user with nothing to act on.
 */
export function failureAdvice(session: ManagerBrainSession | null): string | null {
  if (session === null || session.failureCode === null) return null;
  switch (session.failureCode) {
    case "authenticationRequired":
      return "Open the Manager terminal and sign in there. FlagForge AI never signs in for you and never reads your credentials.";
    case "usageLimit":
      return "Your CLI account reported a usage limit. Try the other CLI, or use FlagForge AI's own planner.";
    case "noProposalProduced":
      return "The Manager ended without a plan. Open its terminal to see what it said, then retry or use FlagForge AI's own planner.";
    case "proposalNotJson":
    case "proposalRejected":
      return "The Manager's answer could not be used. FlagForge AI's own plan is still available.";
    case "proposalTooLarge":
      return "The Manager's answer was larger than FlagForge AI will read.";
    case "contextTooLarge":
      return "This project needs more context than one planning request can carry. Narrow the request, or use FlagForge AI's own planner.";
    case "managerModifiedProject":
      return "The project changed while the Manager was planning. FlagForge AI has not reverted anything.";
    case "launchRefused":
    case "runtimeNotReady":
      return "That CLI could not be started. Check it in Settings.";
    case "processExited":
      return "The Manager process ended early.";
    case "cancelled":
      return null;
  }
}

/**
 * Whether FlagForge AI may describe the Manager as read-only.
 *
 * It may not. Both CLIs are launched with their own restrictive setting, and
 * neither documents that as a guarantee — so the honest line says what was
 * asked for and that the working tree is checked afterwards.
 */
export const READ_ONLY_NOTICE =
  "FlagForge AI launches the Manager with each CLI's own read-only planning setting and tells it not to edit. That is not a guarantee, so FlagForge AI compares your working tree before and after and tells you if anything changed.";
