/**
 * The Agent tab's roster and chat list, and the preferences that survive a
 * restart.
 *
 * An agent is the thing you create once and return to: a name, a provider
 * (a detected CLI), and the model and effort it starts under. A chat is one
 * conversation with an agent, and always names the agent it belongs to. Both
 * Agent profiles currently persist in localStorage. Conversation metadata is
 * authored by Rust and localStorage is only a compatibility cache for richer
 * renderer-only transcript cards.
 *
 * Pure logic with storage injected, so it can be unit tested with `node --test`.
 */

import type { ChatTranscript } from "./chatEvents.ts";
import type { KeyValueStore } from "./viewMode.ts";
import type { AgentPersonaId } from "./agentPersonas.ts";

const AGENTS_KEY = "proofstack.agents";
const ACTIVE_AGENT_KEY = "proofstack.agentActive";
const CHATS_KEY = "proofstack.agentChats";
const ACTIVE_KEY = "proofstack.agentActiveChat";
const DEFAULTS_KEY = "proofstack.agentDefaults";
const MEMORY_KEY = "proofstack.agentMemory";
let idSequence = 0;

/** One created agent: the setup flow's answer, saved. */
export interface AgentRecord {
  id: string;
  /** The name the setup gave it, shown in the sidebar and the page head. */
  name: string;
  /** Chosen character, kept stable across renames and restored conversations. */
  personaId?: AgentPersonaId;
  /** The runtime id it talks through, e.g. `claude-code`. */
  providerId: string;
  /** Catalog model alias, or "" for the CLI's own default. */
  modelId: string;
  /** A documented effort level, or "" for the CLI's own default. */
  effort: string;
  /** Optional standing brief applied to every new chat. */
  brief?: string;
  /** Agent-specific notes learned or supplied after setup. */
  memory?: string;
  /**
   * Whether this agent may use computer use when the host setting is on.
   * Undefined inherits the global setting (treated as allowed).
   */
  computerUse?: boolean;
  /** Milliseconds since the Unix epoch. */
  createdAt: number;
  updatedAt: number;
}

/** One conversation with an agent. Never holds transcript text. */
export interface AgentChat {
  /** Canonical Rust conversation id shared by desktop and mobile. */
  id: string;
  /** Safe provider-event routing key. It is not a second conversation id. */
  chatKey: string;
  /** The agent this conversation belongs to. */
  agentId: string;
  /** Derived from the first message; renamed only by derivation. */
  title: string;
  /** The runtime id the chat was created with, e.g. `claude-code`. */
  providerId: string;
  /** Catalog model alias, or "" for the CLI's own default. */
  modelId: string;
  /** A documented effort level, or "" for the CLI's own default. */
  effort: string;
  /** Milliseconds since the Unix epoch. */
  createdAt: number;
  updatedAt: number;
  /** The live session carrying the transcript, when one is running. */
  sessionId: string | null;
  /** Turns the chat has sent, across every app session. Never transcript text. */
  messageCount: number;
  /** Canonical host execution state. */
  status?: "idle" | "running" | "completed" | "failed" | "cancelled";
  /** The bounded transcript snapshot restored when the app opens again. */
  transcript?: ChatTranscript;
}

export interface AgentDefaults {
  providerId: string | null;
  modelId: string;
  effort: string;
}

/** A fresh chat's id: unique enough, sortable, and free of meaning. */
export function newChatId(now = Date.now()): string {
  idSequence = (idSequence + 1) % 1_000_000;
  return `chat-${now.toString(36)}-${idSequence.toString(36)}`;
}

export function conversationIdForChatKey(chatKey: string): string {
  return `acv_${chatKey}`;
}

/** A fresh agent's id, same shape as a chat's. */
export function newAgentId(now = Date.now()): string {
  idSequence = (idSequence + 1) % 1_000_000;
  return `agent-${now.toString(36)}-${idSequence.toString(36)}`;
}

/* --- the agent roster --- */

function readAgents(store: KeyValueStore): AgentRecord[] {
  try {
    const raw = store.getItem(AGENTS_KEY);
    if (raw === null) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (entry): entry is AgentRecord =>
        typeof entry === "object" &&
        entry !== null &&
        typeof (entry as AgentRecord).id === "string" &&
        typeof (entry as AgentRecord).name === "string" &&
        typeof (entry as AgentRecord).providerId === "string",
    );
  } catch {
    return [];
  }
}

