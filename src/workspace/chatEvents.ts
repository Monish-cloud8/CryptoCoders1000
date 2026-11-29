/**
 * The chat view's event log, parsed from a session's own output stream.
 *
 * A chat-view session runs Claude Code's documented streaming JSON interface
 * (`--input-format stream-json --output-format stream-json`) over the same PTY
 * every other session uses, so the bytes arriving here are JSON lines — plus
 * the PTY's own echo of what FlagForge AI wrote to stdin, plus anything the CLI
 * printed outside the protocol. Every line that parses is routed by its type;
 * every line that does not becomes a `raw` event rather than being invented
 * into structure. A terminal-first (TUI) session fed through the same parser
 * degrades honestly: nothing parses, so the transcript is raw text.
 *
 * Pure and dependency-free so it can be unit tested with `node --test`.
 * Nothing here talks to a process: bytes in, events out.
 */

import type { SkillTurnMetadata } from "../types";

export type { SkillTurnMetadata } from "../types";

export type ToolCategory = "command" | "read" | "edit" | "web" | "computer" | "other";

const COMPUTER_USE_TOOLS = [
  "click",
  "double_click",
  "right_click",
  "type_text",
  "press_key",
  "hotkey",
  "launch_app",
  "get_window_state",
  "get_desktop_state",
  "verify_state",
  "scroll",
  "drag",
  "move_cursor",
  "computer_call",
] as const;

/** True for MCP computer-use tools, including prefixed server names. */
export function isComputerUseTool(name: string): boolean {
  const trimmed = name.trim().toLowerCase();
  if (
    trimmed.includes("computer-use.") ||
    trimmed.includes("computer-use__") ||
    trimmed.includes("computer use")
  ) {
    return true;
  }
  const lower = trimmed.replace(/-/g, "_");
  if (lower.includes("computer_use.") || lower.includes("computer_use__")) {
    return true;
  }
  const leaf =
    lower.split(/[./:]/).pop()?.split("__").pop()?.trim() ?? lower;
  if ((COMPUTER_USE_TOOLS as readonly string[]).includes(leaf)) return true;
  return COMPUTER_USE_TOOLS.some(
    (tool) =>
      lower === tool ||
      lower.startsWith(`${tool}.`) ||
      lower.startsWith(`${tool}_`) ||
      lower.startsWith(`${tool} `),
  );
}

export interface ToolCall {
  id: string;
  name: string;
  category: ToolCategory;
  /** The one-line human handle: the command text, the file path, the query. */
  label: string;
  /** Set when the call names exactly one file. */
  file: string | null;
  added: number;
  removed: number;
  /** Pretty-printed input for the expanded row. */
  input: string;
  /** What the tool reported back, bounded. Null while still running. */
  result: string | null;
  errored: boolean;
  done: boolean;
}

export type SessionEvent =
  | {
      kind: "user";
      id: number;
      text: string;
      slashCommands: string[];
      autoAccept?: boolean;
      mode?: "build" | "plan";
      effort?: string;
      model?: string;
      skill?: SkillTurnMetadata;
    }
  | { kind: "assistant"; id: number; text: string; streaming: boolean }
  | { kind: "tools"; id: number; calls: ToolCall[] }
  | {
      kind: "permission";
      id: number;
      requestId: string;
      toolName: string;
      label: string;
      input: string;
      decided: "allow" | "deny" | null;
    }
  | { kind: "error"; id: number; text: string }
  | { kind: "raw"; id: number; text: string };

/**
 * What the last completed turn cost, when the CLI reported it.
 *
 * Only these numeric fields are read, and only if the CLI sent them: a missing
 * one stays null rather than becoming a zero, because "0 tokens" and "it did
 * not say" are different answers and only one of them is true.
 */
export interface ChatUsage {
  inputTokens: number | null;
  outputTokens: number | null;
  cachedInputTokens: number | null;
  costUsd: number | null;
}

/** One reported turn, retained so desktop totals do not only show the latest turn. */
export interface ChatUsageHistoryEntry {
  usage: ChatUsage;
  timestamp: number;
}

const MAX_USAGE_HISTORY = 240;

export function appendUsageHistory(
  history: ChatUsageHistoryEntry[],
  usage: ChatUsage,
  timestamp = Date.now(),
): ChatUsageHistoryEntry[] {
  const next = [...history, { usage, timestamp }];
  return next.length > MAX_USAGE_HISTORY
    ? next.slice(next.length - MAX_USAGE_HISTORY)
    : next;
}

