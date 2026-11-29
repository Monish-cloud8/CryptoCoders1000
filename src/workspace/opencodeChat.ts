/**
 * The Agent page's OpenCode transcripts: one parser per chat key, fed by the
 * turn events Rust emits while `opencode run --format json` executes.
 *
 * OpenCode's structured mode is one process per turn, continued with
 * `--session`, so nothing here owns a long-lived stream the way `chatStore`
 * does for Claude Code. Rust forwards each stdout line as an
 * `opencode-chat-event` payload and the turn's end as `opencode-chat-done`;
 * this module routes both into per-chat parsers that produce the same
 * `SessionEvent` shapes the structured transcript renders, so one chat view
 * draws both providers.
 *
 * The parser itself is pure — lines in, events out — so it unit-tests with
 * `node --test`. The store and the hook wire it to Tauri's event bus.
 */

import { useSyncExternalStore } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  appendUsageHistory,
  isComputerUseTool,
  splitSlashCommands,
  type ChatTranscript,
  type ChatUsageHistoryEntry,
  type ChatUsage,
  type SkillTurnMetadata,
  type SessionEvent,
  type ToolCall,
  type ToolCategory,
} from "./chatEvents.ts";

export interface OpencodeTurnPayload {
  chatKey: string;
  line: string;
}

export interface OpencodeDonePayload {
  chatKey: string;
  exitCode: number;
  sessionId: string | null;
  error: string | null;
}

export interface OpencodeTranscript extends ChatTranscript {
  /** The session id the next turn continues, once OpenCode reported one. */
  sessionId: string | null;
  /** The last failed turn's own words, when it left any. */
  error: string | null;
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

function toolCategory(name: string): ToolCategory {
  if (name === "bash" || name === "shell" || name === "exec") return "command";
  if (name === "read" || name === "grep" || name === "glob" || name === "list") {
    return "read";
  }
  if (name === "edit" || name === "write" || name === "patch" || name === "multiedit") {
    return "edit";
  }
  if (name === "webfetch" || name === "websearch") return "web";
  if (name === "computer_call" || name === "computer use" || isComputerUseTool(name)) {
    return "computer";
  }
  return "other";
}

/**
 * One chat's parser. Feed it OpenCode JSON lines in order; read `snapshot()`.
 *
 * The dialect: `step_start` opens a turn, `text` parts carry the answer,
 * `tool_use` parts carry one tool call each with its state, and `step_finish`
 * reports tokens and cost. Anything unparseable degrades to a raw event
 * rather than being invented into structure.
 */
export class OpencodeStreamParser {
  private events: SessionEvent[] = [];
  private nextId = 1;
  private working = false;
  private usage: ChatUsage | null = null;
  private usageHistory: ChatUsageHistoryEntry[] = [];
  private sessionId: string | null = null;
  private error: string | null = null;
  private cached: OpencodeTranscript | null = null;

