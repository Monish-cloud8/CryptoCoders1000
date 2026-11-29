/**
 * Where the squad is drawn, and what the drawing is allowed to claim.
 *
 * The graph is the first thing a new ProofSwarm workspace opens on, so it is
 * the picture an operator forms of their own swarm before they have read a
 * single message. Everything it says has to be true: a line means those two
 * agents really have spoken, a pulse means they spoke just now, and a node's
 * state is the recorded status rather than a guess from how long it has been
 * quiet.
 *
 * Pure and dependency-free (types only) so `node --test` can hold it to that
 * without a DOM.
 */

import type { SwarmAgentRecord, SwarmAgentStatus, AgentMessage } from "../types";

/** The five role marks the graph draws, plus a fallback for a legacy record. */
export type NodeRole = "coordinator" | "builder" | "scout" | "reviewer" | "agent";

const ROLE_OF: Record<string, NodeRole> = {
  coordinator: "coordinator",
  planner: "coordinator",
  researcher: "scout",
  scout: "scout",
  frontendBuilder: "builder",
  backendBuilder: "builder",
  generalBuilder: "builder",
  integrationAgent: "builder",
  tester: "reviewer",
  reviewer: "reviewer",
  securityReviewer: "reviewer",
};

export function nodeRole(agent: SwarmAgentRecord): NodeRole {
  return ROLE_OF[agent.role] ?? "agent";
}

/**
 * What the status dot means, in the words an operator uses.
 *
 * `blocked` is kept separate from `stopped` because they need opposite things
 * from a person: one is a pane waiting to be clicked, the other is a pane that
 * is not coming back.
 */
export type NodeState =
  | "starting"
  | "idle"
  | "working"
  | "blocked"
  | "done"
  | "stopped"
  | "failed";

const STATES: Record<SwarmAgentStatus, NodeState> = {
  queued: "starting",
  launching: "starting",
  needs_login: "blocked",
  needs_trust: "blocked",
  needs_permission: "blocked",
  ready: "idle",
  working: "working",
  awaiting_verification: "working",
  verified: "done",
  // A process exiting is not proof that its assignment succeeded. Only the
  // verified state earns the green completion treatment.
  exited: "stopped",
  wedged: "failed",
  failed: "failed",
  stopped: "stopped",
};

export function nodeState(status: SwarmAgentStatus): NodeState {
  return STATES[status] ?? "idle";
}

export interface GraphNode {
  agent: SwarmAgentRecord;
  handle: string;
  role: NodeRole;
  state: NodeState;
}

/**
 * Every agent as a node, in roster order.
 *
 * Roster order is the order handles were assigned, so `builder-1` is always
 * drawn before `builder-2` and reopening a workspace shows the same board
 * rather than a reshuffled one.
 *
 * Position is not stored: the cards are laid out by the browser and measured,
 * so a wrapped row and a resized window move the wires with them rather than
 * against them.
 */
export function graphNodes(agents: SwarmAgentRecord[]): GraphNode[] {
  return agents.map((agent) => ({
    agent,
    handle: agent.handle.length > 0 ? agent.handle : agent.id,
    role: nodeRole(agent),
    state: nodeState(agent.status),
  }));
}

/** One drawn row: a role, and everyone holding it. */
export interface GraphTier {
  role: NodeRole;
  nodes: GraphNode[];
}

/**
 * Top to bottom, work flows down: the coordinator briefs the builders, the
 * reviewers judge what they built, and the scouts answer whatever that raised.
 * A role nobody holds draws no row at all, so a squad of two is two rows.
 */
const TIER_ORDER: NodeRole[] = ["coordinator", "builder", "reviewer", "scout", "agent"];

export function graphTiers(agents: SwarmAgentRecord[]): GraphTier[] {
  const nodes = graphNodes(agents);
  return TIER_ORDER
    .map((role) => ({ role, nodes: nodes.filter((node) => node.role === role) }))
    .filter((tier) => tier.nodes.length > 0);
}

export interface Point {
  x: number;
  y: number;
}

/** Pixels of vertical pull on a curve between two cards that nearly touch. */
const MIN_LIFT = 36;

/**
 * The curve between two cards, in the field's own pixel space.
 *
 * Both control points are pulled straight down from the ends by half the
 * vertical gap, so every wire leaves and arrives square to a card edge and the
 * bundle braids through the middle instead of running as a straight ruled line
 * to each child. `MIN_LIFT` keeps that bow when two rows are close enough that
 * half the gap would be nothing.
 */
export function buildBezierPath(from: Point, to: Point): string {
  const lift = Math.max(MIN_LIFT, Math.abs(to.y - from.y) * 0.5);
  const round = (value: number) => Math.round(value * 10) / 10;
  return [
    `M${round(from.x)},${round(from.y)}`,
    `C${round(from.x)},${round(from.y + lift)}`,
    `${round(to.x)},${round(to.y - lift)}`,
    `${round(to.x)},${round(to.y)}`,
  ].join(" ");
}

/** One drawn connection. Ids, so the caller looks up its own positions. */
export interface GraphEdge {
  fromId: string;
  toId: string;
  /** These two exchanged a message inside the pulse window. */
  active: boolean;
}

/** How long a message keeps its line lit. Long enough to notice, short enough
 *  that a lit line still means "just now" rather than "at some point". */
export const PULSE_MS = 8_000;

/** Unordered, so one key covers a reply as well as the message it answers. */
function pairKey(a: string, b: string): string {
  // JSON is explicit and reversible, unlike the raw NUL separator that made
  // this source file binary to editors and search tools.
  return JSON.stringify(a < b ? [a, b] : [b, a]);
}

