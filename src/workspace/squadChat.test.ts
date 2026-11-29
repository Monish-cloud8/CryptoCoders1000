import test from "node:test";
import assert from "node:assert/strict";
import {
  ALL_AGENTS,
  EVERY_AGENT,
  FEED_WINDOW,
  chatFeed,
  filterFeed,
  inlineSpans,
  messageBlocks,
  mergeMessagePages,
  feedWindow,
  isPinnedToBottom,
  isOperatorDirectMessage,
  messageSegments,
  nextFeedPosition,
  readableBody,
  resolveTarget,
  swarmConnection,
  targetOptions,
} from "./squadChat.ts";
import type { AgentMessage, SwarmAgentRecord } from "../types.ts";

const PROJECT_ROOT = "/Users/dev/proofstack";
const BOARDS_ROOT = `${PROJECT_ROOT}/.proofstack/swarm/refactor/boards`;

function agent(
  handle: string,
  role: SwarmAgentRecord["role"],
  status: SwarmAgentRecord["status"],
): SwarmAgentRecord {
  return { id: `agt_${handle}`, handle, role, status } as SwarmAgentRecord;
}

/** The shipped squad, all up. */
function squad(): SwarmAgentRecord[] {
  return [
    agent("coordinator-1", "coordinator", "working"),
    agent("builder-1", "generalBuilder", "working"),
    agent("builder-2", "generalBuilder", "ready"),
    agent("scout-1", "scout", "ready"),
    agent("reviewer-1", "reviewer", "ready"),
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
    createdAt: 1_000,
    // Rust always writes both, and defaults the delivered list for a record
    // written before it existed, so every message the feed ever sees has them.
    deliveryState: "queued",
    deliveredRecipientIds: [],
    ...over,
  } as AgentMessage;
}

test("the feed is ordered by the persisted order, not the array order", () => {
  const entries = chatFeed(
    [
      message({ id: "c", createdAt: 3 }),
      message({ id: "a", createdAt: 1 }),
      // A tie is broken by id, so two messages written in the same
      // millisecond never swap places between two polls.
      message({ id: "b", createdAt: 1 }),
    ],
    [],
  );
  assert.deepEqual(entries.map((entry) => entry.message.id), ["a", "b", "c"]);
});

test("an agent-to-agent label is handle to handle", () => {
  const agents = squad();
  const [entry] = chatFeed(
    [message({
      senderAgentId: "agt_coordinator-1",
      recipientAgentIds: ["agt_scout-1"],
      messageType: "assignment",
    })],
    agents,
  );
  assert.equal(entry.from, "coordinator-1");
  assert.equal(entry.to, "scout-1");
  assert.equal(entry.glyph, "coordinator");
});

test("an operator message is from the operator, never from an agent", () => {
  const agents = squad();
  const [entry] = chatFeed(
    [message({
      senderAgentId: null,
      userOrigin: true,
      recipientAgentIds: ["agt_coordinator-1"],
      messageType: "coordinator_directive",
    })],
    agents,
  );
  assert.equal(entry.from, "operator");
  assert.equal(entry.to, "coordinator-1");
  assert.equal(entry.glyph, "operator");
});

test("World DMs contain only operator to agent and that agent back to operator", () => {
  const selected = "agt_coordinator-1";
  assert.equal(isOperatorDirectMessage(message({
    senderAgentId: null,
    userOrigin: true,
    recipientAgentIds: [selected],
  }), selected), true);
  assert.equal(isOperatorDirectMessage(message({
    senderAgentId: selected,
    userOrigin: false,
    recipientAgentIds: ["operator"],
  }), selected), true);

  assert.equal(isOperatorDirectMessage(message({
    senderAgentId: "agt_builder-1",
    userOrigin: false,
    recipientAgentIds: [selected],
  }), selected), false);
  assert.equal(isOperatorDirectMessage(message({
    senderAgentId: selected,
    userOrigin: false,
    recipientAgentIds: ["agt_builder-1"],
  }), selected), false);
  assert.equal(isOperatorDirectMessage(message({
    senderAgentId: null,
    userOrigin: true,
    recipientAgentIds: [selected, "agt_builder-1"],
  }), selected), false);
});