/** Oldest first, so the sidebar reads in the order the agents were made. */
export function loadAgents(store: KeyValueStore): AgentRecord[] {
  const legacyMemory = loadMemory(store);
  return readAgents(store)
    .map((agent) =>
      typeof agent.memory === "string" || legacyMemory.length === 0
        ? agent
        : { ...agent, memory: legacyMemory },
    )
    .sort((a, b) => a.createdAt - b.createdAt);
}

export function saveAgents(store: KeyValueStore, agents: AgentRecord[]): void {
  try {
    store.setItem(AGENTS_KEY, JSON.stringify(agents));
  } catch {
    // A full or unavailable store loses the roster, never a running session.
  }
}

export function loadActiveAgentId(store: KeyValueStore): string | null {
  try {
    const value = store.getItem(ACTIVE_AGENT_KEY);
    return typeof value === "string" && value.length > 0 ? value : null;
  } catch {
    return null;
  }
}

export function saveActiveAgentId(
  store: KeyValueStore,
  id: string | null,
): void {
  try {
    if (id === null) store.removeItem(ACTIVE_AGENT_KEY);
    else store.setItem(ACTIVE_AGENT_KEY, id);
  } catch {
    // Losing the pointer lands on the first agent, which is survivable.
  }
}

/** The roster after one agent is deleted. */
export function withoutAgent(agents: AgentRecord[], id: string): AgentRecord[] {
  return agents.filter((agent) => agent.id !== id);
}

/** The chats that remain after deleting one saved agent. */
export function withoutAgentChats(chats: AgentChat[], agentId: string): AgentChat[] {
  return chats.filter((chat) => chat.agentId !== agentId);
}

/** One agent's chats, newest first — the inner rail's whole list. */
export function chatsForAgent(
  chats: AgentChat[],
  agentId: string,
): AgentChat[] {
  return chats
    .filter((chat) => chat.agentId === agentId)
    .sort((a, b) => b.updatedAt - a.updatedAt);
}

/* --- the chat list --- */

/** The list title for a chat: its first words, never the raw prompt. */
export function titleFromMessage(text: string): string {
  const firstLine = text.trim().split("\n")[0] ?? "";
  const condensed = firstLine.replace(/\s+/g, " ").trim();
  if (condensed.length === 0) return "New chat";
  return condensed.length > 48 ? `${condensed.slice(0, 48)}…` : condensed;
}

function readList(store: KeyValueStore): AgentChat[] {
  try {
    const raw = store.getItem(CHATS_KEY);
    if (raw === null) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (entry): entry is AgentChat =>
        typeof entry === "object" &&
        entry !== null &&
        typeof (entry as AgentChat).id === "string" &&
        typeof (entry as AgentChat).providerId === "string",
    ).map((entry) => {
      const legacyId = entry.id;
      const storedKey = (entry as Partial<AgentChat>).chatKey;
      const chatKey = typeof storedKey === "string" && storedKey.length > 0
        ? storedKey
        : legacyId.startsWith("acv_")
          ? legacyId.slice("acv_".length)
          : legacyId;
      return {
        ...entry,
        id: legacyId.startsWith("acv_")
          ? legacyId
          : conversationIdForChatKey(chatKey),
        chatKey,
      };
    });
  } catch {
    return [];
  }
}

function writeList(store: KeyValueStore, chats: AgentChat[]): void {
  try {
    store.setItem(CHATS_KEY, JSON.stringify(chats));
  } catch {
    // A full or unavailable store loses the list, never a running session.
  }
}

/** Newest first, by the moment each was last touched. */
export function loadChats(store: KeyValueStore): AgentChat[] {
  return readList(store).sort((a, b) => b.updatedAt - a.updatedAt);
}

export function saveChats(store: KeyValueStore, chats: AgentChat[]): void {
  writeList(store, chats);
}

export function loadActiveChatId(store: KeyValueStore): string | null {
  try {
    const value = store.getItem(ACTIVE_KEY);
    if (typeof value !== "string" || value.length === 0) return null;
    return value.startsWith("acv_") ? value : conversationIdForChatKey(value);
  } catch {
    return null;
  }
}

export function saveActiveChatId(store: KeyValueStore, id: string | null): void {
  try {
    if (id === null) store.removeItem(ACTIVE_KEY);
    else store.setItem(ACTIVE_KEY, id);
  } catch {
    // Losing the pointer lands on the newest chat, which is survivable.
  }
}