export interface ChatTranscript {
  events: SessionEvent[];
  /** True from a user turn until its result arrives. What shows the caret. */
  working: boolean;
  /** True once the CLI announced itself with a system init line. */
  ready: boolean;
  model: string | null;
  /** True once at least one protocol line has parsed. Decides degraded copy. */
  structured: boolean;
  /** The newest turn's reported usage. Null until a CLI reports one. */
  usage: ChatUsage | null;
  /** Bounded history of every reported turn, for aggregate desktop usage. */
  usageHistory?: ChatUsageHistoryEntry[];
}

/**
 * One line for what a turn cost, naming only the numbers the CLI reported.
 *
 * A missing field is omitted rather than printed as zero: "0 output tokens"
 * is a claim, and "it did not say" is the truth.
 */
export function usageSummary(usage: ChatUsage): string {
  const parts: string[] = [];
  if (usage.inputTokens !== null) {
    parts.push(`${usage.inputTokens.toLocaleString()} in`);
  }
  if (usage.outputTokens !== null) {
    parts.push(`${usage.outputTokens.toLocaleString()} out`);
  }
  if (usage.cachedInputTokens !== null && usage.cachedInputTokens > 0) {
    parts.push(`${usage.cachedInputTokens.toLocaleString()} cached`);
  }
  const tokens = parts.length > 0 ? `${parts.join(" · ")} tokens` : "";
  const cost =
    usage.costUsd === null ? "" : `$${usage.costUsd.toFixed(4)}`;
  return [tokens, cost].filter((part) => part.length > 0).join("  ·  ");
}

/** Keeps one pane's transcript from growing without bound. Oldest drop first. */
const MAX_EVENTS = 600;
/** A single raw event never holds more than this many characters. */
const MAX_RAW_CHARS = 8_000;
/** A tool result is context for a collapsed row, not an archive. */
const MAX_RESULT_CHARS = 4_000;