test("a null sender with no user origin is ProofSwarm itself, not the coordinator", () => {
  const agents = squad();
  const [entry] = chatFeed(
    [message({
      senderAgentId: null,
      userOrigin: false,
      recipientAgentIds: ["agt_builder-1"],
      subject: "Coordination paused",
    })],
    agents,
  );
  assert.equal(entry.from, "ProofSwarm");
  assert.notEqual(entry.from, "coordinator-1");
  assert.equal(entry.glyph, "service");
});

test("raw fallback stays attributed and empty binary notices are collapsible", () => {
  const entries = chatFeed(
    [
      message({
        id: "raw",
        senderAgentId: "agt_builder-1",
        recipientAgentIds: [],
        subject: "Raw agent output",
        content: "plain terminal response",
        deliveryState: "recorded",
      }),
      message({
        id: "notice",
        senderAgentId: null,
        recipientAgentIds: [],
        subject: "Transport notice",
        content: "builder-1 emitted one empty transport block.",
        priority: "low",
      }),
    ],
    squad(),
  );
  const raw = entries.find((entry) => entry.message.id === "raw");
  const notice = entries.find((entry) => entry.message.id === "notice");
  assert.notEqual(raw, undefined);
  assert.notEqual(notice, undefined);
  assert.equal(raw?.from, "builder-1");
  assert.equal(raw?.to, "operator log");
  assert.equal(raw?.notice, false);
  assert.equal(notice?.notice, true);
});

test("legacy transport diagnostics never reach the conversation", () => {
  const visible = message({ id: "visible", subject: "Coordination paused" });
  const entries = chatFeed(
    [
      visible,
      message({ id: "unreadable", subject: "builder-1 sent something unreadable" }),
      message({ id: "lost", subject: "scout-1 may have lost a message" }),
      message({ id: "refused", subject: "A message from reviewer-1 was refused" }),
    ],
    squad(),
  );
  assert.deepEqual(entries.map((entry) => entry.message.id), ["visible"]);
});

test("a recipient that has left the run is named as departed rather than as an id", () => {
  const agents = squad();
  const [entry] = chatFeed(
    [message({
      senderAgentId: "agt_coordinator-1",
      recipientAgentIds: ["agt_builder-9"],
    })],
    agents,
  );
  assert.equal(entry.to, "an agent that has left");
});

test("a broadcast that reached everyone says so; one that skipped an agent names names", () => {
  const agents = squad();
  const everyone = chatFeed(
    [message({
      senderAgentId: "agt_coordinator-1",
      recipientAgentIds: agents.filter((entry) => entry.handle !== "coordinator-1").map((entry) => entry.id),
    })],
    agents,
  );
  assert.equal(everyone[0].to, "all agents");

  const partial = chatFeed(
    [message({
      senderAgentId: "agt_coordinator-1",
      recipientAgentIds: ["agt_builder-1", "agt_builder-2"],
    })],
    agents,
  );
  assert.equal(partial[0].to, "builder-1, builder-2");
});

