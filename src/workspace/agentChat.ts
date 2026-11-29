/** Native Agent-mode transcripts for headless, one-process-per-turn CLIs. */

import { useSyncExternalStore } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  appendUsageHistory,
  splitSlashCommands,
  type ChatTranscript,
  type ChatUsageHistoryEntry,
  type ChatUsage,
  type SkillTurnMetadata,
  type SessionEvent,
  type ToolCall,
  type ToolCategory,
  isComputerUseTool,
} from "./chatEvents.ts";
import { OpencodeStreamParser } from "./opencodeChat.ts";

export interface AgentChatEventPayload {
  chatKey: string;
  providerId: string;
  line: string;
}

export interface AgentChatDonePayload {
  chatKey: string;
  providerId: string;
  exitCode: number;
  sessionId: string | null;
  error: string | null;
}

export interface AgentTurnTranscript extends ChatTranscript {
  sessionId: string | null;
  error: string | null;
}

interface TurnParser {
  feed(line: string): boolean;
  pushUser(
    text: string,
    meta?: {
      autoAccept?: boolean;
      mode?: "build" | "plan";
      effort?: string;
      model?: string;
      skill?: SkillTurnMetadata;
    },
  ): void;
  beginTurn(): void;
  finishTurn(sessionId: string | null, exitCode: number, error: string | null): void;
  failTurn(message: string): void;
  snapshot(): AgentTurnTranscript;
}

const MAX_EVENTS = 600;
const MAX_RESULT_CHARS = 4_000;

function asRecord(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null
    ? (value as Record<string, unknown>)
    : {};
}

