/**
 * What the conversational Manager screen renders, and what it refuses to say.
 *
 * The rules here are almost all negative. One active Manager source at a time
 * and never two contradictory ones; no model described as launched that
 * FlagForge AI only recommended; no percentage; a process that exited is awaiting
 * verification rather than complete; and no message that could carry a model's
 * reasoning, because nothing stores it.
 *
 * Pure and dependency-free (types only) so it can be unit tested with
 * `node --test`.
 */

import type {
  AutonomyMode,
  BudgetPreference,
  ConversationMessageType,
  ConversationView,
  ManagerBrainSession,
  ManagerBrainView,
  ManagerConversation,
  ManagerConversationMessage,
  ManagerIntelligence,
  ManagerState,
  ManagerTask,
  ModelConfirmation,
  PromptDispatchStatus,
  ClarificationQuestion,
  AllocationPlan,
  SubmitStatus,
  CompletionVerdict,
  VerificationResult,
  VerificationStatus,
} from "../types";
import { ROLE_LABELS, orderedTasks } from "./manager.ts";

/* --- the empty state --- */

export const EMPTY_HEADING = "What are you building?";

export const EMPTY_BODY =
  "Describe a feature, bug, error, or change. FlagForge AI will understand the task, choose the smallest useful agent team, create each assignment, and run the approved work.";

/** Compact starters. Each one is a beginning, not a finished request. */
export const STARTER_CHIPS: ReadonlyArray<{ label: string; seed: string }> = [
  { label: "Fix an error", seed: "This is failing — here is the error:\n\n" },
  { label: "Build a feature", seed: "Add " },
  { label: "Improve the UI", seed: "Make " },
  { label: "Review recent changes", seed: "Review the changes on this branch for " },
];

export const COMPOSER_PLACEHOLDER =
  "Describe a feature, paste an error, or ask FlagForge AI to change something…";

/* --- labels --- */

export const AUTONOMY_LABELS: Record<AutonomyMode, string> = {
  manual: "Manual",
  guided: "Guided",
  autonomousWithinScope: "Autonomous in scope",
};

export const AUTONOMY_HINTS: Record<AutonomyMode, string> = {
  manual: "Every session and every prompt waits for you.",
  guided:
    "You approve the plan once. Corrections inside it are sent for you; new agents or new scope ask again.",
  autonomousWithinScope:
    "Follow-ups and dependencies progress on their own inside the approved plan. New scope, new agents and destructive work still ask.",
};

export const QUALITY_LABELS: Record<BudgetPreference, string> = {
  economical: "Keep usage down",
  balanced: "Balanced",
  thorough: "Be thorough",
};

export const MESSAGE_KIND_LABELS: Record<ConversationMessageType, string> = {
  userRequest: "Request",
  userFollowUp: "Follow-up",
  errorReport: "Error report",
  clarificationQuestion: "Question",
  clarificationAnswer: "Answer",
  managerSummary: "Understanding",
  proposal: "Plan",
  proposalRevision: "Revised plan",
  executionUpdate: "Update",
  warning: "Warning",
  failure: "Problem",
  finalReport: "Report",
};

/* --- the composer --- */

export type ComposerAction = "send" | "newline" | "ignore";

/**
 * Enter sends, Shift+Enter breaks the line.
 *
 * A modifier held with Enter is a newline too: someone reaching for Cmd+Enter
 * meant to send, but sending on a half-typed line because a modifier slipped is
 * the worse mistake, so only a bare Enter commits.
 */
export function composerAction(key: {
  key: string;
  shiftKey: boolean;
  altKey?: boolean;
  ctrlKey?: boolean;
  metaKey?: boolean;
  isComposing?: boolean;
}): ComposerAction {
  if (key.key !== "Enter") return "ignore";
  // Mid-composition Enter belongs to the input method, never to the composer.
  if (key.isComposing === true) return "ignore";
  if (key.shiftKey || key.altKey === true || key.ctrlKey === true || key.metaKey === true) {
    return "newline";
  }
  return "send";
}

/** Whether there is anything worth sending. Rust checks this again. */
export function canSend(draft: string, working: boolean): boolean {
  return !working && draft.trim().length > 0;
}

/* --- message rendering --- */

export interface MessageBlock {
  kind: "text" | "code";
  content: string;
}

const LOG_SIGNALS = [
  "error:",
  "exception",
  "traceback",
  "at ",
  "panicked",
  "warning:",
  "  --> ",
  "stack trace",
];

