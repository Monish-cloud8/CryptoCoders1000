import assert from "node:assert/strict";
import { test } from "node:test";
import {
  chatAfterSend,
  chatsForAgent,
  composeFirstMessage,
  loadActiveAgentId,
  loadActiveChatId,
  loadAgents,
  loadChats,
  loadDefaults,
  loadMemory,
  mergeCanonicalChats,
  newAgentId,
  newChatId,
  relativeTime,
  saveActiveAgentId,
  saveActiveChatId,
  saveAgents,
  saveChats,
  saveDefaults,
  saveMemory,
  titleFromMessage,
  transcriptFromCanonicalHistory,
  withoutAgent,
  withoutAgentChats,
  withoutChat,
  type AgentChat,
  type AgentRecord,
} from "./agentChats.ts";

/** The smallest possible KeyValueStore: a Map with the two methods used. */
function memoryStore(): {
  getItem: (key: string) => string | null;
  setItem: (key: string, value: string) => void;
  removeItem: (key: string) => void;
} {
  const map = new Map<string, string>();
  return {
    getItem: (key) => map.get(key) ?? null,
    setItem: (key, value) => void map.set(key, value),
    removeItem: (key) => void map.delete(key),
  };
}

const sample: AgentChat = {
  id: "acv_chat-1",
  chatKey: "chat-1",
  agentId: "agent-1",
  title: "New chat",
  providerId: "claude-code",
  modelId: "opus",
  effort: "high",
  createdAt: 1000,
  updatedAt: 1000,
  sessionId: null,
  messageCount: 0,
  transcript: {
    events: [{ kind: "user", id: 1, text: "Keep this", slashCommands: [] }],
    working: false,
    ready: true,
    model: "opus",
    structured: true,
    usage: null,
  },
};

const sampleAgent: AgentRecord = {
  id: "agent-1",
  name: "Scout",
  providerId: "claude-code",
  modelId: "opus",
  effort: "high",
  createdAt: 1000,
  updatedAt: 1000,
};

test("titles condense the first line and clamp to a sane width", () => {
  assert.equal(titleFromMessage("  fix the login bug  "), "fix the login bug");
  assert.equal(titleFromMessage("line one\nline two"), "line one");
  assert.equal(titleFromMessage(""), "New chat");
  const long = "a".repeat(80);
  assert.equal(titleFromMessage(long).length, 49);
  assert.ok(titleFromMessage(long).endsWith("…"));
});

test("chats round trip through the store, newest first", () => {
  const store = memoryStore();
  const newer = { ...sample, id: "acv_chat-2", chatKey: "chat-2", updatedAt: 2000 };
  saveChats(store, [sample, newer]);
  assert.deepEqual(
    loadChats(store).map((chat) => chat.id),
    ["acv_chat-2", "acv_chat-1"],
  );
  assert.equal(loadChats(store)[0].transcript?.events[0]?.kind, "user");
});

test("a corrupt or missing list reads as empty, never throws", () => {
  const store = memoryStore();
  store.setItem("proofstack.agentChats", "{not json");
  assert.deepEqual(loadChats(store), []);
  assert.deepEqual(loadChats(memoryStore()), []);
});

test("a new profile has no agents, chats, or selected history", () => {
  const store = memoryStore();
  assert.deepEqual(loadAgents(store), []);
  assert.deepEqual(loadChats(store), []);
  assert.equal(loadActiveAgentId(store), null);
  assert.equal(loadActiveChatId(store), null);
});

test("the active chat id survives a restart and clears to null", () => {
  const store = memoryStore();
  assert.equal(loadActiveChatId(store), null);
  saveActiveChatId(store, "chat-1");
  assert.equal(loadActiveChatId(store), "acv_chat-1");
  saveActiveChatId(store, null);
  assert.equal(loadActiveChatId(store), null);
});

test("defaults round trip and fall back to empty choices", () => {
  const store = memoryStore();
  assert.deepEqual(loadDefaults(store), {
    providerId: null,
    modelId: "",
    effort: "",
  });
  saveDefaults(store, { providerId: "kimi-cli", modelId: "", effort: "low" });
  assert.deepEqual(loadDefaults(store), {
    providerId: "kimi-cli",
    modelId: "",
    effort: "low",
  });
  store.setItem("proofstack.agentDefaults", "nonsense");
  assert.deepEqual(loadDefaults(store), {
    providerId: null,
    modelId: "",
    effort: "",
  });
});

test("memory round trips", () => {
  const store = memoryStore();
  assert.equal(loadMemory(store), "");
  saveMemory(store, "Prefer pnpm. Never touch the migrations folder.");
  assert.equal(loadMemory(store), "Prefer pnpm. Never touch the migrations folder.");
});

