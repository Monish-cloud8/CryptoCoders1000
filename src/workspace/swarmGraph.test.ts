import test from "node:test";
import assert from "node:assert/strict";
import {
  PULSE_MS,
  elapsedLabel,
  graphEdges,
  buildBezierPath,
  graphNodes,
  graphTiers,
  nodeState,
} from "./swarmGraph.ts";
import type { AgentMessage, SwarmAgentRecord } from "../types.ts";

function agent(
  handle: string,
  role: SwarmAgentRecord["role"],
  over: Partial<SwarmAgentRecord> = {},
): SwarmAgentRecord {
  return {
    id: `agt_${handle}`,
    handle,
    role,
    status: "working",
    promptDispatchedAt: null,
    blockedSince: null,
    accumulatedBlockedMs: 0,
    ...over,
  } as SwarmAgentRecord;
}

function squad(): SwarmAgentRecord[] {
  return [
    agent("coordinator-1", "coordinator"),
    agent("builder-1", "generalBuilder"),
    agent("builder-2", "generalBuilder"),
    agent("scout-1", "scout"),
    agent("reviewer-1", "reviewer"),
  ];
}

function message(over: Partial<AgentMessage>): AgentMessage {
  return {
    id: "m1",
    senderAgentId: null,
    userOrigin: false,
    recipientAgentIds: [],
    messageType: "status_update",
    subject: "",
    content: "",
    priority: "normal",
    createdAt: 0,
    ...over,
  } as AgentMessage;
}

test("nodes keep roster order, so the same squad always draws the same board", () => {
  assert.deepEqual(
    graphNodes(squad()).map((node) => [node.handle, node.role]),
    [
      ["coordinator-1", "coordinator"],
      ["builder-1", "builder"],
      ["builder-2", "builder"],
      ["scout-1", "scout"],
      ["reviewer-1", "reviewer"],
    ],
  );
});

test("every coordinator is wired to the squad, not just the first one", () => {
  const two = [agent("coordinator-2", "planner"), ...squad()];
  const edges = graphEdges(graphNodes(two), [], 0);
  const wired = (id: string) =>
    edges.filter((edge) => edge.fromId === id || edge.toId === id).length;

  // A second lead drawn as an island hanging off the top of the board said the
  // swarm was misassembled when it was not.
  assert.equal(wired("agt_coordinator-2"), 5, "the second coordinator was left unwired");
  assert.equal(wired("agt_coordinator-1"), 5);
  // The two leads share one line rather than being drawn twice.
  assert.equal(edges.length, 9);
  assert.equal(edges.some((edge) => edge.active), false, "an empty feed lit a line");
});

test("a run with no coordinator draws only the exchanges that really happened", () => {
  const nodes = graphNodes([agent("builder-1", "generalBuilder"), agent("scout-1", "scout")]);
  assert.deepEqual(graphEdges(nodes, [], 0), []);
  assert.equal(
    graphEdges(
      nodes,
      [
        message({
          senderAgentId: "agt_builder-1",
          recipientAgentIds: ["agt_scout-1"],
          createdAt: 0,
        }),
      ],
      0,
    ).length,
    1,
  );
});

test("tiers run down the chain of command, and a role nobody holds draws no row", () => {
  const tiers = graphTiers(squad());
  assert.deepEqual(
    tiers.map((tier) => [tier.role, tier.nodes.length]),
    [["coordinator", 1], ["builder", 2], ["reviewer", 1], ["scout", 1]],
  );
  // Roster order survives the grouping, so the same squad always draws the
  // same board rather than a reshuffled one.
  assert.deepEqual(
    tiers[1].nodes.map((node) => node.handle),
    ["builder-1", "builder-2"],
  );

  assert.deepEqual(
    graphTiers([agent("scout-1", "scout")]).map((tier) => tier.role),
    ["scout"],
    "a role nobody holds still drew a row",
  );
  assert.deepEqual(graphTiers([]), []);
});