test("a broadcast that only reached some panes names the ones it missed", () => {
  const agents = squad();
  const recipients = agents
    .filter((entry) => entry.handle !== "coordinator-1")
    .map((entry) => entry.id);

  // Two agents exited while the coordinator's assignment was being dispatched.
  // The message really did arrive somewhere, so it is not "never delivered" —
  // but "delivered" over an instruction two builders never got is the lie that
  // makes an assignment go missing with nothing on screen to say so.
  agents[1].status = "exited";
  agents[3].status = "failed";
  const [partial] = chatFeed(
    [message({
      senderAgentId: "agt_coordinator-1",
      recipientAgentIds: recipients,
      deliveredRecipientIds: ["agt_builder-2", "agt_reviewer-1"],
    })],
    agents,
  );
  assert.equal(partial.undelivered, false);
  assert.deepEqual(partial.missed, ["builder-1", "scout-1"]);

  // A recipient that is merely busy will take it on a later poll.
  agents[1].status = "working";
  agents[3].status = "working";
  const [pending] = chatFeed(
    [message({
      senderAgentId: "agt_coordinator-1",
      recipientAgentIds: recipients,
      deliveredRecipientIds: ["agt_builder-2", "agt_reviewer-1"],
    })],
    agents,
  );
  assert.deepEqual(pending.missed, []);

  // And a fully delivered broadcast names nobody.
  const [done] = chatFeed(
    [message({
      senderAgentId: "agt_coordinator-1",
      recipientAgentIds: recipients,
      deliveredRecipientIds: recipients,
      deliveryState: "delivered",
    })],
    agents,
  );
  assert.deepEqual(done.missed, []);
  assert.equal(done.undelivered, false);
});

test("consecutive messages along one route share a header; a new route does not", () => {
  const agents = squad();
  const entries = chatFeed(
    [
      message({ id: "a", createdAt: 1_000, senderAgentId: "agt_coordinator-1", recipientAgentIds: ["agt_builder-1"] }),
      message({ id: "b", createdAt: 2_000, senderAgentId: "agt_coordinator-1", recipientAgentIds: ["agt_builder-1"] }),
      message({ id: "c", createdAt: 3_000, senderAgentId: "agt_coordinator-1", recipientAgentIds: ["agt_scout-1"] }),
      // Same route, but an hour later: a fresh exchange, so a fresh header.
      message({ id: "d", createdAt: 3_600_000, senderAgentId: "agt_coordinator-1", recipientAgentIds: ["agt_scout-1"] }),
    ],
    agents,
  );
  assert.deepEqual(entries.map((entry) => entry.continues), [false, true, false, false]);
});

test("high priority is the one thing the feed flags as urgent", () => {
  const entries = chatFeed(
    [message({ id: "a", priority: "high" }), message({ id: "b", priority: "normal" })],
    [],
  );
  assert.deepEqual(entries.map((entry) => entry.urgent), [true, false]);
});

test("only the tail of a long feed is rendered, and the rest is counted", () => {
  const entries = chatFeed(
    Array.from({ length: 240 }, (_, index) => message({ id: `m${index}`, createdAt: index })),
    [],
  );
  const window = feedWindow(entries, FEED_WINDOW);
  assert.equal(window.entries.length, FEED_WINDOW);
  assert.equal(window.hidden, 240 - FEED_WINDOW);
  // The newest message is always on screen; the window is a tail, not a page.
  assert.equal(window.entries[window.entries.length - 1].message.id, "m239");
  assert.deepEqual(feedWindow(entries.slice(0, 10), FEED_WINDOW).hidden, 0);
});

test("bounded history pages merge in order without duplicating their boundary", () => {
  const newest = [message({ id: "m3", createdAt: 3 }), message({ id: "m4", createdAt: 4 })];
  const older = [message({ id: "m1", createdAt: 1 }), message({ id: "m2", createdAt: 2 }), newest[0]];
  assert.deepEqual(
    mergeMessagePages(older, newest).map((entry) => entry.id),
    ["m1", "m2", "m3", "m4"],
  );
});