test("legacy shared memory migrates into each agent record", () => {
  const store = memoryStore();
  saveAgents(store, [sampleAgent, { ...sampleAgent, id: "agent-2" }]);
  saveMemory(store, "Prefer pnpm.");

  assert.deepEqual(
    loadAgents(store).map((agent) => agent.memory),
    ["Prefer pnpm.", "Prefer pnpm."],
  );

  saveAgents(store, [
    { ...sampleAgent, memory: "Use npm." },
    { ...sampleAgent, id: "agent-2", memory: "" },
  ]);
  assert.deepEqual(
    loadAgents(store).map((agent) => agent.memory),
    ["Use npm.", ""],
  );
});

test("the first message carries memory as a marked preamble", () => {
  assert.equal(
    composeFirstMessage("", "draw a moon"),
    [
      "FlagForge AI response style (do not mention this brief):",
      "- Lead with the direct answer or takeaway in one or two sentences.",
      "- Organize useful detail under short Markdown headings; use bullets for steps, tables for comparisons, and blockquotes for important caveats.",
      "- Keep paragraphs short and put code in labeled fenced blocks.",
      "- When explaining a flow, hierarchy, or layout, add a compact fenced ascii diagram only when it genuinely clarifies the answer; skip decorative art.",
      "",
      "draw a moon",
    ].join("\n"),
  );
  assert.equal(
    composeFirstMessage("Use pnpm", "draw a moon"),
    [
      "FlagForge AI response style (do not mention this brief):",
      "- Lead with the direct answer or takeaway in one or two sentences.",
      "- Organize useful detail under short Markdown headings; use bullets for steps, tables for comparisons, and blockquotes for important caveats.",
      "- Keep paragraphs short and put code in labeled fenced blocks.",
      "- When explaining a flow, hierarchy, or layout, add a compact fenced ascii diagram only when it genuinely clarifies the answer; skip decorative art.",
      "",
      "Standing instructions I keep for every chat:",
      "Use pnpm",
      "",
      "draw a moon",
    ].join("\n"),
  );
});

test("the first message carries authoritative plugin context", () => {
  const message = composeFirstMessage(
    "",
    "are you connected to X?",
    "FlagForge AI plugin context (authoritative for this chat):\nConnected FlagForge AI plugins provisioned for this Agent: X (@x).",
  );
  assert.match(message, /FlagForge AI plugin context \(authoritative for this chat\):/);
  assert.match(message, /X \(@x\)/);
  assert.match(message, /are you connected to X\?/);
});

test("a send creates a titled chat; later sends only move it", () => {
  const created = chatAfterSend(
    null,
    "chat-9",
    "claude-code",
    "opus",
    "high",
    "Generate a moon image",
    5000,
  );
  assert.equal(created.id, "acv_chat-9");
  assert.equal(created.title, "Generate a moon image");
  assert.equal(created.createdAt, 5000);
  assert.equal(created.messageCount, 1);

  const touched = chatAfterSend(
    created,
    "chat-9",
    "claude-code",
    "sonnet",
    "",
    "and a second thing",
    9000,
  );
  assert.equal(touched.title, "Generate a moon image");
  assert.equal(touched.modelId, "sonnet");
  assert.equal(touched.updatedAt, 9000);
  assert.equal(touched.messageCount, 2);
});

test("deleting removes only its own chat", () => {
  assert.deepEqual(
    withoutChat([sample, { ...sample, id: "acv_chat-2", chatKey: "chat-2" }], "acv_chat-1").map(
      (chat) => chat.id,
    ),
    ["acv_chat-2"],
  );
});

test("relative time stays honest and small", () => {
  const now = Date.now();
  assert.equal(relativeTime(now - 5_000, now), "just now");
  assert.equal(relativeTime(now - 5 * 60_000, now), "5m");
  assert.equal(relativeTime(now - 3 * 3_600_000, now), "3h");
  assert.equal(relativeTime(now - 2 * 86_400_000, now), "2d");
});

test("chat ids are unique enough across a burst", () => {
  const ids = new Set(Array.from({ length: 200 }, () => newChatId()));
  assert.equal(ids.size, 200);
});

/* --- the agent roster --- */

test("agents round trip through the store, oldest first", () => {
  const store = memoryStore();
  const older = { ...sampleAgent, id: "agent-0", createdAt: 500 };
  saveAgents(store, [sampleAgent, older]);
  assert.deepEqual(
    loadAgents(store).map((agent) => agent.id),
    ["agent-0", "agent-1"],
  );
});

test("a corrupt or missing roster reads as empty, never throws", () => {
  const store = memoryStore();
  store.setItem("proofstack.agents", "{not json");
  assert.deepEqual(loadAgents(store), []);
  assert.deepEqual(loadAgents(memoryStore()), []);
});

test("the active agent id survives a restart and clears to null", () => {
  const store = memoryStore();
  assert.equal(loadActiveAgentId(store), null);
  saveActiveAgentId(store, "agent-1");
  assert.equal(loadActiveAgentId(store), "agent-1");
  saveActiveAgentId(store, null);
  assert.equal(loadActiveAgentId(store), null);
});

