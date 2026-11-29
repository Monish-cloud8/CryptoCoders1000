import type {
  AgentMessage,
  SwarmAgentRecord,
  SwarmDashboard,
  SwarmRunStatus,
  SwarmTaskRecord,
  SwarmVerificationCriterion,
  WorkspaceConfiguration,
} from "../types";

export function launchBlocker(view: SwarmDashboard): string | null {
  const proposal = view.proposal;
  if (proposal === null || proposal.status !== "approved") return "Approve the current proposal first.";
  if (view.run !== null) return "That exact swarm already exists.";
  const writable = proposal.graph.tasks.filter((task) =>
    ["frontendBuilder", "backendBuilder", "generalBuilder", "integrationAgent"].includes(task.role),
  );
  const prepared = new Set(
    view.worktrees
      .filter((record) => record.proposalId === proposal.id && record.state === "active")
      .map((record) => record.taskId),
  );
  return writable.every((task) => prepared.has(task.id))
    ? null
    : "Prepare every writable assignment first.";
}

/**
 * Whether an agent still has a pane a message could ever reach.
 *
 * This is the same positive list as Rust's `swarm::can_receive`: startup and
 * human-gated panes can recover, while verification and terminal states cannot.
 */
export function agentCanReceive(agent: SwarmAgentRecord): boolean {
  return [
    "queued",
    "launching",
    "needs_login",
    "needs_trust",
    "needs_permission",
    "ready",
    "working",
  ].includes(agent.status);
}

/** `generalBuilder` reads as `General Builder`. */
export function displayRole(role: string): string {
  return role.replace(/([A-Z])/g, " $1").replace(/^./, (value) => value.toUpperCase());
}

/**
 * How one agent is named wherever the operator has to tell two apart.
 *
 * Role alone collides — two General Builders are one dropdown entry and one
 * feed label — and an id that resolves to nothing used to be camel-split and
 * rendered raw as "Agt_unknown". A departed agent is named as departed.
 */
export function agentLabel(agents: SwarmAgentRecord[], id: string): string {
  const agent = agents.find((entry) => entry.id === id);
  if (agent === undefined) return "an agent that has left";
  const sameRole = agents.filter((entry) => entry.role === agent.role);
  const label = displayRole(agent.role);
  return sameRole.length > 1 ? `${label} ${sameRole.indexOf(agent) + 1}` : label;
}

export function agentNeedsUser(agent: SwarmAgentRecord): boolean {
  return ["needs_login", "needs_trust", "needs_permission"].includes(agent.status);
}

export function taskVerified(
  task: SwarmTaskRecord,
  criteria: SwarmVerificationCriterion[],
): boolean {
  const required = criteria.filter((criterion) => criterion.taskId === task.id && criterion.required);
  return task.status === "verified"
    && required.length > 0
    && required.every((criterion) => criterion.status === "passed");
}

export function orderedMessages(messages: AgentMessage[]): AgentMessage[] {
  return [...messages].sort((left, right) => left.createdAt - right.createdAt || left.id.localeCompare(right.id));
}

export function shouldAdvanceSwarm(view: SwarmDashboard): boolean {
  return view.run !== null && !["closed", "cancelled"].includes(view.run.status);
}

/**
 * What one agent's new status is worth telling the operator about.
 *
 * `verified` is the only success: FlagForge AI checked the work. `exited` means
 * the process is gone — it may have finished, it may have given up mid-task,
 * and nothing here knows which. `stopped` is the operator's own doing and is
 * not a failure; collapsing it into one is how pressing Stop produced a red
 * "needs recovery" alert for something the operator had just asked for.
 */
export type AgentAttentionKind = "completed" | "ended" | "stopped" | "failed" | "attention";

export function attentionKind(agent: SwarmAgentRecord): AgentAttentionKind | null {
  if (agent.status === "verified") return "completed";
  if (agent.status === "exited") return "ended";
  if (agent.status === "stopped") return "stopped";
  if (["failed", "wedged"].includes(agent.status)) return "failed";
  if (agentNeedsUser(agent)) return "attention";
  return null;
}

/**
 * Which swarms the application shell has to keep advancing itself.
 *
 * Advancing is operational work — it dispatches preambles, delivers queued
 * messages, parses output and reconciles exits — so a swarm nobody is looking
 * at still needs a heartbeat. The routed workspace runs its own loop with its
 * own retry UI, so it is excluded here; that exclusion is what keeps exactly
 * one owner per swarm and stops the same poll being applied twice.
 *
 * Sorted so the identity of the set, not the order a list happens to arrive
 * in, is what restarts the heartbeat.
 */
export function backgroundSwarmIds(
  configurations: readonly WorkspaceConfiguration[],
  foregroundId: string | null,
): string[] {
  return configurations
    .filter((entry) => entry.productMode === "proofswarm" && entry.id !== foregroundId)
    .map((entry) => entry.id)
    .sort();
}

/**
 * Whether a run still owns its workspace.
 *
 * A ProofSwarm workspace is not one-shot. Rust refuses a *second* squad only
 * while the current run has not closed (`launch_squad_blocking`), and it closes
 * a run once every pane has ended — but the renderer showed the wizard on
 * "there is no run at all", which is true exactly once, before the first
 * launch. Every workspace therefore became permanently dead the moment its
 * squad finished, and the only way to run another was to create a whole new
 * workspace and leave the old one in the sidebar for ever.
 */
export function runHoldsWorkspace(
  run: { status: SwarmRunStatus } | null | undefined,
): boolean {
  if (run === null || run === undefined) return false;
  return run.status !== "closed" && run.status !== "cancelled";
}