test("a message no pane can still take is not shown as though it arrived", () => {
  // The coordinator assigns four tasks and builder-2 dies holding one of them.
  // The bus keeps that message queued forever, correctly — but the feed drew it
  // exactly like the three that landed, so the operator read a task as handed
  // out when nothing had received it.
  const agents = squad();
  agents[2].status = "exited";
  const entries = chatFeed(
    [
      message({
        id: "landed",
        createdAt: 1,
        senderAgentId: "agt_coordinator-1",
        recipientAgentIds: ["agt_builder-1"],
        messageType: "assignment",
        deliveryState: "delivered",
        deliveredRecipientIds: ["agt_builder-1"],
      }),
      message({
        id: "lost",
        createdAt: 2,
        senderAgentId: "agt_coordinator-1",
        recipientAgentIds: ["agt_builder-2"],
        messageType: "assignment",
        deliveryState: "queued",
        deliveredRecipientIds: [],
      }),
      // Still queued, but scout-1 is alive and simply busy: this one is on its
      // way, and calling it undelivered would be its own lie.
      message({
        id: "waiting",
        createdAt: 3,
        senderAgentId: "agt_coordinator-1",
        recipientAgentIds: ["agt_scout-1"],
        deliveryState: "queued",
        deliveredRecipientIds: [],
      }),
      // A broadcast one live pane already took, with the rest gone: it arrived
      // somewhere, so "never delivered" would be the wrong thing to say.
      message({
        id: "partly",
        createdAt: 4,
        senderAgentId: "agt_coordinator-1",
        recipientAgentIds: ["agt_builder-1", "agt_builder-2"],
        deliveryState: "queued",
        deliveredRecipientIds: ["agt_builder-1"],
      }),
      // A recipient that is not in the roster at all cannot take it either.
      message({
        id: "stranger",
        createdAt: 5,
        senderAgentId: "agt_coordinator-1",
        recipientAgentIds: ["agt_gone"],
        deliveryState: "queued",
        deliveredRecipientIds: [],
      }),
    ],
    agents,
  );
  assert.deepEqual(
    entries.map((entry) => [entry.message.id, entry.undelivered]),
    [
      ["landed", false],
      ["lost", true],
      ["waiting", false],
      ["partly", false],
      ["stranger", true],
    ],
  );
});

test("a restarted pane makes its queued message deliverable again", () => {
  // Restarting an agent keeps its id, its handle and the messages addressed to
  // it, so the one that was waiting stops being marked as never arriving.
  const agents = squad();
  agents[2].status = "exited";
  const queued = message({
    id: "lost",
    senderAgentId: "agt_coordinator-1",
    recipientAgentIds: ["agt_builder-2"],
    deliveryState: "queued",
    deliveredRecipientIds: [],
  });
  assert.equal(chatFeed([queued], agents)[0].undelivered, true);
  agents[2].status = "launching";
  assert.equal(chatFeed([queued], agents)[0].undelivered, false);
});

test("a poll over a long conversation leaves the feed and its bubbles untouched", () => {
  // The dashboard is re-read every 1.5s and every poll returns fresh objects,
  // so the feed is rebuilt each time. What must not change is what the bubbles
  // are keyed and memoised on — the id, the order, and the content string —
  // because a bubble whose memo key moved re-scans its own text for file links,
  // and two hundred of those on every poll is the difference between a feed
  // that keeps up with five agents and one that stutters.
  const agents = squad();
  const conversation = () =>
    Array.from({ length: 240 }, (_unused, index) =>
      message({
        id: `m${index}`,
        createdAt: index,
        senderAgentId: "agt_scout-1",
        recipientAgentIds: ["agt_coordinator-1"],
        content: `Findings in ${BOARDS_ROOT}/scout-1/notes-${index}.md`,
      }),
    );

  const first = chatFeed(conversation(), agents);
  const second = chatFeed(conversation(), agents);
  assert.deepEqual(
    first.map((entry) => [entry.message.id, entry.message.content]),
    second.map((entry) => [entry.message.id, entry.message.content]),
  );

  // And only the tail is ever handed to the DOM, however long the run gets.
  const visible = feedWindow(second, FEED_WINDOW);
  assert.equal(visible.entries.length, FEED_WINDOW);
  assert.equal(visible.hidden, 240 - FEED_WINDOW);

  // Segmentation depends on the content and the roots and nothing else, which
  // is what makes that memo key sufficient rather than merely cheap.
  const roots = { projectRoot: PROJECT_ROOT, boardsRoot: BOARDS_ROOT };
  assert.deepEqual(
    messageSegments(first[0].message.content, roots),
    messageSegments(second[0].message.content, roots),
  );
});