/**
 * Whether an unfenced message is really a pasted log.
 *
 * Deliberately conservative: a prose sentence that happens to contain the word
 * "error" is still prose, so a block only counts as a log when several of its
 * lines look like one.
 */
export function looksLikeLog(text: string): boolean {
  const lines = text.split("\n").filter((line) => line.trim().length > 0);
  if (lines.length < 3) return false;
  const hits = lines.filter((line) => {
    const lower = line.toLowerCase();
    return (
      LOG_SIGNALS.some((signal) => lower.includes(signal)) ||
      /^\s{2,}/.test(line) ||
      /^[\w./-]+:\d+/.test(line.trim())
    );
  }).length;
  return hits * 2 >= lines.length;
}

/**
 * Splits a message into text and code blocks.
 *
 * Fenced blocks first, then a whole-message fallback for the case that actually
 * matters: a stack trace pasted straight in, with no fence around it.
 */
export function messageBlocks(content: string): MessageBlock[] {
  const blocks: MessageBlock[] = [];
  const parts = content.split(/```/);

  if (parts.length === 1) {
    if (looksLikeLog(content)) return [{ kind: "code", content: content.trimEnd() }];
    return content.trim().length === 0 ? [] : [{ kind: "text", content }];
  }

  parts.forEach((part, index) => {
    // Odd pieces are between fences; even pieces are outside them.
    if (index % 2 === 1) {
      // A leading language tag is not part of the code.
      const newline = part.indexOf("\n");
      const first = newline === -1 ? part : part.slice(0, newline);
      const body =
        newline !== -1 && /^[a-zA-Z0-9+#-]{0,16}$/.test(first.trim())
          ? part.slice(newline + 1)
          : part;
      if (body.trim().length > 0) blocks.push({ kind: "code", content: body.replace(/\n$/, "") });
      return;
    }
    if (part.trim().length > 0) blocks.push({ kind: "text", content: part.trim() });
  });

  return blocks;
}

/** Paths named in a message, so a user message can show what it referred to. */
export function referencedFiles(content: string): string[] {
  const found = content.match(/[\w.-]+\/[\w./-]+\.[a-zA-Z]{1,5}/g) ?? [];
  return [...new Set(found)].slice(0, 6);
}

/* --- one honest Manager source --- */

export interface ManagerSource {
  /** The single active source, in the user's words. */
  label: string;
  /** What using it costs, matching the label and never contradicting it. */
  usageNote: string;
  /** True when a CLI session is what plans. */
  usesCli: boolean;
  /** Shown whenever a CLI is involved. Never shown for the local planner. */
  apiKeyNote: string | null;
  /** Set when the user has to do something in a terminal. */
  attention: string | null;
}

/**
 * Exactly one active Manager, described once.
 *
 * The bug this exists to prevent is showing "FlagForge AI's own planner" and
 * "uses your Claude allowance" on the same screen. Which source is active is
 * decided here, and every line returned agrees with it.
 */
export function managerSource(
  view: ConversationView,
  displayName: (runtimeId: string) => string,
): ManagerSource {
  const session = view.brain?.session ?? null;
  const runtimeId = session?.runtimeId ?? view.options.choice.runtimeId ?? null;

  if (runtimeId === null) {
    return {
      label: "FlagForge AI's own planner",
      usageNote:
        "Runs on this machine. No CLI session is started and none of your account allowance is used.",
      usesCli: false,
      apiKeyNote: null,
      attention: null,
    };
  }

  const needsSignIn =
    session?.status === "authenticationRequired" ||
    (session === null && view.options.choice.authenticationMayBeRequired);

  return {
    label: displayName(runtimeId),
    usageNote: view.options.usageNotice,
    usesCli: true,
    apiKeyNote: view.options.apiKeyNotice,
    attention: needsSignIn
      ? `${displayName(runtimeId)} requires attention. Open the Manager terminal and sign in there — FlagForge AI never signs in for you and never reads your credentials.`
      : null,
  };
}

/**
 * The Manager's model, described as honestly as FlagForge AI can.
 *
 * Never "launched": Claude Code takes an alias for "the latest model" and does
 * not report which model that resolved to, so the recommendation and the alias
 * that was sent are two different facts and stay two different facts.
 */
export function managerModelLine(model: ModelConfirmation): string {
  if (model.confirmedModelId !== null) return `${model.confirmedModelId} · confirmed`;
  if (model.requestedModelId !== null) {
    return `${model.recommendedLabel} · requested, not confirmed`;
  }
  return `${model.recommendedLabel} · recommended`;
}

/**
 * The compact line under the composer: what is planning, the autonomy mode, and
 * the agent ceiling.
 *
 * Takes a label rather than a model, because when FlagForge AI's own planner is
 * active there is no model — and naming one there is exactly the contradiction
 * this screen must not show.
 */
export function settingsSummary(
  conversation: ManagerConversation,
  sourceLabel: string,
): string {
  const agents =
    conversation.maximumAgents === null
      ? "Team size chosen per request"
      : `Up to ${conversation.maximumAgents} agent${
          conversation.maximumAgents === 1 ? "" : "s"
        }`;
  return [sourceLabel, AUTONOMY_LABELS[conversation.autonomyMode], agents].join(
    " · ",
  );
}

/**
 * What to put in the compact summary and the header chip: the model when a CLI
 * is planning, and the planner's own name when it is not.
 */
export function plannerLabel(
  source: ManagerSource,
  model: ModelConfirmation,
): string {
  return source.usesCli ? managerModelLine(model) : source.label;
}

export const INTELLIGENCE_ORDER: ReadonlyArray<ManagerIntelligence> = [
  "automatic",
  "claudeCode",
  "codexCli",
  "deterministicOnly",
];

/* --- the inline proposal --- */

export interface ProposalAgentRow {
  task: ManagerTask;
  roleLabel: string;
  runtimeLabel: string;
  modelLabel: string;
  effortLabel: string | null;
  dependsOn: string[];
  terminalLabel: string;
}

export interface ProposalCard {
  requestId: string;
  agentCount: number;
  agents: ProposalAgentRow[];
  /** Why this many, in the Manager's own recorded words. */
  reasons: string[];
  unusedTerminals: number;
  sharedFolderNotes: string[];
  requiresAcknowledgement: boolean;
  /** What starting this will consume, counted rather than estimated. */
  usageNote: string;
  verificationPlan: string[];
  /** "This plan will:" — terminal creation is never hidden. */
  willDo: string[];
  /** Set when the plan does not fit. Nothing partial is started. */
  capacityProblem: string | null;
}

/**
 * The inline plan card, built from the saved graph and the messages the Manager
 * already wrote. Nothing here is invented: an empty reason list stays empty.
 */
export function proposalCard(
  view: ConversationView,
  displayName: (runtimeId: string) => string,
  terminalName: (terminalId: string | null) => string,
): ProposalCard | null {
  const graph = view.state.graph;
  const request = view.state.request;
  if (graph === null || request === null) return null;
  if (request.status !== "proposed") return null;

  const agents: ProposalAgentRow[] = orderedTasks(graph).map((task) => ({
    task,
    roleLabel: ROLE_LABELS[task.role],
    runtimeLabel: displayName(task.routing.selectedRuntimeId),
    // A worker's model is a recommendation until Rust confirms a launch.
    modelLabel:
      task.model.confirmedModelId !== null
        ? `${task.model.confirmedModelId} · requested`
        : task.model.recommendedModelId === null
          ? `${task.model.selectedModelTier} tier · CLI default`
          : `${task.model.recommendedModelId} · recommended`,
    effortLabel:
      task.model.selectedReasoningLevel === null
        ? null
        : `${task.model.selectedReasoningLevel} effort`,
    dependsOn: task.dependencies
      .map((id) => graph.tasks.find((entry) => entry.id === id)?.title)
      .filter((title): title is string => title !== undefined),
    terminalLabel: terminalName(task.assignedTerminalConfigurationId),
  }));

  const reasons = view.messages
    .filter(
      (message) =>
        message.requestId === request.id &&
        (message.messageType === "managerSummary" ||
          message.messageType === "proposalRevision"),
    )
    .flatMap((message) =>
      message.content
        .split("\n")
        .filter((line) => line.startsWith("· "))
        .map((line) => line.slice(2)),
    );

  return {
    requestId: request.id,
    agentCount: graph.tasks.length,
    agents,
    reasons: [...new Set(reasons)],
    unusedTerminals: Math.max(
      0,
      view.state.capacity.totalTerminals - graph.tasks.length,
    ),
    sharedFolderNotes: graph.sharedFolderNotes,
    requiresAcknowledgement: graph.requiresSharedFolderAcknowledgement,
    usageNote: view.options.usageNotice,
    willDo: allocationSummary(view.allocation, displayName),
    capacityProblem: view.allocation?.capacityProblem ?? null,
    verificationPlan: [
      ...new Set(graph.tasks.flatMap((task) => task.proofRequirements)),
    ].slice(0, 6),
  };
}

/* --- agent activity --- */

/**
 * Every state FlagForge AI can honestly report.
 *
 * `completed` is only ever reached by a person confirming the acceptance
 * criteria; a session that exited is `awaitingVerification`, which is the whole
 * point of having both words.
 */
export type AgentActivityState =
  | "planning"
  | "awaitingApproval"
  | "waitingForDependency"
  | "waitingForTerminal"
  | "starting"
  | "waitingForCli"
  | "promptDispatched"
  | "running"
  | "needsAttention"
  | "awaitingPermission"
  | "ended"
  | "failed"
  | "verifying"
  | "awaitingVerification"
  | "verificationFailed"
  | "completed";

export const ACTIVITY_LABELS: Record<AgentActivityState, string> = {
  planning: "Planning",
  awaitingApproval: "Waiting for your approval",
  waitingForDependency: "Waiting on another agent",
  waitingForTerminal: "Not started",
  starting: "Starting",
  waitingForCli: "Waiting for the CLI",
  promptDispatched: "Assignment sent",
  running: "Running",
  needsAttention: "Needs you",
  awaitingPermission: "Waiting on a permission prompt",
  ended: "Session ended",
  failed: "Failed",
  verifying: "Verifying",
  awaitingVerification: "Ended — not yet verified",
  verificationFailed: "Verification failed",
  completed: "Verified complete",
};

/* --- verification --- */

export const VERIFICATION_LABELS: Record<VerificationStatus, string> = {
  pending: "Queued",
  running: "Running",
  passed: "Passed",
  failed: "Failed",
  blocked: "Could not be run",
  requiresUserCheck: "Needs you to look",
  notAvailable: "No way to check it here",
};

export const VERDICT_LABELS: Record<CompletionVerdict, string> = {
  notStarted: "Implementation finished. Verification pending.",
  verificationRunning: "Implementation finished. Running verification.",
  completed: "Task completed and verified.",
  verificationFailed: "Implementation finished, but verification failed.",
  awaitingUserConfirmation:
    "Implementation finished and the automatic checks passed. One check needs you.",
  unverified: "Agent ended before the assignment was verified.",
};

/**
 * The verdict for one assignment, from its checks alone.
 *
 * Mirrors the same rule Rust applies, deliberately: the agent's own completion
 * report is not an input. A claim of success is not success, so it cannot reach
 * "completed" from here any more than it can from there.
 */
export function assignmentVerdict(
  results: VerificationResult[] | undefined,
): CompletionVerdict {
  if (results === undefined || results.length === 0) return "notStarted";
  if (results.some((result) => result.status === "failed")) {
    return "verificationFailed";
  }
  if (
    results.some(
      (result) => result.status === "pending" || result.status === "running",
    )
  ) {
    return "verificationRunning";
  }
  if (results.some((result) => result.status === "requiresUserCheck")) {
    return "awaitingUserConfirmation";
  }
  if (
    results.some(
      (result) =>
        result.status === "notAvailable" || result.status === "blocked",
    )
  ) {
    return "unverified";
  }
  return "completed";
}

/** One line per check, for the activity panel. Never a summary of a claim. */
export function verificationLines(
  results: VerificationResult[] | undefined,
): string[] {
  return (results ?? []).map(
    (result) =>
      `${result.command} — ${VERIFICATION_LABELS[result.status]}${
        result.source === "user" ? " (you)" : ""
      }`,
  );
}

/**
 * The checks that are waiting on a person, and only those.
 *
 * A criterion FlagForge AI ran is never offered for confirmation: its result is
 * the command's to report. Offering one would let a green button overrule a
 * failing build.
 */
export function awaitingConfirmation(
  results: VerificationResult[] | undefined,
): VerificationResult[] {
  return (results ?? []).filter(
    (result) => result.status === "requiresUserCheck",
  );
}

/** What a person already decided, newest last. The confirmation history. */
export function confirmationHistory(
  results: VerificationResult[] | undefined,
): VerificationResult[] {
  return (results ?? [])
    .filter((result) => result.source === "user")
    .sort((left, right) => (left.finishedAt ?? 0) - (right.finishedAt ?? 0));
}

export interface ActivityRow {
  id: string;
  /** "Manager Brain" or the assignment's role. */
  title: string;
  roleLabel: string;
  task: string;
  runtimeId: string | null;
  runtimeLabel: string;
  modelLabel: string;
  state: AgentActivityState;
  /** One sentence of why it is in that state. Never a percentage. */
  detail: string;
  terminalConfigurationId: string | null;
  taskId: string | null;
  canStop: boolean;
  /** Whether this terminal was created for the assignment, or reused. */
  allocationNote: string | null;
  /** How far the prompt itself got, when there is one. */
  submitLabel: string | null;
  canRetry: boolean;
  /** The visible terminal this agent runs in, by name. */
  terminalLabel: string;
  /** Which version of the assignment this agent was sent. */
  promptVersion: number;
  /** What the agent claimed, marked as a claim. Null when it claimed nothing. */
  reportLabel: string | null;
  /** One line per check FlagForge AI really ran. */
  verificationLines: string[];
  /** The verdict from those checks, in the Manager's own words. */
  verificationLabel: string;
  /** The exact prompt this agent was sent. Worker instructions are never hidden. */
  prompt: string | null;
  /** Criteria only a person can judge, still waiting on one. */
  awaitingConfirmation: VerificationResult[];
  /** What a person already decided about this assignment. */
  confirmationHistory: VerificationResult[];
}

function workerState(
  task: ManagerTask,
  dispatch: PromptDispatchStatus,
  approved: boolean,
  autonomy: AutonomyMode,
  verdict: CompletionVerdict,
): AgentActivityState {
  if (!approved) return "awaitingApproval";
  if (task.status === "completed") return "completed";
  if (task.status === "failed") return "failed";
  if (task.status === "blocked") return "needsAttention";
  // A process that exited proved nothing. What happens to it next is decided
  // by the checks, not by the exit.
  if (task.status === "ended") {
    switch (verdict) {
      case "verificationRunning":
        return "verifying";
      case "verificationFailed":
        return "verificationFailed";
      case "completed":
        return "completed";
      default:
        return "awaitingVerification";
    }
  }
  if (task.status === "cancelled") return "ended";

  switch (dispatch) {
    case "waitingForDependency":
      return "waitingForDependency";
    case "waitingForTerminal":
      return "waitingForTerminal";
    case "startingSession":
      return "waitingForCli";
    // Its own state: this one does not resolve itself, and calling it
    // "starting" would tell the user to keep waiting for something that will
    // never happen until they open that terminal.
    case "waitingForUser":
      return "awaitingPermission";
    case "readyToDispatch":
      // In manual mode nothing goes without the user pressing send.
      return autonomy === "manual" ? "needsAttention" : "starting";
    case "dispatched":
      return task.status === "running" ? "running" : "promptDispatched";
    case "failed":
      return "failed";
    case "cancelled":
      return "ended";
  }
}

function brainState(session: ManagerBrainSession): AgentActivityState {
  switch (session.status) {
    case "planned":
    case "starting":
      return "starting";
    case "waitingForCli":
      return "waitingForCli";
    case "ready":
    case "analyzing":
    case "awaitingProposal":
      return "planning";
    case "proposalReceived":
      return "awaitingApproval";
    case "authenticationRequired":
    case "needsUserInput":
    case "usageLimitReached":
      return "needsAttention";
    case "invalidProposal":
    case "failed":
      return "failed";
    case "ended":
    case "cancelled":
      return "ended";
  }
}

/**
 * Every row of the Agent activity panel: the Manager itself, then the workers.
 *
 * Derived entirely from what Rust reported. Nothing here estimates progress,
 * and nothing turns a quiet session into a finished one.
 */
export function activityRows(
  view: ConversationView,
  displayName: (runtimeId: string) => string,
  model: ModelConfirmation,
  terminalName: (terminalId: string | null) => string = () => "No terminal",
): ActivityRow[] {
  const rows: ActivityRow[] = [];
  const session = view.brain?.session ?? null;

  if (session !== null) {
    const state = brainState(session);
    rows.push({
      id: session.id,
      title: "Manager Brain",
      roleLabel: "Manager",
      task: view.conversation.currentGoal || "Planning the team",
      runtimeId: session.runtimeId,
      runtimeLabel: displayName(session.runtimeId),
      modelLabel: managerModelLine(model),
      state,
      detail:
        session.failureSummary ??
        (state === "planning"
          ? "Reading the request and the bounded project context."
          : ACTIVITY_LABELS[state]),
      // The Manager never occupies one of the workspace's panes.
      terminalConfigurationId: null,
      taskId: null,
      canStop: state !== "ended" && state !== "failed",
      allocationNote: null,
      submitLabel: null,
      canRetry: state === "failed",
      // The Manager never occupies one of the workspace's panes, so it has no
      // terminal name and nothing here pretends otherwise.
      terminalLabel: "Manager session",
      promptVersion: 0,
      reportLabel: null,
      verificationLines: [],
      verificationLabel: "",
      // The Manager's own assignment rides on its command line, so there is no
      // prompt here to show.
      prompt: null,
      awaitingConfirmation: [],
      confirmationHistory: [],
    });
  }

  const graph = view.state.graph;
  const request = view.state.request;
  if (graph === null || request === null) return rows;

  const approved =
    request.status !== "draft" &&
    request.status !== "analyzing" &&
    request.status !== "proposed";

  for (const task of orderedTasks(graph)) {
    const dispatch = view.state.dispatchStatus[task.id] ?? "waitingForTerminal";
    const results = view.state.verifications?.[task.id];
    const verdict = assignmentVerdict(results);
    const report = view.state.reports?.[task.id];
    const state = workerState(
      task,
      dispatch,
      approved,
      view.conversation.autonomyMode,
      verdict,
    );
    rows.push({
      id: task.id,
      title: task.title,
      roleLabel: ROLE_LABELS[task.role],
      task: task.objective,
      runtimeId: task.routing.selectedRuntimeId,
      runtimeLabel: displayName(task.routing.selectedRuntimeId),
      modelLabel:
        task.model.confirmedModelId === null
          ? `${task.model.recommendedModelId ?? task.model.selectedModelTier} · recommended`
          : `${task.model.confirmedModelId} · requested`,
      state,
      detail:
        view.state.blockedReasons[task.id] ??
        (state === "awaitingVerification"
          ? "The session ended. FlagForge AI does not treat that as proof the work is done."
          : ACTIVITY_LABELS[state]),
      terminalConfigurationId: task.assignedTerminalConfigurationId,
      taskId: task.id,
      canStop: state === "running" || state === "promptDispatched",
      allocationNote: allocationNote(view.allocation, task.id),
      submitLabel: (() => {
        const sent = view.state.dispatches
          .filter((entry) => entry.managerTaskId === task.id)
          .sort((left, right) => left.createdAt - right.createdAt);
        const newest = sent.length === 0 ? null : sent[sent.length - 1];
        return newest === null ? null : SUBMIT_LABELS[newest.submitStatus];
      })(),
      canRetry:
        state === "failed" ||
        state === "verificationFailed" ||
        state === "waitingForTerminal" ||
        (approved && state === "needsAttention"),
      terminalLabel: terminalName(task.assignedTerminalConfigurationId),
      promptVersion: task.promptVersion,
      // Marked as a claim in the words themselves, because that is what it is.
      reportLabel:
        report === undefined || report.status === "notProvided"
          ? null
          : report.status === "malformed"
            ? "The agent's closing report could not be read."
            : `The agent claims ${report.filesChanged.length} file(s) changed and ${report.commandsRun.length} command(s) run. Unverified.`,
      verificationLines: verificationLines(results),
      verificationLabel: VERDICT_LABELS[verdict],
      prompt: task.generatedPrompt,
      awaitingConfirmation: awaitingConfirmation(results),
      confirmationHistory: confirmationHistory(results),
    });
  }

  return rows;
}

/* --- polling --- */

/**
 * Whether the screen should keep asking Rust what changed.
 *
 * Quiet is never read as finished: polling stops when there is genuinely
 * nothing in flight, not when output stops arriving.
 */
export function shouldPoll(view: ConversationView): boolean {
  if (view.working) return true;
  // ProofSwarm approval is persisted; dedicated launch polling starts later.
  if (view.swarmProposal?.status === "approved") return false;
  // A check that is still running is work in flight, whatever the request
  // status says — its result is what decides whether anything is complete.
  const checking = Object.values(view.state.verifications ?? {}).some((results) =>
    results.some(
      (result) => result.status === "pending" || result.status === "running",
    ),
  );
  if (checking) return true;
  const status = view.state.request?.status;
  return status === "approved" || status === "dispatching" || status === "running";
}

/** Whether the plan on screen is waiting for a decision. */
export function awaitingApproval(view: ConversationView): boolean {
  return view.state.request?.status === "proposed" && view.state.graph !== null;
}

/**
 * The header line. Says what is true right now and nothing more.
 */
export function conversationHeadline(view: ConversationView): string {
  // An open question outranks every other status: it is what is really
  // happening, and "ready for your approval" would be untrue while one is open.
  if (openQuestions(view).some((question) => question.blocking)) {
    return "I need one detail before planning";
  }
  switch (view.conversation.status) {
    case "planning":
      return "Working out the team";
    case "awaitingApproval":
      return "Plan ready for your approval";
    case "approved":
      return "Proposal approved · prepare workspaces";
    case "running":
      return "Running the approved plan";
    case "needsUser":
      return "Waiting for you";
    case "cancelled":
      return "Stopped";
    case "idle":
      return view.messages.length === 0 ? "New conversation" : "Ready";
  }
}

/**
 * How the timeline follows a new message.
 *
 * Every animation on this screen is already neutralised by the stylesheet's
 * reduced-motion rule, but a scroll is script-driven and would slip past it —
 * so it is decided here, and tested.
 */
export function scrollBehavior(reduceMotion: boolean): "auto" | "smooth" {
  return reduceMotion ? "auto" : "smooth";
}

/** Messages in the order they were said, oldest first. */
export function timeline(
  messages: ManagerConversationMessage[],
): ManagerConversationMessage[] {
  return [...messages].sort((left, right) => left.createdAt - right.createdAt);
}

/**
 * Constraints the user has stated and not withdrawn, for the header chip.
 * Shown rather than applied silently.
 */
export function activeConstraints(view: ConversationView): string[] {
  return [
    ...new Set([
      ...view.conversation.activeConstraints,
      ...view.conversation.summary.activeConstraints,
    ]),
  ];
}

/** Whether anything in the brain view is blocked on a person. */
export function needsUserAction(brain: ManagerBrainView | null): boolean {
  const session = brain?.session ?? null;
  if (session === null) return false;
  return (
    session.status === "authenticationRequired" ||
    session.status === "needsUserInput" ||
    session.status === "usageLimitReached"
  );
}

/** Idle terminals, counted from the plan rather than assumed. */
export function idleTerminals(state: ManagerState): number {
  const used = state.graph?.tasks.length ?? 0;
  return Math.max(0, state.capacity.totalTerminals - used);
}

/* --- clarification questions --- */

/**
 * What one question card is showing, and whether it can be submitted.
 *
 * Pure so the rules can be tested: a single-choice question takes one answer, a
 * multiple-choice one takes several, and a blocking question with nothing
 * chosen cannot be sent — which is what keeps a destructive plan unapprovable
 * until a person has actually chosen.
 */
export interface QuestionDraft {
  selected: string[];
  custom: string;
}

export function emptyDraft(): QuestionDraft {
  return { selected: [], custom: "" };
}

/** Applies a click to a draft, honouring the question's own arity. */
export function toggleOption(
  question: ClarificationQuestion,
  draft: QuestionDraft,
  optionId: string,
): QuestionDraft {
  if (!question.options.some((option) => option.id === optionId)) return draft;
  if (question.type === "multipleChoice") {
    return {
      ...draft,
      selected: draft.selected.includes(optionId)
        ? draft.selected.filter((id) => id !== optionId)
        : [...draft.selected, optionId],
    };
  }
  // Single choice and yes/no: picking again clears it rather than trapping the
  // user in their first click.
  return {
    ...draft,
    selected: draft.selected[0] === optionId ? [] : [optionId],
  };
}

export function canSubmitAnswer(
  question: ClarificationQuestion,
  draft: QuestionDraft,
): boolean {
  if (question.answeredAt !== null) return false;
  if (draft.selected.length > 0) return true;
  return question.allowCustomAnswer && draft.custom.trim().length > 0;
}

/** Only a question the Manager said was optional may be skipped. */
export function canSkip(question: ClarificationQuestion): boolean {
  return !question.blocking && question.answeredAt === null;
}

/**
 * Keyboard movement between options.
 *
 * Arrow keys move, Enter picks. Returns the next index, or null when the key
 * is not one this card handles.
 */
export function optionKeyMove(
  key: string,
  current: number,
  count: number,
): number | null {
  if (count === 0) return null;
  switch (key) {
    case "ArrowDown":
    case "ArrowRight":
      return (current + 1) % count;
    case "ArrowUp":
    case "ArrowLeft":
      return (current - 1 + count) % count;
    case "Home":
      return 0;
    case "End":
      return count - 1;
    default:
      return null;
  }
}

/** The questions still open on the live request, oldest first. */
export function openQuestions(view: ConversationView): ClarificationQuestion[] {
  return view.clarifications
    .filter((question) => question.answeredAt === null)
    .sort((left, right) => left.createdAt - right.createdAt);
}

/**
 * Why the plan cannot be approved yet, or null when it can.
 *
 * Checked in Rust too. This only decides whether the button is offered.
 */
export function clarificationBlocker(view: ConversationView): string | null {
  const blocking = openQuestions(view).filter((question) => question.blocking);
  if (blocking.length === 0) return null;
  return blocking.length === 1
    ? "Answer the Manager's question first — it changes what would be built."
    : `Answer the Manager's ${blocking.length} questions first — they change what would be built.`;
}

/** What the Manager is doing, in the words the header shows. */
export const MANAGER_STATES = [
  "Understanding your request",
  "Inspecting project context",
  "Refining the assignment",
  "Building the team proposal",
] as const;

/**
 * The line shown while the Manager works. Cycles through named stages rather
 * than counting a percentage nobody can know.
 */
export function workingLine(view: ConversationView, tick: number): string {
  if (openQuestions(view).some((question) => question.blocking)) {
    return "I need one detail before planning";
  }
  return MANAGER_STATES[tick % MANAGER_STATES.length];
}


/* --- terminal allocation --- */

/**
 * "This plan will…", from Rust's own allocation decision.
 *
 * Terminal creation is spelled out rather than discovered afterwards: a plan
 * that quietly adds four panes to somebody's workspace is a plan they did not
 * really approve.
 */
export function allocationSummary(
  plan: AllocationPlan | null,
  displayName: (runtimeId: string) => string,
): string[] {
  // `== null` rather than `=== null`: this reads a payload, and a field that is
  // absent is the same "nothing to report" as one that is null.
  if (plan == null) return [];
  const starting = plan.reused + plan.created;
  const lines = [`start ${starting} agent${starting === 1 ? "" : "s"}`];
  if (plan.reused > 0) {
    lines.push(
      `reuse ${plan.reused} existing terminal${plan.reused === 1 ? "" : "s"}`,
    );
  }
  if (plan.created > 0) {
    lines.push(
      `create ${plan.created} new terminal${plan.created === 1 ? "" : "s"}`,
    );
  }
  for (const [runtimeId, count] of plan.byRuntime) {
    lines.push(
      `start ${count} ${displayName(runtimeId)} session${count === 1 ? "" : "s"}`,
    );
  }
  lines.push("use your signed-in CLI allowances");
  if (plan.leftAlone > 0) {
    lines.push(
      `leave ${plan.leftAlone} existing terminal${
        plan.leftAlone === 1 ? "" : "s"
      } unchanged`,
    );
  }
  return lines;
}

/**
 * What the prompt itself is doing, for the activity row.
 *
 * "Sent" and "confirmed" stay separate words for separate facts: FlagForge AI
 * knows it wrote the bytes, and only sometimes has evidence the CLI took them.
 */
export const SUBMIT_LABELS: Record<SubmitStatus, string> = {
  notStarted: "Not started",
  waitingForTerminal: "Waiting for a terminal",
  waitingForCli: "Waiting for the CLI",
  writingPrompt: "Writing the assignment",
  promptWritten: "Assignment written",
  submitting: "Submitting",
  submissionSent: "Assignment submitted",
  submissionConfirmed: "Assignment accepted",
  failed: "Submission failed",
  cancelled: "Cancelled",
};

/** How a terminal came to belong to an assignment, in one phrase. */
export function allocationNote(
  plan: AllocationPlan | null,
  assignmentId: string,
): string | null {
  const decision = plan?.decisions?.find(
    (entry) => entry.assignmentId === assignmentId,
  );
  if (decision === undefined) return null;
  switch (decision.allocationType) {
    case "reusedExisting":
      return decision.reuseReason;
    case "createdNew":
      return decision.creationReason;
    case "waitingForCapacity":
    case "blocked":
    case "failed":
      return decision.warnings[0] ?? null;
  }
}