test("a wire leaves and arrives square to a card edge, however close the rows are", () => {
  const path = buildBezierPath({ x: 100, y: 0 }, { x: 300, y: 200 });
  // Both control points sit directly under their own end, so the curve is
  // vertical where it touches a card rather than shearing off sideways.
  assert.equal(path, "M100,0 C100,100 300,100 300,200");

  // Two rows almost touching still get a bow, so the bundle reads as wires
  // rather than as one straight ruled line per child.
  const tight = buildBezierPath({ x: 0, y: 0 }, { x: 0, y: 10 });
  assert.equal(tight, "M0,0 C0,36 0,-26 0,10");

  // Sub-pixel positions from a fractional layout do not end up in the DOM at
  // full float precision.
  assert.equal(
    buildBezierPath({ x: 10.06, y: 0 }, { x: 20.04, y: 100 }),
    "M10.1,0 C10.1,50 20,50 20,100",
  );
});

test("every spoke is drawn, and only a pair that really spoke gets its own line", () => {
  const agents = squad();
  const nodes = graphNodes(agents);
  const now = 100_000;
  const edges = graphEdges(
    nodes,
    [
      // Builder to scout: neither is the coordinator, so this line exists only
      // because it happened.
      message({
        id: "direct",
        senderAgentId: "agt_builder-1",
        recipientAgentIds: ["agt_scout-1"],
        createdAt: now - 1_000,
      }),
    ],
    now,
  );

  // Four spokes plus the one direct pair.
  assert.equal(edges.length, 5);
  const direct = edges.find(
    (edge) => edge.fromId === "agt_builder-1" && edge.toId === "agt_scout-1",
  );
  assert.ok(direct !== undefined, "the direct exchange was not drawn");
  assert.equal(direct.active, true, "a message a second old did not light its line");
  assert.equal(
    edges.filter((edge) => edge.active).length,
    1,
    "a message lit a line it had nothing to do with",
  );
});

test("the newest real message controls the animated edge direction", () => {
  const nodes = graphNodes(squad());
  const now = 100_000;
  const edges = graphEdges(
    nodes,
    [
      message({
        id: "out",
        senderAgentId: "agt_coordinator-1",
        recipientAgentIds: ["agt_builder-1"],
        createdAt: now - 2_000,
      }),
      message({
        id: "reply",
        senderAgentId: "agt_builder-1",
        recipientAgentIds: ["agt_coordinator-1"],
        createdAt: now - 1_000,
      }),
    ],
    now,
  );
  const route = edges.find(
    (edge) =>
      new Set([edge.fromId, edge.toId]).has("agt_coordinator-1") &&
      new Set([edge.fromId, edge.toId]).has("agt_builder-1"),
  );
  assert.deepEqual(route, {
    fromId: "agt_builder-1",
    toId: "agt_coordinator-1",
    active: true,
  });
});

test("a line goes dark once its message is old, and the app speaking lights nothing", () => {
  const nodes = graphNodes(squad());
  const now = 100_000;
  const stale = graphEdges(
    nodes,
    [
      message({
        senderAgentId: "agt_coordinator-1",
        recipientAgentIds: ["agt_builder-1"],
        createdAt: now - PULSE_MS - 1,
      }),
    ],
    now,
  );
  assert.equal(stale.some((edge) => edge.active), false, "an old message stayed lit");

  // ProofSwarm itself, and a recipient from another run, are both ignored
  // rather than drawn as a connection that does not exist.
  const foreign = graphEdges(
    nodes,
    [
      message({ senderAgentId: null, recipientAgentIds: ["agt_builder-1"], createdAt: now }),
      message({
        senderAgentId: "agt_coordinator-1",
        recipientAgentIds: ["agt_someone_else"],
        createdAt: now,
      }),
    ],
    now,
  );
  assert.equal(foreign.length, 4, "a phantom connection was drawn");
  assert.equal(foreign.some((edge) => edge.active), false);
});

test("a future-dated message never pulses before its timestamp", () => {
  const nodes = graphNodes(squad());
  const now = 100_000;
  const edges = graphEdges(
    nodes,
    [
      message({
        senderAgentId: "agt_coordinator-1",
        recipientAgentIds: ["agt_builder-1"],
        createdAt: now + 60_000,
      }),
    ],
    now,
  );

  assert.equal(edges.length, 4, "the structural spoke disappeared");
  assert.equal(edges.some((edge) => edge.active), false);
});