test("all agents excludes the agents that can never receive again", () => {
  const agents = squad();
  agents[1].status = "exited";
  agents[3].status = "failed";
  assert.deepEqual(resolveTarget(agents, ALL_AGENTS), [
    "agt_coordinator-1",
    "agt_builder-2",
    "agt_reviewer-1",
  ]);
});

test("receive reachability matches the Rust transport status set", () => {
  const statuses: SwarmAgentRecord["status"][] = [
    "queued",
    "launching",
    "needs_login",
    "needs_trust",
    "needs_permission",
    "ready",
    "working",
    "awaiting_verification",
    "verified",
    "exited",
    "wedged",
    "failed",
    "stopped",
  ];
  const agents = statuses.map((status, index) => agent(`builder-${index + 1}`, "generalBuilder", status));
  assert.deepEqual(
    resolveTarget(agents, ALL_AGENTS),
    agents.slice(0, 7).map((entry) => entry.id),
  );
});

test("a single target that has left resolves to nobody rather than to a queued message", () => {
  const agents = squad();
  agents[2].status = "wedged";
  assert.deepEqual(resolveTarget(agents, "agt_builder-2"), []);
  assert.deepEqual(resolveTarget(agents, "agt_scout-1"), ["agt_scout-1"]);
  assert.deepEqual(resolveTarget(agents, "agt_nobody"), []);
});

test("the target selector lists every handle and disables the unreachable ones", () => {
  const agents = squad();
  agents[4].status = "stopped";
  const options = targetOptions(agents);
  assert.deepEqual(options.map((option) => option.label), [
    "All agents",
    "coordinator-1",
    "builder-1",
    "builder-2",
    "scout-1",
    "reviewer-1",
  ]);
  assert.equal(options[0].detail, "4 can still receive");
  assert.equal(options[5].disabled, true);
  assert.equal(options[1].disabled, false);
});

test("swarm connected is only said when every agent is ready or working", () => {
  const agents = squad();
  const connected = swarmConnection(agents);
  assert.equal(connected.state, "connected");
  assert.equal(connected.label, "Swarm connected");
  assert.equal(connected.up, 5);
});

test("a starting swarm reports the honest count rather than claiming connection", () => {
  const agents = squad();
  agents[3].status = "launching";
  agents[4].status = "queued";
  const starting = swarmConnection(agents);
  assert.equal(starting.state, "starting");
  assert.equal(starting.label, "Connecting — 3 of 5 up");
  assert.equal(starting.starting, 2);
});

test("a login trust or permission prompt outranks starting, because a person has to act", () => {
  for (const status of ["needs_login", "needs_trust", "needs_permission"] as const) {
    const agents = squad();
    agents[0].status = "launching";
    agents[2].status = status;
    const blocked = swarmConnection(agents);
    assert.equal(blocked.state, "needs_person");
    assert.equal(blocked.label, "builder-2 needs you");
    assert.deepEqual(blocked.blocked.map((entry) => entry.handle), ["builder-2"]);
  }
});

test("the roll-up covers an empty, a mixed and a finished swarm", () => {
  assert.equal(swarmConnection([]).state, "empty");

  const mixed = squad();
  mixed[1].status = "exited";
  assert.equal(swarmConnection(mixed).state, "partial");
  assert.equal(swarmConnection(mixed).label, "4 of 5 agents working");

  const done = squad().map((entry) => ({ ...entry, status: "exited" as const }));
  assert.equal(swarmConnection(done).state, "ended");
});

test("a swarm whose panes have not been checked yet claims nothing about them", () => {
  // Reopening reads the records, and the records say what was true when the
  // app closed. Until one advance pass has compared them against processes
  // that exist, five "working" agents may be five destroyed PTYs.
  const agents = squad();
  const reopened = swarmConnection(agents, false);
  assert.equal(reopened.state, "reconnecting");
  assert.equal(reopened.up, 0);
  assert.match(reopened.label, /Checking which agents/);

  // Not even a person-needs-you claim, which would send the operator to a
  // pane that may no longer be there.
  agents[2].status = "needs_trust";
  assert.deepEqual(swarmConnection(agents, false).blocked, []);
  assert.equal(swarmConnection(agents, true).state, "needs_person");

  // A swarm with no agents is not "reconnecting" — there is nothing to check.
  assert.equal(swarmConnection([], false).state, "empty");
});