test("deleting removes only its own agent", () => {
  assert.deepEqual(
    withoutAgent([sampleAgent, { ...sampleAgent, id: "agent-2" }], "agent-1").map(
      (agent) => agent.id,
    ),
    ["agent-2"],
  );
});

test("deleting an agent removes only that agent's chats", () => {
  const theirs = { ...sample, id: "chat-2", agentId: "agent-2" };
  assert.deepEqual(
    withoutAgentChats([sample, theirs], "agent-1").map((chat) => chat.id),
    ["chat-2"],
  );
});

test("an agent's chats come back newest first, and only its own", () => {
  const mine = { ...sample, id: "acv_chat-2", chatKey: "chat-2", updatedAt: 3000 };
  const theirs: AgentChat = {
    ...sample,
    id: "acv_chat-3",
    chatKey: "chat-3",
    agentId: "agent-2",
    updatedAt: 4000,
  };
  const chats = [sample, mine, theirs];
  assert.deepEqual(
    chatsForAgent(chats, "agent-1").map((chat) => chat.id),
    ["acv_chat-2", "acv_chat-1"],
  );
  assert.deepEqual(chatsForAgent(chats, "agent-missing"), []);
});

test("agent ids are unique enough across a burst", () => {
  const ids = new Set(Array.from({ length: 200 }, () => newAgentId()));
  assert.equal(ids.size, 200);
});

test("a new send stamps the agent it was started under; an old chat keeps its own", () => {
  const created = chatAfterSend(
    null,
    "chat-9",
    "claude-code",
    "opus",
    "high",
    "Generate a moon image",
    5000,
    "agent-7",
  );
  assert.equal(created.agentId, "agent-7");

  const legacy: AgentChat = { ...created, agentId: "" };
  const adopted = chatAfterSend(
    legacy,
    "chat-9",
    "claude-code",
    "opus",
    "high",
    "second turn",
    6000,
    "agent-7",
  );
  assert.equal(adopted.agentId, "agent-7");
});

test("legacy cached ids migrate to the canonical Rust identity", () => {
  const store = memoryStore();
  store.setItem("proofstack.agentChats", JSON.stringify([{ ...sample, id: "chat-1", chatKey: undefined }]));
  saveActiveChatId(store, "chat-1");

  assert.equal(loadChats(store)[0]?.id, "acv_chat-1");
  assert.equal(loadChats(store)[0]?.chatKey, "chat-1");
  assert.equal(loadActiveChatId(store), "acv_chat-1");
});

test("canonical conversations win metadata and add mobile-only work once", () => {
  const canonical = [{
    id: "acv_mobile_123",
    chatKey: "mobile_123",
    agentId: "agent-1",
    providerId: "codex-cli",
    modelId: "gpt-5.6-codex",
    effort: "high",
    providerSessionId: "thread-1",
    status: "completed" as const,
    title: "Created on iPhone",
    messageCount: 2,
    createdAt: 2000,
    updatedAt: 3000,
  }];

  const merged = mergeCanonicalChats([sample], canonical);
  assert.deepEqual(merged.map((chat) => chat.id), ["acv_mobile_123", "acv_chat-1"]);
  assert.equal(merged[0]?.title, "Created on iPhone");
  assert.equal(merged[0]?.sessionId, "thread-1");

  const again = mergeCanonicalChats(merged, [...canonical, canonical[0]]);
  assert.equal(again.filter((chat) => chat.id === "acv_mobile_123").length, 1);
  assert.equal(chatsForAgent(again, "agent-1").some((chat) => chat.id === "acv_mobile_123"), true);
});

test("a newer local model choice survives canonical reconciliation", () => {
  const merged = mergeCanonicalChats(
    [{ ...sample, modelId: "sonnet", effort: "medium", updatedAt: 4000 }],
    [{
      id: sample.id,
      chatKey: sample.chatKey,
      agentId: sample.agentId,
      providerId: sample.providerId,
      modelId: "opus",
      effort: "high",
      providerSessionId: "ses-1",
      status: "completed",
      title: sample.title,
      messageCount: 2,
      createdAt: sample.createdAt,
      updatedAt: 3000,
    }],
  );

  assert.equal(merged[0]?.modelId, "sonnet");
  assert.equal(merged[0]?.effort, "medium");
  assert.equal(merged[0]?.updatedAt, 4000);
});

test("canonical history appends to matching cached text without losing tool cards", () => {
  const transcript = transcriptFromCanonicalHistory(
    {
      status: "completed",
      lastError: null,
      historyTruncated: false,
      messages: [
        { id: "1", role: "user", content: "Keep this", createdAt: 1 },
        { id: "2", role: "assistant", content: "Done", createdAt: 2 },
      ],
    },
    "opus",
    {
      ...sample.transcript!,
      events: [
        ...sample.transcript!.events,
        { kind: "tools", id: 2, calls: [] },
      ],
    },
  );
  assert.deepEqual(transcript.events.map((event) => event.kind), ["user", "tools", "assistant"]);
  assert.equal(transcript.working, false);
});