function asString(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

function asNumber(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function resultText(value: unknown): string | null {
  if (typeof value === "string") return value;
  if (value === null || value === undefined) return null;
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

function firstLine(text: string, limit = 160): string {
  const line = text.split("\n")[0] ?? "";
  return line.length > limit ? `${line.slice(0, limit - 1)}…` : line;
}

function category(type: string): ToolCategory {
  if (type === "command_execution") return "command";
  if (type === "file_change") return "edit";
  if (type === "web_search") return "web";
  if (type === "computer_call" || type === "computer use") return "computer";
  if (isComputerUseTool(type)) return "computer";
  return "other";
}

/** Pure parser for `codex exec --json` JSONL events. */
export class CodexStreamParser implements TurnParser {
  private events: SessionEvent[] = [];
  private nextId = 1;
  private working = false;
  private usage: ChatUsage | null = null;
  private usageHistory: ChatUsageHistoryEntry[] = [];
  private sessionId: string | null = null;
  private error: string | null = null;
  private cached: AgentTurnTranscript | null = null;

  constructor(initial?: AgentTurnTranscript) {
    if (initial === undefined) return;
    this.events = initial.events.map((event) =>
      event.kind === "assistant" ? { ...event, streaming: false } : event,
    );
    this.nextId = Math.max(0, ...this.events.map((event) => event.id)) + 1;
    this.usage = initial.usage;
    this.usageHistory = initial.usageHistory?.slice() ?? [];
    this.sessionId = initial.sessionId;
    this.error = initial.error;
  }

  feed(line: string): boolean {
    const trimmed = line.trim();
    if (trimmed.length === 0) return false;
    let parsed: unknown;
    try {
      parsed = JSON.parse(trimmed);
    } catch {
      return this.pushRaw(trimmed);
    }
    const message = asRecord(parsed);
    const type = asString(message.type) ?? "";
    switch (type) {
      case "thread.started": {
        const sessionId = asString(message.thread_id);
        if (sessionId !== null) this.sessionId = sessionId;
        this.cached = null;
        return sessionId !== null;
      }
      case "turn.started":
        this.working = true;
        this.cached = null;
        return true;
      case "item.completed":
        return this.consumeItem(asRecord(message.item));
      case "turn.completed": {
        const usage = asRecord(message.usage);
        const reading: ChatUsage = {
          inputTokens: asNumber(usage.input_tokens),
          outputTokens: asNumber(usage.output_tokens),
          cachedInputTokens: asNumber(usage.cached_input_tokens),
          costUsd: null,
        };
        this.usage = reading;
        if (Object.values(reading).some((value) => value !== null)) {
          this.usageHistory = appendUsageHistory(this.usageHistory, reading);
        }
        this.working = false;
        this.cached = null;
        return true;
      }
      case "turn.failed":
      case "error": {
        const detail = asRecord(message.error);
        const text =
          asString(message.message) ??
          asString(detail.message) ??
          "The Codex turn failed.";
        this.error = text;
        this.push({ kind: "error", id: this.nextId++, text });
        return true;
      }
      default:
        return false;
    }
  }

  pushUser(
    text: string,
    meta?: {
      autoAccept?: boolean;
      mode?: "build" | "plan";
      effort?: string;
      model?: string;
      skill?: SkillTurnMetadata;
    },
  ): void {
    const { slashCommands, body } = splitSlashCommands(text);
    this.push({
      kind: "user",
      id: this.nextId++,
      text: body.length > 0 ? body : text,
      slashCommands,
      autoAccept: meta?.autoAccept,
      mode: meta?.mode,
      effort: meta?.effort,
      model: meta?.model,
      skill: meta?.skill,
    });
  }

  beginTurn(): void {
    this.working = true;
    this.error = null;
    this.cached = null;
  }

  finishTurn(sessionId: string | null, exitCode: number, error: string | null): void {
    this.working = false;
    if (sessionId !== null) this.sessionId = sessionId;
    if (exitCode !== 0) {
      const text = error ?? "The Codex turn ended without a result.";
      this.error = text;
      this.push({ kind: "error", id: this.nextId++, text });
    } else {
      this.error = null;
    }
    this.cached = null;
  }

  failTurn(message: string): void {
    this.working = false;
    this.error = message;
    this.push({ kind: "error", id: this.nextId++, text: message });
  }

  snapshot(): AgentTurnTranscript {
    if (this.cached === null) {
      this.cached = {
        events: [...this.events],
        working: this.working,
        ready: true,
        model: null,
        structured: true,
        usage: this.usage,
        usageHistory: this.usageHistory,
        sessionId: this.sessionId,
        error: this.error,
      };
    }
    return this.cached;
  }

  private consumeItem(item: Record<string, unknown>): boolean {
    const type = asString(item.type) ?? "";
    if (type === "agent_message") {
      const text = asString(item.text) ?? "";
      if (text.trim().length === 0) return false;
      this.push({ kind: "assistant", id: this.nextId++, text, streaming: false });
      return true;
    }
    if (type === "reasoning") return false;

    const command = asString(item.command);
    const changes = Array.isArray(item.changes) ? item.changes : [];
    const server = asString(item.server);
    const tool = asString(item.tool);
    const status = asString(item.status) ?? "completed";
    let result =
      resultText(item.aggregated_output) ??
      resultText(item.result) ??
      resultText(item.output) ??
      resultText(item.error);
    if (result !== null && result.length > MAX_RESULT_CHARS) {
      result = `${result.slice(0, MAX_RESULT_CHARS)}…`;
    }
    const name =
      type === "mcp_tool_call" && server !== null && tool !== null
        ? `${server}.${tool}`
        : type.replace(/_/g, " ") || "tool";
    const call: ToolCall = {
      id: asString(item.id) ?? `${this.nextId}`,
      name,
      category:
        isComputerUseTool(name) || isComputerUseTool(tool ?? "")
          ? "computer"
          : category(type),
      label: firstLine(command ?? (changes.length > 0 ? `${changes.length} file changes` : name)),
      file: null,
      added: 0,
      removed: 0,
      input: command ?? JSON.stringify(item.arguments ?? changes, null, 2),
      result,
      errored: status === "failed" || asString(item.error) !== null,
      done: true,
    };
    const last = this.events[this.events.length - 1];
    if (last?.kind === "tools") {
      last.calls.push(call);
      this.cached = null;
    } else {
      this.push({ kind: "tools", id: this.nextId++, calls: [call] });
    }
    return true;
  }

  private push(event: SessionEvent): void {
    this.events.push(event);
    if (this.events.length > MAX_EVENTS) {
      this.events.splice(0, this.events.length - MAX_EVENTS);
    }
    this.cached = null;
  }

  private pushRaw(text: string): boolean {
    const last = this.events[this.events.length - 1];
    if (last?.kind === "raw") {
      last.text = `${last.text}\n${text}`;
      this.cached = null;
    } else {
      this.push({ kind: "raw", id: this.nextId++, text });
    }
    return true;
  }
}

interface Entry {
  providerId: string;
  parser: TurnParser;
  listeners: Set<() => void>;
}

const MAX_ENTRIES = 16;
const entries = new Map<string, Entry>();
let listening = false;

function parserFor(
  providerId: string,
  initial?: AgentTurnTranscript,
): TurnParser {
  if (providerId === "opencode") {
    return new OpencodeStreamParser(initial) as TurnParser;
  }
  return new CodexStreamParser(initial);
}

function notify(entry: Entry): void {
  for (const listener of entry.listeners) listener();
}

function evict(): void {
  if (entries.size <= MAX_ENTRIES) return;
  for (const [chatKey, entry] of entries) {
    if (entries.size <= MAX_ENTRIES) return;
    if (entry.listeners.size > 0 || entry.parser.snapshot().working) continue;
    entries.delete(chatKey);
  }
}

function ensure(
  chatKey: string,
  providerId: string,
  initial?: AgentTurnTranscript,
): Entry {
  const existing = entries.get(chatKey);
  if (existing !== undefined && existing.providerId === providerId) return existing;
  const entry: Entry = {
    providerId,
    parser: parserFor(providerId, initial),
    listeners: existing?.listeners ?? new Set(),
  };
  entries.set(chatKey, entry);
  evict();
  return entry;
}

function ensureListening(): void {
  if (listening) return;
  listening = true;
  void listen<AgentChatEventPayload>("agent-chat-event", (event) => {
    const entry = entries.get(event.payload.chatKey);
    if (entry === undefined || entry.providerId !== event.payload.providerId) return;
    if (entry.parser.feed(event.payload.line)) notify(entry);
  });
  void listen<AgentChatDonePayload>("agent-chat-done", (event) => {
    const entry = entries.get(event.payload.chatKey);
    if (entry === undefined || entry.providerId !== event.payload.providerId) return;
    entry.parser.finishTurn(
      event.payload.sessionId,
      event.payload.exitCode,
      event.payload.error,
    );
    notify(entry);
  });
}

export function useAgentTurnTranscript(
  chatKey: string | null,
  providerId: string,
  initial?: AgentTurnTranscript,
): AgentTurnTranscript {
  return useSyncExternalStore(
    (onChange) => {
      if (chatKey === null) return () => undefined;
      ensureListening();
      const entry = ensure(chatKey, providerId, initial);
      entry.listeners.add(onChange);
      return () => {
        entry.listeners.delete(onChange);
        evict();
      };
    },
    () =>
      chatKey === null
        ? EMPTY_AGENT_TURN_TRANSCRIPT
        : ensure(chatKey, providerId, initial).parser.snapshot(),
  );
}

export function beginAgentTurn(
  chatKey: string,
  providerId: string,
  userText: string,
  meta?: {
    autoAccept?: boolean;
    mode?: "build" | "plan";
    effort?: string;
    model?: string;
    skill?: SkillTurnMetadata;
  },
): void {
  ensureListening();
  const entry = ensure(chatKey, providerId);
  entry.parser.pushUser(userText, meta);
  entry.parser.beginTurn();
  notify(entry);
}

/** Seeds an empty headless parser from durable Rust history exactly once. */
export function hydrateAgentTurn(
  chatKey: string,
  providerId: string,
  transcript: AgentTurnTranscript,
): void {
  const entry = ensure(chatKey, providerId);
  const current = entry.parser.snapshot();
  if (current.working || current.events.length > 0) return;
  entry.parser = parserFor(providerId, transcript);
  notify(entry);
}

export function failAgentTurn(chatKey: string, message: string): void {
  const entry = entries.get(chatKey);
  if (entry === undefined) return;
  entry.parser.failTurn(message);
  notify(entry);
}

export function agentTurnActive(chatKey: string): boolean {
  return entries.get(chatKey)?.parser.snapshot().working === true;
}

export const EMPTY_AGENT_TURN_TRANSCRIPT: AgentTurnTranscript = {
  events: [],
  working: false,
  ready: true,
  model: null,
  structured: true,
  usage: null,
  sessionId: null,
  error: null,
};