test("a board file in a completion report is a link, named by its filename", () => {
  const segments = messageSegments(
    `Findings written to ${BOARDS_ROOT}/scout-1/findings.md — read that first.`,
    { projectRoot: PROJECT_ROOT, boardsRoot: BOARDS_ROOT },
  );
  const link = segments.find((segment) => segment.path !== null);
  assert.notEqual(link, undefined);
  assert.equal(link?.path, ".proofstack/swarm/refactor/boards/scout-1/findings.md");
  assert.equal(link?.text, "scout-1/findings.md");
  assert.equal(link?.board, true);
  // The prose either side survives intact.
  assert.equal(segments[0].text, "Findings written to ");
  assert.equal(segments[segments.length - 1].text, " — read that first.");
});

test("the short board name the protocol asks agents for resolves to the board", () => {
  // The protocol tells agents to name a board `scout-1/findings.md`, not the
  // absolute path. That was resolved against the project root, so every board
  // link an agent was ever told to write opened a file that does not exist —
  // the whole boards feature, dead, while the tests only fed it the long form.
  const segments = messageSegments(
    "Task 1 complete. Posted the codebase report in scout-1/findings.md.",
    { projectRoot: PROJECT_ROOT, boardsRoot: BOARDS_ROOT },
  );
  const link = segments.find((segment) => segment.path !== null);
  assert.equal(link?.path, ".proofstack/swarm/refactor/boards/scout-1/findings.md");
  assert.equal(link?.text, "scout-1/findings.md");
  assert.equal(link?.board, true);

  // A first segment that is not a handle is an ordinary project file, so the
  // page the builders are asked to write is not mistaken for somebody's board.
  const ordinary = messageSegments("Built site/index.html as asked.", {
    projectRoot: PROJECT_ROOT,
    boardsRoot: BOARDS_ROOT,
  });
  const file = ordinary.find((segment) => segment.path !== null);
  assert.equal(file?.path, "site/index.html");
  assert.equal(file?.board, false);
});

test("prose is not a link, and neither is a path outside the project", () => {
  const prose = messageSegments(
    "Reviewed the plan, e.g. the API surface and v1.2 of the schema. No blockers.",
    { projectRoot: PROJECT_ROOT, boardsRoot: BOARDS_ROOT },
  );
  assert.deepEqual(prose.map((segment) => segment.path), [null]);

  const elsewhere = messageSegments(
    "Compared against /etc/hosts and ~/notes/plan.md before starting.",
    { projectRoot: PROJECT_ROOT, boardsRoot: BOARDS_ROOT },
  );
  assert.deepEqual(elsewhere.map((segment) => segment.path), [null]);
});

test("a source file an agent touched is a link, but not a board file", () => {
  const segments = messageSegments(
    "Edited src/workspace/squadChat.ts and re-ran the tests.",
    { projectRoot: PROJECT_ROOT, boardsRoot: BOARDS_ROOT },
  );
  const link = segments.find((segment) => segment.path !== null);
  assert.equal(link?.path, "src/workspace/squadChat.ts");
  assert.equal(link?.text, "src/workspace/squadChat.ts");
  assert.equal(link?.board, false);
});

test("a run with no boards root still renders its message", () => {
  const segments = messageSegments("Done: src/App.tsx", {
    projectRoot: PROJECT_ROOT,
    boardsRoot: "",
  });
  const link = segments.find((segment) => segment.path !== null);
  assert.equal(link?.path, "src/App.tsx");
  assert.equal(link?.board, false);
});

test("newlines survive segmentation, so a multi-line report keeps its shape", () => {
  const segments = messageSegments(
    `Wrote:\n${BOARDS_ROOT}/builder-1/report.md\nNothing else changed.`,
    { projectRoot: PROJECT_ROOT, boardsRoot: BOARDS_ROOT },
  );
  assert.equal(segments.map((segment) => segment.text).join(""), "Wrote:\nbuilder-1/report.md\nNothing else changed.");
});