  constructor(initial?: OpencodeTranscript) {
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

  /** Returns true when the transcript changed. */
  feed(line: string): boolean {
    const trimmed = line.trim();
    if (trimmed.length === 0) return false;
    if (!trimmed.startsWith("{")) {
      return this.pushRaw(trimmed);
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(trimmed);
    } catch {
      return this.pushRaw(trimmed);
    }
    return this.consume(asRecord(parsed));
  }

  /** Records the user's own words; OpenCode never echoes them back. */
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

  /** A turn has started; the caret shows before the first event arrives. */
  beginTurn(): void {
    this.working = true;
    this.error = null;
    this.cached = null;
  }

  /** The child ended. Carries the session id the next turn continues. */
  finishTurn(sessionId: string | null, exitCode: number, error: string | null): void {
    this.working = false;
    if (sessionId !== null) this.sessionId = sessionId;
    if (exitCode !== 0) {
      const text = error ?? "The OpenCode turn ended without a result.";
      this.error = text;
      this.push({ kind: "error", id: this.nextId++, text });
    } else {
      this.error = null;
    }
    this.cached = null;
  }

  /** A start failed before any child ran: the refusal becomes the record. */
  failTurn(message: string): void {
    this.working = false;
    this.error = message;
    this.push({ kind: "error", id: this.nextId++, text: message });
  }

  snapshot(): OpencodeTranscript {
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

  private push(event: SessionEvent): void {
    this.events.push(event);
    if (this.events.length > MAX_EVENTS) {
      this.events.splice(0, this.events.length - MAX_EVENTS);
    }
    this.cached = null;
  }

  private pushRaw(text: string): boolean {
    const last = this.events[this.events.length - 1];
    if (last !== undefined && last.kind === "raw") {
      last.text = `${last.text}\n${text}`;
      this.cached = null;
      return true;
    }
    this.push({ kind: "raw", id: this.nextId++, text });
    return true;
  }

  private consume(message: Record<string, unknown>): boolean {
    const type = asString(message.type) ?? "";
    const part = asRecord(message.part);
    switch (type) {
      case "step_start":
        this.working = true;
        this.cached = null;
        return true;
      case "text": {
        const text = asString(part.text) ?? "";
        if (text.trim().length === 0) return false;
        this.push({
          kind: "assistant",
          id: this.nextId++,
          text,
          streaming: false,
        });
        return true;
      }
      case "tool_use":
        return this.consumeTool(part);
      case "step_finish": {
        const tokens = asRecord(part.tokens);
        const cache = asRecord(tokens.cache);
        const reading: ChatUsage = {
          inputTokens: asNumber(tokens.input),
          outputTokens: asNumber(tokens.output),
          cachedInputTokens: asNumber(cache.read),
          costUsd: asNumber(part.cost),
        };
        this.usage = reading;
        if (Object.values(reading).some((value) => value !== null)) {
          this.usageHistory = appendUsageHistory(this.usageHistory, reading);
        }
        if (asString(part.reason) === "stop") {
          this.working = false;
        }
        this.cached = null;
        return true;
      }
      case "error": {
        const text =
          asString(part.text) ??
          asString(message.message) ??
          "The OpenCode turn failed.";
        this.push({ kind: "error", id: this.nextId++, text });
        return true;
      }
      // Session metadata, thinking blocks, and anything OpenCode adds later:
      // protocol traffic, not something to print at the user.
      default:
        return false;
    }
  }

  private consumeTool(part: Record<string, unknown>): boolean {
    const state = asRecord(part.state);
    const name = asString(part.tool) ?? "tool";
    const status = asString(state.status) ?? "";
    const input = asRecord(state.input);
    const command = asString(input.command);
    const label =
      asString(state.title) ??
      (command !== null ? firstLine(command) : name);
    let result = resultText(state.output);
    if (result !== null) {
      result = result.trimEnd();
      if (result.length > MAX_RESULT_CHARS) {
        result = `${result.slice(0, MAX_RESULT_CHARS)}…`;
      }
    }
    const metadata = asRecord(state.metadata);
    const exit = asNumber(metadata.exit);
    const call: ToolCall = {
      id: asString(part.callID) ?? `${this.nextId}`,
      name,
      category: toolCategory(name),
      label: firstLine(label),
      file: null,
      added: 0,
      removed: 0,
      input: JSON.stringify(input, null, 2),
      result,
      errored: status === "errored" || (exit !== null && exit !== 0),
      done: status === "completed" || status === "errored",
    };
    // Consecutive calls share one row group, the way the structured
    // transcript groups a turn's tool work.
    const last = this.events[this.events.length - 1];
    if (last !== undefined && last.kind === "tools") {
      last.calls.push(call);
      this.cached = null;
      return true;
    }
    this.push({ kind: "tools", id: this.nextId++, calls: [call] });
    return true;
  }
}

/* --- the store ------------------------------------------------------------ */

interface OpencodeEntry {
  parser: OpencodeStreamParser;
  listeners: Set<() => void>;
}

/* ponytail: a plain cap rather than a lifecycle, same as the chat store. */
const MAX_ENTRIES = 16;

const entries = new Map<string, OpencodeEntry>();
let listening = false;

function notify(entry: OpencodeEntry): void {
  for (const listener of entry.listeners) listener();
}

function evict(): void {
  if (entries.size <= MAX_ENTRIES) return;
  for (const [chatKey, entry] of entries) {
    if (entries.size <= MAX_ENTRIES) return;
    // Never drop a transcript someone is rendering, or a turn still running:
    // the done event has to land somewhere to save the session id.
    if (entry.listeners.size > 0 || entry.parser.snapshot().working) continue;
    entries.delete(chatKey);
  }
}

function ensure(chatKey: string): OpencodeEntry {
  const existing = entries.get(chatKey);
  if (existing !== undefined) return existing;
  const entry: OpencodeEntry = {
    parser: new OpencodeStreamParser(),
    listeners: new Set(),
  };
  entries.set(chatKey, entry);
  evict();
  return entry;
}

function ensureListening(): void {
  if (listening) return;
  listening = true;
  void listen<OpencodeTurnPayload>("opencode-chat-event", (event) => {
    const entry = entries.get(event.payload.chatKey);
    if (entry === undefined) return;
    if (entry.parser.feed(event.payload.line)) notify(entry);
  });
  void listen<OpencodeDonePayload>("opencode-chat-done", (event) => {
    const entry = entries.get(event.payload.chatKey);
    if (entry === undefined) return;
    entry.parser.finishTurn(
      event.payload.sessionId,
      event.payload.exitCode,
      event.payload.error,
    );
    notify(entry);
  });
}

/** The transcript for one OpenCode chat, live. Null key renders empty. */
export function useOpencodeTranscript(
  chatKey: string | null,
): OpencodeTranscript {
  return useSyncExternalStore(
    (onChange) => {
      if (chatKey === null) return () => undefined;
      ensureListening();
      const entry = ensure(chatKey);
      entry.listeners.add(onChange);
      return () => {
        entry.listeners.delete(onChange);
        evict();
      };
    },
    () =>
      chatKey === null
        ? EMPTY_OPENCODE_TRANSCRIPT
        : ensure(chatKey).parser.snapshot(),
  );
}

/** Opens a turn: the user's bubble lands now, the caret shows at once. */
export function beginOpencodeTurn(chatKey: string, userText: string): void {
  ensureListening();
  const entry = ensure(chatKey);
  entry.parser.pushUser(userText);
  entry.parser.beginTurn();
  notify(entry);
}

/** A turn Rust refused before any child ran; the refusal stays visible. */
export function failOpencodeTurn(chatKey: string, message: string): void {
  const entry = entries.get(chatKey);
  if (entry === undefined) return;
  entry.parser.failTurn(message);
  notify(entry);
}

/** Whether a turn is in flight under a chat key. False for unknown keys. */
export function opencodeTurnActive(chatKey: string): boolean {
  return entries.get(chatKey)?.parser.snapshot().working === true;
}

export const EMPTY_OPENCODE_TRANSCRIPT: OpencodeTranscript = {
  events: [],
  working: false,
  ready: true,
  model: null,
  structured: true,
  usage: null,
  sessionId: null,
  error: null,
};
