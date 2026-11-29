/**
 * One transcript per session id, fed by the same output subscription the
 * terminal uses and shared by every chat pane that looks at that session.
 *
 * Mirrors the emulator registry in `EmbeddedTerminal`: entries outlive mounts
 * so a workspace you are not looking at keeps its transcript, subscription is
 * by session id so output can never land in the wrong pane, and a bounded cap
 * evicts detached entries rather than growing forever. There is no polling
 * anywhere — the PTY event stream drives everything.
 */

import { useSyncExternalStore } from "react";
import {
  ChatStreamParser,
  initializeLine,
  permissionResponseLine,
  userMessageLine,
  type ChatTranscript,
  type SkillTurnMetadata,
} from "./chatEvents.ts";
import type { RuntimeSessionsApi } from "./useRuntimeSessions";

interface ChatEntry {
  parser: ChatStreamParser;
  unsubscribe: () => void;
  listeners: Set<() => void>;
  /** True once the initialize handshake was written for this session. */
  greeted: boolean;
}

/* ponytail: a plain cap rather than a lifecycle, same as the emulator map. */
const MAX_ENTRIES = 16;

const entries = new Map<string, ChatEntry>();

const EMPTY: ChatTranscript = {
  events: [],
  working: false,
  ready: false,
  model: null,
  structured: false,
  usage: null,
};

function evict(): void {
  if (entries.size <= MAX_ENTRIES) return;
  for (const [sessionId, entry] of entries) {
    if (entries.size <= MAX_ENTRIES) return;
    // Never drop a transcript someone is rendering.
    if (entry.listeners.size > 0) continue;
    entry.unsubscribe();
    entries.delete(sessionId);
  }
}

function ensure(
  sessionId: string,
  subscribeOutput: RuntimeSessionsApi["subscribeOutput"],
  initial?: ChatTranscript,
): ChatEntry {
  const existing = entries.get(sessionId);
  if (existing !== undefined) return existing;

  const parser = new ChatStreamParser(initial);
  const entry: ChatEntry = {
    parser,
    unsubscribe: () => undefined,
    listeners: new Set(),
    greeted: false,
  };
  // The subscription replays the bounded scrollback first, so a transcript
  // opened after launch — or after a toggle — reconstructs its history from
  // the same bytes the terminal view would show.
  entry.unsubscribe = subscribeOutput(sessionId, (data) => {
    if (entry.parser.feed(data)) {
      for (const listener of entry.listeners) listener();
    }
  });
  entries.set(sessionId, entry);
  evict();
  return entry;
}

/** The transcript for one session, live. Null session renders empty. */
export function useChatTranscript(
  sessionId: string | null,
  subscribeOutput: RuntimeSessionsApi["subscribeOutput"],
  initial?: ChatTranscript,
): ChatTranscript {
  return useSyncExternalStore(
    (onChange) => {
      if (sessionId === null) return () => undefined;
      const entry = ensure(sessionId, subscribeOutput, initial);
      entry.listeners.add(onChange);
      return () => {
        entry.listeners.delete(onChange);
        evict();
      };
    },
    () =>
      sessionId === null
        ? initial ?? EMPTY
        : ensure(sessionId, subscribeOutput, initial).parser.snapshot(),
  );
}

/**
 * Announces this client to a protocol session, once.
 *
 * Only ever called for a session launched in chat view: written into a TUI it
 * would be typed into the composer as text.
 */
export function greetChatSession(
  runtime: Pick<RuntimeSessionsApi, "sendInput" | "subscribeOutput">,
  sessionId: string,
  initial?: ChatTranscript,
): void {
  const entry = ensure(sessionId, runtime.subscribeOutput, initial);
  if (entry.greeted) return;
  entry.greeted = true;
  runtime.sendInput(sessionId, initializeLine());
}

/** One user turn into a protocol session, as a single stdin line. */
export function sendChatMessage(
  runtime: Pick<
    RuntimeSessionsApi,
    "sendInput" | "subscribeOutput" | "rememberSubmittedPrompt"
  >,
  sessionId: string,
  text: string,
  initial?: ChatTranscript,
  meta?: {
    autoAccept?: boolean;
    mode?: "build" | "plan";
    effort?: string;
    model?: string;
    skill?: SkillTurnMetadata;
    /** Optional user-visible text when the provider receives a context wrapper. */
    displayText?: string;
  },
): void {
  greetChatSession(runtime, sessionId, initial);
  // Show the bubble and the working state immediately. A failing CLI can take
  // tens of seconds to echo the message back — or never echo it at all — and
  // the chat used to look dead in the meantime. The later echo is deduplicated.
  const entry = ensure(sessionId, runtime.subscribeOutput, initial);
  if (
    entry.parser.localUser(meta?.displayText ?? text, {
      ...meta,
      echoText: text,
    })
  ) {
    for (const listener of entry.listeners) listener();
  }
  // The provider may receive a FlagForge AI skill envelope, but activity labels
  // and terminal replay must retain only the short user-visible command.
  runtime.rememberSubmittedPrompt(sessionId, meta?.displayText ?? text);
  runtime.sendInput(sessionId, userMessageLine(text));
}

/**
 * Records a session exit on the transcript when the CLI died without finishing
 * the turn. The result/error line of the protocol is the normal path; this is
 * the fallback for a process that exits (or is killed) before reporting one,
 * so the chat says what happened instead of hanging on "Working…".
 */
export function noteChatSessionEnded(
  sessionId: string,
  exitCode: number | null,
  terminationReason: string | null,
): void {
  const entry = entries.get(sessionId);
  if (entry === undefined) return;
  const snapshot = entry.parser.snapshot();
  if (!snapshot.working) return;
  const reason =
    terminationReason !== null && terminationReason.trim().length > 0
      ? ` (${terminationReason})`
      : "";
  const code =
    exitCode !== null && exitCode !== 0 ? ` with exit code ${exitCode}` : "";
  if (entry.parser.failTurn(`The CLI ended the session${code}${reason} before answering.`)) {
    for (const listener of entry.listeners) listener();
  }
}

/** Answers a permission card and records the decision on the transcript. */
export function respondToPermission(
  runtime: Pick<RuntimeSessionsApi, "sendInput" | "subscribeOutput">,
  sessionId: string,
  requestId: string,
  allow: boolean,
): void {
  runtime.sendInput(sessionId, permissionResponseLine(requestId, allow));
  const entry = entries.get(sessionId);
  if (entry?.parser.decide(requestId, allow ? "allow" : "deny") === true) {
    for (const listener of entry.listeners) listener();
  }
}