test("a feed pinned to the bottom follows; one scrolled up counts instead", () => {
  const bottom = { scrollTop: 900, scrollHeight: 1_000, clientHeight: 100 };
  assert.equal(isPinnedToBottom(bottom), true);
  assert.deepEqual(nextFeedPosition(true, 3, 0), { follow: true, unread: 0 });

  const readingHistory = { scrollTop: 100, scrollHeight: 1_000, clientHeight: 100 };
  assert.equal(isPinnedToBottom(readingHistory), false);
  assert.deepEqual(nextFeedPosition(false, 3, 2), { follow: false, unread: 5 });
  // Two polls of history-reading accumulate rather than replace.
  assert.deepEqual(nextFeedPosition(false, 1, 5), { follow: false, unread: 6 });

  // Coming back to the bottom clears the pill rather than leaving a stale count.
  assert.deepEqual(nextFeedPosition(true, 0, 5), { follow: true, unread: 0 });
});

test("a few pixels of slack still counts as the bottom", () => {
  assert.equal(isPinnedToBottom({ scrollTop: 880, scrollHeight: 1_000, clientHeight: 100 }), true);
  assert.equal(isPinnedToBottom({ scrollTop: 840, scrollHeight: 1_000, clientHeight: 100 }), false);
});

test("a fenced block, a list and prose come back as the three things they are", () => {
  const blocks = messageBlocks(
    [
      "Done. Changed these:",
      "- site/index.html",
      "- site/app.css",
      "",
      "```bash",
      "npm run build",
      "# a # inside the fence is not a heading",
      "```",
      "Report is on my board.",
    ].join("\n"),
  );

  assert.deepEqual(
    blocks.map((block) => block.kind),
    ["text", "list", "code", "text"],
  );
  assert.deepEqual(blocks[1], {
    kind: "list",
    ordered: false,
    start: 1,
    items: [
      { text: "site/index.html", children: [] },
      { text: "site/app.css", children: [] },
    ],
  });
  assert.deepEqual(blocks[2], {
    kind: "code",
    language: "bash",
    text: "npm run build\n# a # inside the fence is not a heading",
  });
  assert.equal(blocks[3].kind === "text" && blocks[3].text, "Report is on my board.");
});

test("a numbered list is ordered, and a fence nobody closed still renders", () => {
  const ordered = messageBlocks("1. first\n2) second");
  assert.deepEqual(ordered, [{
    kind: "list",
    ordered: true,
    start: 1,
    items: [
      { text: "first", children: [] },
      { text: "second", children: [] },
    ],
  }]);

  // Cut off mid-report: the half that arrived is worth reading.
  const cut = messageBlocks("Here:\n```\ndiff --git a b");
  assert.deepEqual(cut, [
    { kind: "text", text: "Here:" },
    { kind: "code", language: "", text: "diff --git a b" },
  ]);

  // Prose with no structure stays exactly one block of exactly its own text.
  assert.deepEqual(messageBlocks("just a sentence"), [
    { kind: "text", text: "just a sentence" },
  ]);
});

test("ordered starts, nested lists, and variable fences keep their Markdown shape", () => {
  assert.deepEqual(messageBlocks("7. parent\n   - child\n   - child two\n8. next"), [{
    kind: "list",
    ordered: true,
    start: 7,
    items: [
      {
        text: "parent",
        children: [{
          kind: "list",
          ordered: false,
          start: 1,
          items: [
            { text: "child", children: [] },
            { text: "child two", children: [] },
          ],
        }],
      },
      { text: "next", children: [] },
    ],
  }]);

  assert.deepEqual(messageBlocks("````md\n``` is content\n````"), [{
    kind: "code",
    language: "md",
    text: "``` is content",
  }]);
  assert.deepEqual(messageBlocks("~~~sh\necho ok\n~~~~"), [{
    kind: "code",
    language: "sh",
    text: "echo ok",
  }]);
});