export function loadDefaults(store: KeyValueStore): AgentDefaults {
  try {
    const raw = store.getItem(DEFAULTS_KEY);
    if (raw === null) return { providerId: null, modelId: "", effort: "" };
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) {
      return { providerId: null, modelId: "", effort: "" };
    }
    const record = parsed as Partial<AgentDefaults>;
    return {
      providerId:
        typeof record.providerId === "string" ? record.providerId : null,
      modelId: typeof record.modelId === "string" ? record.modelId : "",
      effort: typeof record.effort === "string" ? record.effort : "",
    };
  } catch {
    return { providerId: null, modelId: "", effort: "" };
  }
}

export function saveDefaults(
  store: KeyValueStore,
  defaults: AgentDefaults,
): void {
  try {
    store.setItem(DEFAULTS_KEY, JSON.stringify(defaults));
  } catch {
    // Losing the defaults falls back to the first ready provider.
  }
}

/** The standing instructions every new chat carries, one per line. */
export function loadMemory(store: KeyValueStore): string {
  try {
    return store.getItem(MEMORY_KEY) ?? "";
  } catch {
    return "";
  }
}

export function saveMemory(store: KeyValueStore, memory: string): void {
  try {
    store.setItem(MEMORY_KEY, memory);
  } catch {
    // Losing memory loses a convenience, not a session.
  }
}

const RESPONSE_STYLE = [
  "FlagForge AI response style (do not mention this brief):",
  "- Lead with the direct answer or takeaway in one or two sentences.",
  "- Organize useful detail under short Markdown headings; use bullets for steps, tables for comparisons, and blockquotes for important caveats.",
  "- Keep paragraphs short and put code in labeled fenced blocks.",
  "- When explaining a flow, hierarchy, or layout, add a compact fenced ascii diagram only when it genuinely clarifies the answer; skip decorative art.",
].join("\n");

/**
 * The first prompt of a new chat, as the agent receives it.
 *
 * Memory rides in as a preamble above the user's own words, clearly marked,
 * so the agent can honour standing instructions without the user repeating
 * them. Every new chat also gets the product's response presentation brief.
 */
export function composeFirstMessage(
  memory: string,
  text: string,
  pluginContext = "",
): string {
  const standing = memory.trim();
  const preamble = standing.length > 0
    ? `Standing instructions I keep for every chat:\n${standing}`
    : "";
  return [RESPONSE_STYLE, pluginContext.trim(), preamble, text]
    .filter((part) => part.length > 0)
    .join("\n\n");
}

/**
 * Creates the chat record a send lands in.
 *
 * A brand-new chat takes its title from the message and the agent it was
 * started under; an existing chat keeps both however many turns follow.
 * `updatedAt` moves either way, which is what orders the list.
 */
export function chatAfterSend(
  chat: AgentChat | null,
  id: string,
  providerId: string,
  modelId: string,
  effort: string,
  text: string,
  now = Date.now(),
  agentId = "",
): AgentChat {
  if (chat === null) {
    return {
      id: conversationIdForChatKey(id),
      chatKey: id,
      agentId,
      title: titleFromMessage(text),
      providerId,
      modelId,
      effort,
      createdAt: now,
      updatedAt: now,
      sessionId: null,
      messageCount: 1,
    };
  }
  return {
    ...chat,
    agentId: chat.agentId || agentId,
    providerId,
    modelId,
    effort,
    updatedAt: now,
    messageCount: chat.messageCount + 1,
  };
}

export interface CanonicalConversationSummary {
  id: string;
  chatKey: string;
  agentId: string | null;
  providerId: string;
  modelId: string | null;
  effort: string | null;
  providerSessionId: string | null;
  status: "idle" | "running" | "completed" | "failed" | "cancelled";
  title: string;
  messageCount: number;
  createdAt: number;
  updatedAt: number;
}

export interface CanonicalConversationHistory {
  status: string;
  lastError: string | null;
  historyTruncated: boolean;
  messages: Array<{
    id: string;
    role: "user" | "assistant" | "system";
    content: string;
    createdAt: number;
  }>;
}

/**
 * Reconciles the renderer cache with the Rust authority.
 *
 * Canonical metadata wins unless the renderer has a newer model/effort choice
 * that has not reached Rust yet. Without that small conflict rule, selecting a
 * model in an existing chat is immediately undone by the reconciliation read
 * kicked off by the same local update. A cached transcript is retained only as
 * a presentation enhancement because it can contain bounded tool cards Rust did
 * not historically persist. Headless-provider cache rows missing from Rust are
 * removed; resident/custom providers stay until they join the canonical store.
 */
