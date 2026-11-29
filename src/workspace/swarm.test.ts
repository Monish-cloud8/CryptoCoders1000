import test from "node:test";
import assert from "node:assert/strict";
import {
  agentNeedsUser,
  attentionKind,
  backgroundSwarmIds,
  launchBlocker,
  orderedMessages,
  shouldAdvanceSwarm,
  taskVerified,
  runHoldsWorkspace,
} from "./swarm.ts";
import type { SwarmDashboard, WorkspaceConfiguration } from "../types.ts";

const empty = (): SwarmDashboard => ({
  run: null,
  proposal: null,
  tasks: [],
  agents: [],
  messages: [],
  messageCount: 0,
  completionReports: [],
  verificationCriteria: [],
  merge: null,
  proofPackage: null,
  worktrees: [],
  sessions: [],
});

test("launch is bound to an approved proposal and every writable worktree", () => {
  const view = empty();
  view.proposal = {
    id: "p1",
    version: 2,
    status: "approved",
    graph: { tasks: [{ id: "t1", role: "generalBuilder" }] },
  } as NonNullable<SwarmDashboard["proposal"]>;
  assert.match(launchBlocker(view) ?? "", /Prepare/);
  view.worktrees.push({ proposalId: "p1", taskId: "t1", state: "active" } as SwarmDashboard["worktrees"][number]);
  assert.equal(launchBlocker(view), null);
});

test("login trust and permission states always require a person", () => {
  for (const status of ["needs_login", "needs_trust", "needs_permission"] as const) {
    assert.equal(agentNeedsUser({ status } as SwarmDashboard["agents"][number]), true);
  }
  assert.equal(agentNeedsUser({ status: "ready" } as SwarmDashboard["agents"][number]), false);
});

test("a completion claim is not verification", () => {
  const task = { id: "t1", status: "awaiting_verification" } as SwarmDashboard["tasks"][number];
  assert.equal(taskVerified(task, [{ taskId: "t1", required: true, status: "passed" } as SwarmDashboard["verificationCriteria"][number]]), false);
  task.status = "verified";
  assert.equal(taskVerified(task, [{ taskId: "t1", required: true, status: "failed" } as SwarmDashboard["verificationCriteria"][number]]), false);
  assert.equal(taskVerified(task, [{ taskId: "t1", required: true, status: "passed" } as SwarmDashboard["verificationCriteria"][number]]), true);
});

test("the all-agent timeline is stable and persisted order wins", () => {
  const messages = [
    { id: "b", createdAt: 2 },
    { id: "a", createdAt: 1 },
  ] as SwarmDashboard["messages"];
  assert.deepEqual(orderedMessages(messages).map((message) => message.id), ["a", "b"]);
});

test("closed swarms stop polling", () => {
  const view = empty();
  view.run = { status: "running" } as SwarmDashboard["run"];
  assert.equal(shouldAdvanceSwarm(view), true);
  view.run = { status: "closed" } as SwarmDashboard["run"];
  assert.equal(shouldAdvanceSwarm(view), false);
});

test("background heartbeats include every swarm except the routed one", () => {
  const configuration = (id: string, productMode: "proofspace" | "proofswarm") =>
    ({ id, productMode }) as WorkspaceConfiguration;
  const configurations = [
    configuration("space", "proofspace"),
    configuration("swarm-b", "proofswarm"),
    configuration("swarm-a", "proofswarm"),
  ];

  assert.deepEqual(backgroundSwarmIds(configurations, "swarm-a"), ["swarm-b"]);
  assert.deepEqual(backgroundSwarmIds(configurations, null), ["swarm-a", "swarm-b"]);
});

test("a stop the operator asked for is not announced as a failure", () => {
  const agent = (status: SwarmDashboard["agents"][number]["status"]) =>
    ({ status } as SwarmDashboard["agents"][number]);

  // Rust already tells these three apart. Collapsing stopped into failed meant
  // pressing Stop produced a red, assertive "needs recovery" alert for
  // something the operator had just asked for.
  assert.equal(attentionKind(agent("stopped")), "stopped");
  assert.equal(attentionKind(agent("failed")), "failed");
  assert.equal(attentionKind(agent("wedged")), "failed");

  // An exit is an exit; only verification is a success.
  assert.equal(attentionKind(agent("exited")), "ended");
  assert.equal(attentionKind(agent("verified")), "completed");

  for (const status of ["needs_login", "needs_trust", "needs_permission"] as const) {
    assert.equal(attentionKind(agent(status)), "attention");
  }
  // Nothing to say about an agent that is simply working.
  assert.equal(attentionKind(agent("working")), null);
  assert.equal(attentionKind(agent("ready")), null);
});

test("a workspace whose squad has finished can run another one", () => {
  // The wizard is shown on "no run holds this workspace". Keying it on "no run
  // exists" made every ProofSwarm permanently one-shot: Rust closes a run once
  // every pane has ended and happily accepts a second squad, but the only
  // control that could ask for one never rendered again.
  assert.equal(runHoldsWorkspace(null), false);
  assert.equal(runHoldsWorkspace(undefined), false);
  assert.equal(runHoldsWorkspace({ status: "closed" }), false);
  assert.equal(runHoldsWorkspace({ status: "cancelled" }), false);
  for (const status of ["prepared", "launching", "running", "blocked", "verified"] as const) {
    assert.equal(runHoldsWorkspace({ status }), true, status);
  }
});