test("backticks and asterisks split, and backticks win", () => {
  assert.deepEqual(inlineSpans("run `npm test` when **ready**"), [
    { text: "run ", code: false, strong: false },
    { text: "npm test", code: true, strong: false },
    { text: " when ", code: false, strong: false },
    { text: "ready", code: false, strong: true },
  ]);
  // Nothing to split is one span rather than none, so the caller never has to
  // special-case plain text.
  assert.deepEqual(inlineSpans("plain"), [{ text: "plain", code: false, strong: false }]);
  // An unpaired backtick is a character an agent typed, not a broken span.
  assert.deepEqual(inlineSpans("cost is 5` "), [
    { text: "cost is 5` ", code: false, strong: false },
  ]);
});

test("filtering to one agent keeps what it was told as well as what it said", () => {
  const agents = squad();
  const feed = chatFeed(
    [
      message({
        id: "a",
        senderAgentId: "agt_coordinator-1",
        recipientAgentIds: ["agt_builder-2"],
        createdAt: 1,
      }),
      message({
        id: "b",
        senderAgentId: "agt_builder-2",
        recipientAgentIds: ["agt_coordinator-1"],
        createdAt: 2,
      }),
      message({
        id: "c",
        senderAgentId: "agt_scout-1",
        recipientAgentIds: ["agt_reviewer-1"],
        createdAt: 3,
      }),
    ],
    agents,
  );

  const only = filterFeed(feed, "builder-2");
  assert.deepEqual(only.map((entry) => entry.message.id), ["a", "b"]);
  // Two messages that were not adjacent in the whole feed may be adjacent in
  // this one, so grouping is recomputed rather than carried over.
  assert.equal(only[1].continues, false, "a reply was grouped under the message it answered");
  assert.equal(filterFeed(feed, EVERY_AGENT).length, 3);
});

test("a fenced block indented under a list item does not break the list", () => {
  const blocks = messageBlocks(
    "1. First, run the check:\n" +
    "   ```sh\n" +
    "   npx tsc --noEmit\n" +
    "   ```\n" +
    "2. Then read the diff.\n" +
    "3. Then report.",
  );
  const lists = blocks.filter((block) => block.kind === "list");
  // One list of three items, not two lists split by a stray top-level <pre>
  // with the numbering restarting at 1 in the middle.
  assert.equal(lists.length, 1, JSON.stringify(blocks.map((b) => b.kind)));
  assert.equal(lists[0].items.length, 3);
  assert.match(lists[0].items[0].text, /First, run the check/);
  assert.match(lists[0].items[2].text, /Then report/);

  // A fence at the start of its own line is still a code block.
  const fenced = messageBlocks("Here it is:\n```ts\nconst a = 1;\n```");
  assert.ok(fenced.some((block) => block.kind === "code"));
});

test("a body that arrived as a payload is read as sentences", () => {
  // What a model writes when it has just written four envelopes and forgets
  // the fifth body is meant for a person.
  const object = readableBody(
    '{"toolName":"grep","filesChanged":["src/a.ts","src/b.ts"],"passed":true}',
  );
  assert.match(object, /tool name/, object);
  assert.match(object, /grep/, object);
  assert.match(object, /2 items/, object);
  assert.doesNotMatch(object, /[{}"]/, "the braces and quotes survived into the feed");

  const list = readableBody('[{"file":"a.ts"},{"file":"b.ts"}]');
  assert.match(list, /^1\. file/m, list);

  // Everything an agent is actually asked to write passes through untouched:
  // prose, Markdown, a fenced diff, and JSON that is quoted inside prose.
  for (const prose of [
    "builder-1 — take task 1. Done means the file exists.",
    "Here is the fix:\n```ts\nconst a = 1;\n```",
    '- **done** — yes\n- the payload was `{"a":1}`',
    "{ this is not json, it just starts with a brace",
  ]) {
    assert.equal(readableBody(prose), prose, prose);
  }
});