// OSC and the other string-terminated sequences first, then CSI, then a lone
// escape, then any stray C0 control that is not a tab or line break.
//
// The parameter class is the whole of ECMA-48's `0x30–0x3F`, not `[0-9;?]`.
// The narrower class stopped at the first `<`, `=`, `>` or `:`, so every
// private-parameter sequence a modern CLI sends — `CSI > 4 ; 2 m`,
// `CSI > 1 u`, the `CSI ? 78 > 0 q` reply — lost its escape and printed the
// rest of itself into the transcript as `>4;2m` and `78>0q`. DCS is matched
// with its payload for the same reason: stripping the introducer alone left
// the terminal's answer to a capability query sitting in the chat.
const ANSI_PATTERN =
  // eslint-disable-next-line no-control-regex
  /\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)?|\x1b[P^_X][\s\S]*?(?:\x1b\\|\x07)|\x1b\[[\x30-\x3f]*[\x20-\x2f]*[\x40-\x7e]|\x1b[@-_]|[\x00-\x08\x0b\x0c\x0e-\x1f]/g;

export function stripAnsi(text: string): string {
  return text.replace(ANSI_PATTERN, "");
}

/** Leading slash commands, and the body that remains after them. */
export function splitSlashCommands(text: string): {
  slashCommands: string[];
  body: string;
} {
  const match = /^((?:\s*\/[a-zA-Z][\w:.-]*)+)([\s\S]*)$/.exec(text);
  if (match === null) return { slashCommands: [], body: text };
  const slashCommands = match[1].trim().split(/\s+/);
  return { slashCommands, body: match[2].replace(/^\s+/, "") };
}

function countLines(text: unknown): number {
  if (typeof text !== "string" || text.length === 0) return 0;
  return text.split("\n").length;
}

function firstLine(text: string, limit = 160): string {
  const line = text.split("\n")[0] ?? "";
  return line.length > limit ? `${line.slice(0, limit - 1)}…` : line;
}

function asRecord(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null
    ? (value as Record<string, unknown>)
    : {};
}

function asString(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

/** A finite number or nothing. `NaN` and `Infinity` are not counts. */
function asNumber(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

/**
 * Usage out of a `result` message, reading only the documented count fields.
 *
 * Returns null when the CLI reported nothing recognisable, so a run that says
 * nothing about cost shows nothing rather than a row of zeroes.
 */
export function readUsage(message: Record<string, unknown>): ChatUsage | null {
  const usage = asRecord(message.usage);
  const reading: ChatUsage = {
    inputTokens: asNumber(usage.input_tokens),
    outputTokens: asNumber(usage.output_tokens),
    cachedInputTokens:
      asNumber(usage.cache_read_input_tokens) ??
      asNumber(usage.cache_creation_input_tokens),
    costUsd: asNumber(message.total_cost_usd),
  };
  return Object.values(reading).some((value) => value !== null)
    ? reading
    : null;
}

/** What one `tool_use` block means for the transcript, from its name alone. */
export function describeToolUse(
  id: string,
  name: string,
  rawInput: unknown,
): ToolCall {
  const input = asRecord(rawInput);
  const path =
    asString(input.file_path) ??
    asString(input.notebook_path) ??
    asString(input.path);
  let category: ToolCategory = "other";
  let label = name;
  let file: string | null = null;
  let added = 0;
  let removed = 0;

  switch (name) {
    case "Bash":
      category = "command";
      label = firstLine(asString(input.command) ?? name);
      break;
    case "Read":
    case "Glob":
    case "Grep":
    case "LS":
    case "NotebookRead":
      category = "read";
      label = path ?? asString(input.pattern) ?? name;
      file = path;
      break;
    case "Edit":
      category = "edit";
      file = path;
      label = path ?? name;
      added = countLines(input.new_string);
      removed = countLines(input.old_string);
      break;
    case "MultiEdit": {
      category = "edit";
      file = path;
      label = path ?? name;
      const edits = Array.isArray(input.edits) ? input.edits : [];
      for (const entry of edits) {
        const edit = asRecord(entry);
        added += countLines(edit.new_string);
        removed += countLines(edit.old_string);
      }
      break;
    }
    case "Write":
      category = "edit";
      file = path;
      label = path ?? name;
      added = countLines(input.content);
      break;
    case "NotebookEdit":
      category = "edit";
      file = path;
      label = path ?? name;
      added = countLines(input.new_source);
      break;
    case "WebFetch":
    case "WebSearch":
      category = "web";
      label = asString(input.url) ?? asString(input.query) ?? name;
      break;
    default:
      if (isComputerUseTool(name)) {
        category = "computer";
        label =
          asString(input.app) ??
          asString(input.bundle_id) ??
          asString(input.text) ??
          asString(input.keys) ??
          name;
      } else {
        category = "other";
        label = name;
      }
  }

  let pretty: string;
  try {
    pretty = JSON.stringify(input, null, 2);
  } catch {
    pretty = String(rawInput);
  }
  if (pretty.length > MAX_RESULT_CHARS) {
    pretty = `${pretty.slice(0, MAX_RESULT_CHARS)}…`;
  }

  return {
    id,
    name,
    category,
    label,
    file,
    added,
    removed,
    input: pretty,
    result: null,
    errored: false,
    done: false,
  };
}

const basename = (path: string): string => path.split("/").filter(Boolean).pop() ?? path;

function countPhrase(count: number, singular: string, plural: string): string {
  return count === 1 ? singular : `${count} ${plural}`;
}

/**
 * The collapsed row's one line, aggregated from consecutive calls.
 *
 * Names the file when exactly one was touched; counts otherwise. Diff stats
 * are appended once for the whole group so the row reads like a change, not a
 * ledger.
 */
export function toolGroupSummary(calls: ToolCall[]): string {
  const edits = calls.filter((call) => call.category === "edit");
  const commands = calls.filter((call) => call.category === "command").length;
  const reads = calls.filter((call) => call.category === "read").length;
  const web = calls.filter((call) => call.category === "web").length;
  const computer = calls.filter((call) => call.category === "computer").length;
  const other = calls.filter((call) => call.category === "other").length;

  const parts: string[] = [];
  if (edits.length > 0) {
    const files = new Set(edits.map((call) => call.file ?? call.label));
    parts.push(
      files.size === 1
        ? `edited ${basename([...files][0])}`
        : `edited ${files.size} files`,
    );
  }
  if (commands > 0) {
    parts.push(`ran ${countPhrase(commands, "a command", "commands")}`);
  }
  if (reads > 0) parts.push(`read ${countPhrase(reads, "a file", "files")}`);
  if (web > 0) parts.push("browsed the web");
  if (computer > 0) {
    parts.push(
      computer === 1 ? "used the screen" : `used the screen ${computer} times`,
    );
  }
  if (other > 0) parts.push(`used ${countPhrase(other, "a tool", "tools")}`);
  if (parts.length === 0) return "Worked";

  const added = edits.reduce((total, call) => total + call.added, 0);
  const removed = edits.reduce((total, call) => total + call.removed, 0);
  const stats =
    added > 0 || removed > 0 ? ` +${added} -${removed}` : "";
  const sentence = parts.join(", ");
  return sentence.charAt(0).toUpperCase() + sentence.slice(1) + stats;
}

/** The diff stats of a group, for rendering the +N / -N in their own colours. */
export function toolGroupStats(calls: ToolCall[]): {
  added: number;
  removed: number;
} {
  const edits = calls.filter((call) => call.category === "edit");
  return {
    added: edits.reduce((total, call) => total + call.added, 0),
    removed: edits.reduce((total, call) => total + call.removed, 0),
  };
}

function flattenContent(content: unknown): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .map((entry) => {
      const item = asRecord(entry);
      if (item.type === "text") return asString(item.text) ?? "";
      return "";
    })
    .join("");
}

/**
 * One session's parser. Feed it output chunks in order; read `snapshot()`.
 *
 * The snapshot is rebuilt only when something changed, so a renderer can hand
 * it straight to `useSyncExternalStore`.
 */
export class ChatStreamParser {
  private tail = "";
  private events: SessionEvent[] = [];
  private nextId = 1;
  private working = false;
  private ready = false;
  private model: string | null = null;
  private structured = false;
  /** Retained across turns: the newest report, never reset to a guess. */
  private usage: ChatUsage | null = null;
  private usageHistory: ChatUsageHistoryEntry[] = [];
  /** Open tool calls by tool_use id, each also referenced by a tools group. */
  private openCalls = new Map<string, ToolCall>();
  /** The streaming assistant event being appended to by deltas, if any. */
  private streamingId: number | null = null;
  /** The last user turn's raw text, for echo/replay deduplication. */
  private lastUserRaw: string | null = null;
  /** How many times the CLI retried its API this turn, for the failure line. */
  private apiRetries = 0;
  /** The live "retrying" notice, removed once a turn succeeds. */
  private retryNoticeId: number | null = null;
  private cached: ChatTranscript | null = null;

  constructor(initial?: ChatTranscript) {
    if (initial === undefined) return;
    this.events = initial.events.map((event) =>
      event.kind === "assistant" ? { ...event, streaming: false } : event,
    );
    this.nextId = Math.max(0, ...this.events.map((event) => event.id)) + 1;
    this.ready = initial.ready;
    this.model = initial.model;
    this.structured = initial.structured;
    this.usage = initial.usage;
    this.usageHistory = initial.usageHistory?.slice() ?? [];
  }

  /** Returns true when the transcript changed. */
  feed(chunk: string): boolean {
    const text = this.tail + chunk;
    const lines = text.split(/\r\n|\n|\r/);
    this.tail = lines.pop() ?? "";
    let changed = false;
    for (const line of lines) {
      if (this.consumeLine(line)) changed = true;
    }
    if (changed) this.cached = null;
    return changed;
  }

  snapshot(): ChatTranscript {
    if (this.cached === null) {
      this.cached = {
        events: [...this.events],
        working: this.working,
        ready: this.ready,
        model: this.model,
        structured: this.structured,
        usage: this.usage,
        usageHistory: this.usageHistory,
      };
    }
    return this.cached;
  }

  /** Marks a permission card decided, from the pane that answered it. */
  decide(requestId: string, decision: "allow" | "deny"): boolean {
    const event = this.events.find(
      (entry) => entry.kind === "permission" && entry.requestId === requestId,
    );
    if (event === undefined || event.kind !== "permission") return false;
    const index = this.events.indexOf(event);
    this.events[index] = { ...event, decided: decision };
    this.cached = null;
    return true;
  }

  /**
   * Records a user turn the moment the app sends it, before the CLI echoes it
   * back. Without this the bubble (and the "working" state) only appears once
   * the CLI replays the message — which a failing CLI may take tens of seconds
   * to do, or never do at all. The later echo is deduplicated against this.
   */
  localUser(
    text: string,
    meta?: {
      autoAccept?: boolean;
      mode?: "build" | "plan";
      effort?: string;
      model?: string;
      skill?: SkillTurnMetadata;
      /** Provider payload used only to collapse its echo; never rendered. */
      echoText?: string;
    },
  ): boolean {
    const trimmed = text.trim();
    if (trimmed.length === 0) return false;
    this.lastUserRaw = meta?.echoText ?? text;
    const { slashCommands, body } = splitSlashCommands(text);
    this.push({
      kind: "user",
      id: this.nextId++,
      text: body,
      slashCommands,
      autoAccept: meta?.autoAccept,
      mode: meta?.mode,
      effort: meta?.effort,
      model: meta?.model,
      skill: meta?.skill,
    });
    this.working = true;
    this.cached = null;
    return true;
  }

  /**
   * Ends a turn the CLI never reported — e.g. the process exited or was killed
   * mid-turn. Without this a dead CLI leaves the transcript stuck on "working"
   * with no explanation of why nothing arrived.
   */
  failTurn(text: string): boolean {
    if (text.trim().length === 0) return false;
    this.working = false;
    this.settleStreaming();
    this.push({ kind: "error", id: this.nextId++, text });
    this.cached = null;
    return true;
  }

  private dropRetryNotice(): void {
    if (this.retryNoticeId === null) return;
    const index = this.events.findIndex(
      (entry) => entry.kind === "raw" && entry.id === this.retryNoticeId,
    );
    if (index >= 0) {
      this.events.splice(index, 1);
      this.cached = null;
    }
    this.retryNoticeId = null;
  }

  private push(event: SessionEvent): void {
    this.events.push(event);
    if (this.events.length > MAX_EVENTS) {
      this.events.splice(0, this.events.length - MAX_EVENTS);
    }
  }

  private consumeLine(rawLine: string): boolean {
    const line = rawLine.trim();
    if (line.length === 0) return false;

    if (line.startsWith("{")) {
      let parsed: unknown;
      try {
        parsed = JSON.parse(line);
      } catch {
        return this.consumeRaw(rawLine);
      }
      return this.consumeProtocol(asRecord(parsed));
    }
    return this.consumeRaw(rawLine);
  }

  /** Anything outside the protocol: TUI frames, stderr, banners. */
  private consumeRaw(line: string): boolean {
    const text = stripAnsi(line).trimEnd();
    if (text.trim().length === 0) return false;
    const last = this.events[this.events.length - 1];
    if (last !== undefined && last.kind === "raw") {
      const joined = `${last.text}\n${text}`;
      last.text =
        joined.length > MAX_RAW_CHARS ? joined.slice(-MAX_RAW_CHARS) : joined;
      return true;
    }
    this.push({ kind: "raw", id: this.nextId++, text });
    return true;
  }

  private consumeProtocol(message: Record<string, unknown>): boolean {
    switch (message.type) {
      case "system": {
        this.structured = true;
        if (message.subtype === "init") {
          this.ready = true;
          this.model = asString(message.model);
        }
        if (message.subtype === "api_retry") {
          this.apiRetries += 1;
          // The CLI can spend tens of seconds retrying before it admits
          // defeat. Say so while it happens, instead of showing nothing.
          const notice = `Waiting for the provider's API — the CLI is retrying (attempt ${this.apiRetries})…`;
          const last = this.events[this.events.length - 1];
          if (this.retryNoticeId !== null && last !== undefined && last.kind === "raw" && last.id === this.retryNoticeId) {
            last.text = notice;
          } else {
            this.retryNoticeId = this.nextId;
            this.push({ kind: "raw", id: this.nextId++, text: notice });
          }
        }
        return true;
      }
      case "user":
        this.structured = true;
        return this.consumeUser(asRecord(message.message));
      case "assistant":
        this.structured = true;
        return this.consumeAssistant(asRecord(message.message));
      case "stream_event":
        this.structured = true;
        return this.consumeStreamEvent(asRecord(message.event));
      case "result": {
        this.structured = true;
        this.working = false;
        this.settleStreaming();
        // The live "retrying" notice has served its purpose once any result
        // lands; the error line below takes over when the turn failed.
        this.dropRetryNotice();
        const reading = readUsage(message);
        if (reading !== null) {
          this.usage = reading;
          this.usageHistory = appendUsageHistory(this.usageHistory, reading);
        }
        const subtype = asString(message.subtype) ?? "";
        if (message.is_error === true || subtype.startsWith("error")) {
          // The CLI's own words first: its `result` string, then its
          // `errors` list. A bare subtype sentence is the last resort, and an
          // empty string would render as nothing at all — which is how a
          // failed turn used to disappear without a trace.
          const diagnostics = Array.isArray(message.errors)
            ? message.errors
                .map((entry) => asString(asRecord(entry).text ?? entry))
                .filter((entry): entry is string => entry !== null && entry.length > 0)
            : [];
          const detail =
            (asString(message.result) ?? "").trim() !== ""
              ? asString(message.result) ?? ""
              : diagnostics.join("\n");
          let text: string;
          if (this.apiRetries > 0) {
            // Same words the CLI shows in its own UI for this failure, so the
            // chat says what the terminal would have said.
            text = `Unable to connect to API.\nThe provider's API could not be reached after ${this.apiRetries} ${this.apiRetries === 1 ? "attempt" : "attempts"}. Check the runtime's sign-in and your network.`;
            if (detail.trim().length > 0) text = `${text}\n${detail}`;
          } else {
            text =
              detail.trim().length > 0
                ? detail
                : subtype.length > 0
                  ? `The turn ended: ${subtype}.`
                  : "The turn failed.";
          }
          this.apiRetries = 0;
          this.push({ kind: "error", id: this.nextId++, text });
        } else {
          this.apiRetries = 0;
        }
        return true;
      }
      case "control_request": {
        this.structured = true;
        const request = asRecord(message.request);
        if (request.subtype !== "can_use_tool") return false;
        const toolName = asString(request.tool_name) ?? "a tool";
        const call = describeToolUse("", toolName, request.input);
        this.push({
          kind: "permission",
          id: this.nextId++,
          requestId: asString(message.request_id) ?? "",
          toolName,
          label: call.label,
          input: call.input,
          decided: null,
        });
        return true;
      }
      // Echo of FlagForge AI's own replies, and every other kind of protocol
      // traffic — rate_limit_event, hook chatter, types that do not exist
      // yet. A line that parsed as JSON is the CLI talking to FlagForge AI,
      // never something to print at the user; only genuinely unstructured
      // lines reach the raw renderer.
      default:
        return false;
    }
  }

  private consumeUser(message: Record<string, unknown>): boolean {
    const content = message.content;
    // Tool results ride on user messages in the protocol.
    if (Array.isArray(content)) {
      let attached = false;
      for (const entry of content) {
        const item = asRecord(entry);
        if (item.type !== "tool_result") continue;
        const id = asString(item.tool_use_id) ?? "";
        const call = this.openCalls.get(id);
        if (call === undefined) continue;
        let result = flattenContent(item.content).trimEnd();
        if (result.length > MAX_RESULT_CHARS) {
          result = `${result.slice(0, MAX_RESULT_CHARS)}…`;
        }
        call.result = result;
        call.errored = item.is_error === true;
        call.done = true;
        this.openCalls.delete(id);
        attached = true;
      }
      if (attached) return true;
    }

    const text = flattenContent(content).trim();
    if (text.length === 0) return false;
    // A terminal echo and `--replay-user-messages` can both deliver the same
    // turn, and the app already rendered this bubble the moment it sent the
    // message (see localUser). Compared against the raw text, before the slash
    // split, so a commands-only message still collapses to one bubble. Not
    // gated on the last event being a user bubble, because retry notices and
    // assistant deltas can land between the local push and the echo.
    if (this.lastUserRaw === text) {
      return false;
    }
    this.lastUserRaw = text;
    const { slashCommands, body } = splitSlashCommands(text);
    // The chips carry the commands; the body is only what remains, which for
    // a commands-only message is nothing at all.
    this.push({
      kind: "user",
      id: this.nextId++,
      text: body,
      slashCommands,
    });
    this.working = true;
    return true;
  }

  private currentToolsGroup(): Extract<SessionEvent, { kind: "tools" }> {
    const last = this.events[this.events.length - 1];
    if (last !== undefined && last.kind === "tools") return last;
    const group: Extract<SessionEvent, { kind: "tools" }> = {
      kind: "tools",
      id: this.nextId++,
      calls: [],
    };
    this.push(group);
    return group;
  }

  private consumeAssistant(message: Record<string, unknown>): boolean {
    const content = Array.isArray(message.content) ? message.content : [];
    let changed = false;
    for (const entry of content) {
      const item = asRecord(entry);
      if (item.type === "text") {
        const text = asString(item.text) ?? "";
        if (text.trim().length === 0) continue;
        // The full message supersedes whatever the deltas accumulated.
        if (this.streamingId !== null) {
          const index = this.events.findIndex(
            (event) => event.id === this.streamingId,
          );
          if (index !== -1) {
            this.events[index] = {
              kind: "assistant",
              id: this.streamingId,
              text,
              streaming: false,
            };
            this.streamingId = null;
            changed = true;
            continue;
          }
          this.streamingId = null;
        }
        this.push({
          kind: "assistant",
          id: this.nextId++,
          text,
          streaming: false,
        });
        changed = true;
        continue;
      }
      if (item.type === "tool_use") {
        const call = describeToolUse(
          asString(item.id) ?? "",
          asString(item.name) ?? "Tool",
          item.input,
        );
        // A new tool block ends any streaming prose above it.
        this.settleStreaming();
        this.currentToolsGroup().calls.push(call);
        if (call.id.length > 0) this.openCalls.set(call.id, call);
        changed = true;
      }
    }
    return changed;
  }

  private consumeStreamEvent(event: Record<string, unknown>): boolean {
    if (event.type !== "content_block_delta") return false;
    const delta = asRecord(event.delta);
    if (delta.type !== "text_delta") return false;
    const text = asString(delta.text) ?? "";
    if (text.length === 0) return false;
    this.working = true;

    if (this.streamingId !== null) {
      const index = this.events.findIndex(
        (entry) => entry.id === this.streamingId,
      );
      if (index !== -1) {
        const existing = this.events[index];
        if (existing.kind === "assistant") {
          this.events[index] = {
            ...existing,
            text: existing.text + text,
          };
          return true;
        }
      }
      this.streamingId = null;
    }
    const id = this.nextId++;
    this.streamingId = id;
    this.push({ kind: "assistant", id, text, streaming: true });
    return true;
  }

  private settleStreaming(): void {
    if (this.streamingId === null) return;
    const index = this.events.findIndex(
      (event) => event.id === this.streamingId,
    );
    if (index !== -1) {
      const existing = this.events[index];
      if (existing.kind === "assistant") {
        this.events[index] = { ...existing, streaming: false };
      }
    }
    this.streamingId = null;
  }
}

/* --- what the composer writes --- */

/** One user turn, as the streaming input protocol wants it. */
export function userMessageLine(text: string): string {
  return `${JSON.stringify({
    type: "user",
    message: { role: "user", content: [{ type: "text", text }] },
  })}\n`;
}

/** The reply to a `can_use_tool` control request. */
export function permissionResponseLine(
  requestId: string,
  allow: boolean,
): string {
  return `${JSON.stringify({
    type: "control_response",
    response: {
      subtype: "success",
      request_id: requestId,
      response: allow
        ? { behavior: "allow", updatedInput: null }
        : { behavior: "deny", message: "Denied from the FlagForge AI chat pane." },
    },
  })}\n`;
}

/** Asks a live session to switch models, the way the desktop app does. */
export function setModelLine(model: string): string {
  return `${JSON.stringify({
    type: "control_request",
    request_id: `proofstack-model-${Date.now()}`,
    request: { subtype: "set_model", model },
  })}\n`;
}

/** Asks the CLI to stop the response in flight. Esc, as a protocol line. */
export function interruptLine(): string {
  return `${JSON.stringify({
    type: "control_request",
    request_id: `proofstack-interrupt-${Date.now()}`,
    request: { subtype: "interrupt" },
  })}\n`;
}

/**
 * The one handshake line a chat session is sent at start, announcing that this
 * client answers permission requests. An older CLI that does not know it
 * replies with an error control_response, which the parser ignores.
 */
export function initializeLine(): string {
  return `${JSON.stringify({
    type: "control_request",
    request_id: "proofstack-init-1",
    request: { subtype: "initialize" },
  })}\n`;
}