/**
 * Every line the graph draws.
 *
 * The spokes are structural — every coordinator is wired to everyone it can
 * brief, because that is the shape of the squad whether or not it has spoken
 * yet. Every coordinator, not the first one: a squad with two leads drew the
 * second as an island hanging off the top of the board, which said the swarm
 * was misassembled when it was not. A pair that has messaged each other
 * directly gets its own line as well, so a builder asking the scout something
 * is visible as the exchange it is rather than being reattributed to a lead.
 *
 * `now` is passed in rather than read, so the pulse is testable and one render
 * measures every edge against the same instant.
 */
export function graphEdges(
  nodes: GraphNode[],
  messages: AgentMessage[],
  now: number,
): GraphEdge[] {
  const known = new Set(nodes.map((node) => node.agent.id));
  const lit = new Set<string>();
  const spoken = new Map<
    string,
    { fromId: string; toId: string; createdAt: number }
  >();

  for (const message of messages) {
    const from = message.senderAgentId;
    // A message from ProofSwarm itself or from the operator has no node to
    // leave, so it lights nothing: the graph draws the squad, not the app.
    if (from === null || !known.has(from)) continue;
    const age = now - message.createdAt;
    // Clock skew must not make a message that has not happened yet look like
    // live traffic. It may pulse once the local clock reaches its timestamp.
    const fresh = age >= 0 && age <= PULSE_MS;
    for (const to of message.recipientAgentIds) {
      if (!known.has(to) || to === from) continue;
      const key = pairKey(from, to);
      const previous = spoken.get(key);
      if (previous === undefined || message.createdAt >= previous.createdAt) {
        // The animated dash moves from x1/y1 to x2/y2, so retain the newest
        // real direction instead of reconstructing it from an unordered key.
        spoken.set(key, { fromId: from, toId: to, createdAt: message.createdAt });
      }
      if (fresh) lit.add(key);
    }
  }

  const edges: GraphEdge[] = [];
  const drawn = new Set<string>();
  const push = (fromId: string, toId: string) => {
    const key = pairKey(fromId, toId);
    if (drawn.has(key)) return;
    drawn.add(key);
    edges.push({ fromId, toId, active: lit.has(key) });
  };

  // Real routes go first so a coordinator spoke uses the latest observed
  // direction. Structural spokes fill only pairs that have not spoken.
  for (const route of spoken.values()) {
    push(route.fromId, route.toId);
  }
  for (const lead of nodes.filter((node) => node.role === "coordinator")) {
    for (const node of nodes) {
      if (node.agent.id === lead.agent.id) continue;
      push(lead.agent.id, node.agent.id);
    }
  }
  return edges;
}

/**
 * How long this agent has been on the job, as a person would say it.
 *
 * Counted from the moment its briefing was really typed into its pane, not
 * from when the record was created: an agent that spent two minutes at a trust
 * prompt has not been working for two minutes, and saying it has is the kind
 * of small lie that makes the rest of the screen untrustworthy.
 */
export function elapsedLabel(agent: SwarmAgentRecord, now: number): string {
  const from = agent.promptDispatchedAt;
  if (from === null) return "not started";
  const clockStopped = [
    "needs_login",
    "needs_trust",
    "needs_permission",
    "verified",
    "exited",
    "wedged",
    "failed",
    "stopped",
  ].includes(agent.status);
  const until = clockStopped ? Math.max(from, agent.lastActivityAt) : now;
  const seconds = Math.max(
    0,
    Math.floor((until - from - blockedMs(agent, until)) / 1_000),
  );
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ${String(seconds % 60).padStart(2, "0")}s`;
  return `${Math.floor(minutes / 60)}h ${String(minutes % 60).padStart(2, "0")}m`;
}

/** Under this, the pane is treated as still speaking rather than quiet. */
const LIVE_MS = 20_000;

/**
 * The card's second line: how long since this pane last said anything.
 *
 * A card that only ever reads "Working" cannot be told apart from one that
 * wedged an hour ago still claiming to work, so the recency is stated rather
 * than implied. An agent that has produced nothing yet says so — it is not
 * quiet, it has not started.
 */
export function quietLabel(agent: SwarmAgentRecord, now: number): string {
  if (agent.promptDispatchedAt === null) return "no output yet";
  const since = now - agent.lastActivityAt;
  if (since < LIVE_MS) return "live output";
  const minutes = Math.floor(since / 60_000);
  if (minutes < 1) return `quiet — ${Math.floor(since / 1_000)}s since last output`;
  if (minutes < 60) return `quiet — ${minutes}m since last output`;
  return `quiet — ${Math.floor(minutes / 60)}h since last output`;
}

/**
 * How much of the wall-clock time up to `until` the agent spent waiting on a
 * person rather than working.
 *
 * Rust closes each blocked interval as the agent leaves the blocked state and
 * adds it to `accumulatedBlockedMs`; `blockedSince` is the interval that is
 * still open. Both are persisted, so an app restart in the middle of a trust
 * prompt does not reset the accounting — and without subtracting them, an
 * agent that sat at a sign-in screen for ten minutes came back reading as ten
 * minutes of work, which is the number an operator uses to judge whether a
 * squad is stuck.
 */
function blockedMs(agent: SwarmAgentRecord, until: number): number {
  const open = agent.blockedSince === null
    ? 0
    : Math.max(0, until - agent.blockedSince);
  return Math.max(0, agent.accumulatedBlockedMs) + open;
}