export function mergeCanonicalChats(
  cached: AgentChat[],
  canonical: CanonicalConversationSummary[],
): AgentChat[] {
  const cachedById = new Map(cached.map((chat) => [chat.id, chat]));
  const seen = new Set<string>();
  const merged: AgentChat[] = [];
  for (const chat of canonical) {
    if (seen.has(chat.id)) continue;
    seen.add(chat.id);
    const local = cachedById.get(chat.id);
    const localPreferencesAreNewer =
      local !== undefined && local.updatedAt > chat.updatedAt;
    merged.push({
      id: chat.id,
      chatKey: chat.chatKey,
      agentId: chat.agentId ?? local?.agentId ?? "",
      title: chat.title,
      providerId: chat.providerId,
      modelId: localPreferencesAreNewer ? local.modelId : chat.modelId ?? "",
      effort: localPreferencesAreNewer ? local.effort : chat.effort ?? "",
      createdAt: chat.createdAt,
      updatedAt: Math.max(chat.updatedAt, local?.updatedAt ?? 0),
      sessionId: chat.providerSessionId,
      messageCount: chat.messageCount,
      status: chat.status,
      transcript: local?.transcript,
    });
  }
  for (const local of cached) {
    if (seen.has(local.id)) continue;
    const canonicalProvider = local.providerId === "codex-cli" || local.providerId === "opencode";
    if (canonicalProvider && local.transcript?.working !== true) continue;
    seen.add(local.id);
    merged.push(local);
  }
  return merged.sort(
    (left, right) => right.updatedAt - left.updatedAt || left.id.localeCompare(right.id),
  );
}

function textEvents(transcript: ChatTranscript): Array<{ role: "user" | "assistant"; content: string }> {
  return transcript.events.flatMap<{ role: "user" | "assistant"; content: string }>((event) => {
    if (event.kind === "user") return [{ role: "user" as const, content: event.text }];
    if (event.kind === "assistant") return [{ role: "assistant" as const, content: event.text }];
    return [];
  });
}

/** Projects bounded canonical history while preserving matching local tool cards. */
export function transcriptFromCanonicalHistory(
  history: CanonicalConversationHistory,
  model: string | null,
  cached?: ChatTranscript,
): ChatTranscript {
  const messages = [...history.messages].sort(
    (left, right) => left.createdAt - right.createdAt || left.id.localeCompare(right.id),
  );
  const canonicalText = messages
    .filter((message) => message.role !== "system")
    .map((message) => ({ role: message.role as "user" | "assistant", content: message.content }));
  const cachedText = cached === undefined ? [] : textEvents(cached);
  const cacheIsPrefix = cached !== undefined && cachedText.every(
    (entry, index) =>
      canonicalText[index]?.role === entry.role && canonicalText[index]?.content === entry.content,
  );

  let nextId = cached === undefined ? 1 : Math.max(0, ...cached.events.map((event) => event.id)) + 1;
  const events: ChatTranscript["events"] = cacheIsPrefix
    ? [...cached.events]
    : messages.map((message) => {
        const id = nextId++;
        if (message.role === "user") {
          return { kind: "user" as const, id, text: message.content, slashCommands: [] };
        }
        if (message.role === "assistant") {
          return { kind: "assistant" as const, id, text: message.content, streaming: false };
        }
        return { kind: "raw" as const, id, text: message.content };
      });
  if (cacheIsPrefix) {
    for (const message of canonicalText.slice(cachedText.length)) {
      if (message.role === "user") {
        events.push({ kind: "user", id: nextId++, text: message.content, slashCommands: [] });
      } else {
        events.push({ kind: "assistant", id: nextId++, text: message.content, streaming: false });
      }
    }
  }
  if (history.historyTruncated) {
    events.unshift({
      kind: "raw",
      id: nextId++,
      text: "Earlier messages are not loaded on this device.",
    });
  }
  if (history.lastError !== null && !events.some(
    (event) => event.kind === "error" && event.text === history.lastError,
  )) {
    events.push({ kind: "error", id: nextId++, text: history.lastError });
  }
  return {
    events,
    working: history.status === "running",
    ready: true,
    model,
    structured: true,
    usage: cached?.usage ?? null,
    usageHistory: cached?.usageHistory,
  };
}

/** The chat list after one chat is deleted. */
export function withoutChat(chats: AgentChat[], id: string): AgentChat[] {
  return chats.filter((chat) => chat.id !== id);
}

/** Relative time for the chat list, in the style the rest of the app uses. */
export function relativeTime(at: number, now = Date.now()): string {
  const seconds = Math.max(0, Math.floor((now - at) / 1000));
  if (seconds < 60) return "just now";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h`;
  const days = Math.floor(hours / 24);
  if (days < 7) return `${days}d`;
  return new Date(at).toLocaleDateString();
}