test("elapsed counts from the briefing landing, not from the record existing", () => {
  const now = 3_725_000;
  assert.equal(elapsedLabel(agent("builder-1", "generalBuilder"), now), "not started");
  assert.equal(
    elapsedLabel(agent("b", "generalBuilder", { promptDispatchedAt: now - 42_000 }), now),
    "42s",
  );
  assert.equal(
    elapsedLabel(agent("b", "generalBuilder", { promptDispatchedAt: now - 125_000 }), now),
    "2m 05s",
  );
  assert.equal(
    elapsedLabel(agent("b", "generalBuilder", { promptDispatchedAt: now - 3_780_000 }), now),
    "1h 03m",
  );
  // A clock that went backwards is not negative work.
  assert.equal(
    elapsedLabel(agent("b", "generalBuilder", { promptDispatchedAt: now + 5_000 }), now),
    "0s",
  );
  assert.equal(
    elapsedLabel(
      agent("done", "generalBuilder", {
        promptDispatchedAt: now - 60_000,
        lastActivityAt: now - 42_000,
        status: "verified",
      }),
      now + 600_000,
    ),
    "18s",
    "a completed agent's elapsed time kept growing",
  );
});

test("elapsed pauses while an agent is blocked on the operator", () => {
  const blocked = agent("builder-1", "generalBuilder", {
    status: "needs_permission",
    promptDispatchedAt: 1_000,
    lastActivityAt: 5_000,
  });

  assert.equal(elapsedLabel(blocked, 90_000), "4s");
});

test("elapsed is time worked, so a resumed agent does not jump by what it waited", () => {
  // Run 10s, sit at a trust prompt for 60s, resume and work another 20s. The
  // honest answer is 30s of work: an agent that came back reading as 90s was
  // being judged as slow for time a person spent not clicking a button.
  const resumed = agent("builder-1", "generalBuilder", {
    status: "working",
    promptDispatchedAt: 0,
    accumulatedBlockedMs: 60_000,
  });
  assert.equal(elapsedLabel(resumed, 90_000), "30s");

  // Worked 0–10s, waited 10–70s, worked 70–80s, and is waiting again from 80s.
  // Twenty seconds of work, and it stays twenty however long the prompt sits
  // there — the open blocked interval is subtracted as well as the closed ones.
  const waiting = agent("builder-2", "generalBuilder", {
    status: "needs_trust",
    promptDispatchedAt: 0,
    lastActivityAt: 80_000,
    accumulatedBlockedMs: 60_000,
    blockedSince: 80_000,
  });
  assert.equal(elapsedLabel(waiting, 120_000), "20s");
  assert.equal(elapsedLabel(waiting, 500_000), "20s");

  // Finished after being blocked: the frozen total still excludes the wait.
  const finished = agent("builder-3", "generalBuilder", {
    status: "exited",
    promptDispatchedAt: 0,
    lastActivityAt: 100_000,
    accumulatedBlockedMs: 55_000,
  });
  assert.equal(elapsedLabel(finished, 900_000), "45s");

  // A blocked total larger than the window is zero work, never negative.
  const impossible = agent("builder-4", "generalBuilder", {
    status: "working",
    promptDispatchedAt: 0,
    accumulatedBlockedMs: 500_000,
  });
  assert.equal(elapsedLabel(impossible, 10_000), "0s");
});

test("a pane waiting on a person is not the same dot as one that has finished", () => {
  assert.equal(nodeState("needs_permission"), "blocked");
  assert.equal(nodeState("needs_login"), "blocked");
  assert.equal(nodeState("working"), "working");
  assert.equal(nodeState("ready"), "idle");
  assert.equal(nodeState("verified"), "done");
  assert.equal(nodeState("exited"), "stopped");
  assert.equal(nodeState("wedged"), "failed");
  assert.equal(nodeState("failed"), "failed");
});
