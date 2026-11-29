/**
 * Every decision the squad workspace makes before it draws anything.
 *
 * The chat feed is where the operator watches five agents work, so the things
 * that are easy to get subtly wrong live here rather than inside a component:
 * who a message is really from, which agents an "all agents" broadcast can
 * still reach, whether the reader is following the tail or reading history,
 * and which run of characters in a report is a board file rather than prose.
 *
 * Pure and dependency-free (types only) so `node --test` can hold it to those
 * answers without a DOM.
 */

import { agentCanReceive, agentLabel, agentNeedsUser, displayRole, orderedMessages } from "./swarm.ts";
import { findFileLinks, projectRelativePath } from "./terminalLinks.ts";
import type {
  AgentMessage,
  ManagerRole,
  SwarmAgentRecord,
  SwarmAgentStatus,
} from "../types";

/* --- who is speaking ---------------------------------------------------- */

/** The operator, in the same lowercase shape as an agent handle. */
export const OPERATOR_HANDLE = "operator";

/**
 * ProofSwarm itself. A message with no sender and no user origin is the app
 * speaking — "Coordination paused" is not something the coordinator said, and
 * attributing it to the coordinator tells the operator the wrong story about
 * their own swarm.
 */
export const SERVICE_HANDLE = "ProofSwarm";

/**
 * The floating World conversation is a private operator ↔ agent DM, not a
 * filtered view of the whole swarm transcript. Operator messages are persisted
 * with `userOrigin=true` and the real agent id as their sole recipient; an
 * agent's direct reply is persisted with that agent as sender and the synthetic
 * `operator` recipient. Everything else belongs in the group Chat tab.
 */
export function isOperatorDirectMessage(message: AgentMessage, agentId: string): boolean {
  const outbound = message.userOrigin
    && message.senderAgentId === null
    && message.recipientAgentIds.length === 1
    && message.recipientAgentIds[0] === agentId;
  const inbound = !message.userOrigin
    && message.senderAgentId === agentId
    && message.recipientAgentIds.length === 1
    && message.recipientAgentIds[0] === OPERATOR_HANDLE;
  return outbound || inbound;
}

/**
 * Role identity in the feed is a glyph and a word, never a colour: the design
 * system allows one accent and urgency has already spent it.
 */
export type SpeakerGlyph =
  | "coordinator"
  | "builder"
  | "scout"
  | "reviewer"
  | "agent"
  | "operator"
  | "service";

/**
 * The squad's five roles, plus the pre-squad roles mapped to whichever glyph
 * says the same thing — an older run stays legible instead of rendering five
 * identical "agent" marks.
 */
const ROLE_GLYPHS: Record<ManagerRole, SpeakerGlyph> = {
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

/**
 * How one agent is named everywhere a person or another agent refers to it.
 *
 * The handle is the identity the agents themselves were given, so the feed
 * shows exactly the string a coordinator would have typed to address that
 * teammate. A run recorded before handles existed still has to render, so it
 * falls back to the role-based name rather than to an empty label.
 */
export function agentHandle(agents: SwarmAgentRecord[], id: string): string {
  const agent = agents.find((entry) => entry.id === id);
  if (agent === undefined) return agentLabel(agents, id);
  return agent.handle.length > 0 ? agent.handle : agentLabel(agents, id);
}

export function senderHandle(agents: SwarmAgentRecord[], message: AgentMessage): string {
  if (message.userOrigin) return OPERATOR_HANDLE;
  if (message.senderAgentId === null) return SERVICE_HANDLE;
  return agentHandle(agents, message.senderAgentId);
}

/**
 * The recipient half of the from → to label.
 *
 * Collapsed to "all agents" only when the recipients really are every other
 * agent in the run. A broadcast that skipped two agents that had already
 * exited is named agent by agent, because "all agents" would claim a delivery
 * that never happened.
 */
export function recipientHandles(agents: SwarmAgentRecord[], message: AgentMessage): string {
  if (
    message.recipientAgentIds.length === 1
    && message.recipientAgentIds[0] === OPERATOR_HANDLE
  ) {
    return OPERATOR_HANDLE;
  }
  if (message.recipientAgentIds.length === 0) {
    return message.senderAgentId === null ? "no one" : "operator log";
  }
  const others = agents.filter((agent) => agent.id !== message.senderAgentId);
  const covered = others.length > 1
    && others.every((agent) => message.recipientAgentIds.includes(agent.id));
  if (covered) return "all agents";
  return message.recipientAgentIds.map((id) => agentHandle(agents, id)).join(", ");
}

/**
 * One agent's mark, wherever it is drawn without a message to go with it —
 * the filter chips, a roster row. The map is total over `ManagerRole` so a new
 * role fails the build rather than silently rendering as something else; the
 * fallback is for a stored record whose role predates the type.
 */
export function agentGlyph(agent: SwarmAgentRecord): SpeakerGlyph {
  return ROLE_GLYPHS[agent.role] ?? "agent";
}

export function speakerGlyph(agents: SwarmAgentRecord[], message: AgentMessage): SpeakerGlyph {
  if (message.userOrigin) return "operator";
  if (message.senderAgentId === null) return "service";
  const agent = agents.find((entry) => entry.id === message.senderAgentId);
  if (agent === undefined) return "agent";
  return agentGlyph(agent);
}

/* --- the feed ----------------------------------------------------------- */

/**
 * Consecutive messages along the same route inside this window share one
 * header. A coordinator handing out five assignments in one breath is one
 * exchange to read, not five stacked labels.
 */
const GROUPING_WINDOW_MS = 60_000;

/** How many bubbles the feed keeps in the DOM. */
export const FEED_WINDOW = 150;

/** Old parser diagnostics persisted as chat messages before transport repair. */
function isLegacyTransportError(message: AgentMessage): boolean {
  if (message.senderAgentId !== null || message.userOrigin) return false;
  return message.subject.endsWith(" sent something unreadable")
    || message.subject.endsWith(" may have lost a message")
    || (message.subject.startsWith("A message from ") && message.subject.endsWith(" was refused"));
}

export interface ChatEntry {
  message: AgentMessage;
  /** `coordinator-1`, `operator`, or `ProofSwarm`. */
  from: string;
  /** `scout-1`, `builder-1, builder-2`, or `all agents`. */
  to: string;
  glyph: SpeakerGlyph;
  /** True when this repeats the previous entry's from → to header. */
  continues: boolean;
  /** `priority === "high"` — the one thing in this feed that is red. */
  urgent: boolean;
  /** Still queued, with nothing left that could ever take it. */
  undelivered: boolean;
  /**
   * Recipients that will never take this message, by handle. Empty when every
   * recipient has it or can still get it; equal to every recipient when
   * `undelivered` is true.
   */
  missed: string[];
  /** The only sender-less transport fallback: an empty/binary block. */
  notice: boolean;
}

/**
 * Whether nobody took this message and nobody ever will.
 *
 * Delivery is per recipient and an agent that has left never takes one again,
 * so a message whose every recipient has gone sits queued for the rest of the
 * run. It stays in the feed — it was really sent — but drawn like a delivered
 * one it reads as work that was handed out, which is exactly what an operator
 * opens the feed to find out.
 *
 * A broadcast one live pane already took is not this: it arrived somewhere, and
 * saying otherwise would be its own lie.
 */
function isUndelivered(message: AgentMessage, agents: SwarmAgentRecord[]): boolean {
  if (message.deliveryState !== "queued") return false;
  if (message.deliveredRecipientIds.length > 0) return false;
  if (message.recipientAgentIds.length === 0) return false;
  return missedRecipients(message, agents).length === message.recipientAgentIds.length;
}

/**
 * Exactly which recipients will never take this message, by handle.
 *
 * Delivery is per recipient. A broadcast that reached three panes while two
 * exited mid-dispatch is not delivered and is not undelivered — it is
 * delivered to three, and the two that missed it never got the instruction.
 * Drawing that as an ordinary message is what let a coordinator's assignment
 * silently skip a builder with nothing on screen to say so.
 *
 * A recipient that is merely busy is not listed: it will take the message on a
 * later poll, and naming it now would be an alarm about nothing.
 */
export function missedRecipients(
  message: AgentMessage,
  agents: SwarmAgentRecord[],
): string[] {
  if (message.deliveryState === "delivered") return [];
  return message.recipientAgentIds
    .filter((id) => !message.deliveredRecipientIds.includes(id))
    .filter((id) => {
      const agent = agents.find((entry) => entry.id === id);
      // An id no agent answers to is a recipient that has left the run entirely.
      return agent === undefined || !agentCanReceive(agent);
    })
    .map((id) => agentHandle(agents, id));
}

/**
 * The whole conversation, oldest first.
 *
 * Ordering is the persisted one — `orderedMessages` sorts by creation time and
 * breaks ties by id — so a poll that returns the same messages in a different
 * array order never reshuffles what the operator is reading.
 */
export function chatFeed(
  messages: AgentMessage[],
  agents: SwarmAgentRecord[],
): ChatEntry[] {
  const entries: ChatEntry[] = [];
  for (const message of orderedMessages(messages)) {
    if (isLegacyTransportError(message)) continue;
    const from = senderHandle(agents, message);
    const to = recipientHandles(agents, message);
    const previous = entries[entries.length - 1];
    entries.push({
      message,
      from,
      to,
      glyph: speakerGlyph(agents, message),
      continues: previous !== undefined
        && previous.from === from
        && previous.to === to
        && message.createdAt - previous.message.createdAt < GROUPING_WINDOW_MS,
      urgent: message.priority === "high",
      undelivered: isUndelivered(message, agents),
      missed: missedRecipients(message, agents),
      notice: message.senderAgentId === null
        && !message.userOrigin
        && message.priority === "low"
        && message.subject === "Transport notice",
    });
  }
  return entries;
}

/**
 * One line per hop, off unless somebody asks for it.
 *
 * A message crosses five hops between the agent that writes it and this feed,
 * and every one of them can fail without saying anything — which is how a
 * silent chat window ends up looking like a rendering bug. Setting
 * `proofstack.trace.chat` in local storage prints the frontend half; the Rust
 * half is `PROOFSTACK_SWARM_TRACE`, and the two use the same stage names.
 */
export function traceChatHop(stage: string, detail: Record<string, unknown>): void {
  // Guarded rather than assumed: this module is held to its answers by
  // `node --test`, where neither of these exists.
  if (typeof localStorage === "undefined" || typeof console === "undefined") return;
  if (localStorage.getItem("proofstack.trace.chat") === null) return;
  console.info(`[chat] ${stage}`, detail);
}

/** How much of a JSON value is worth quoting inside a summary sentence. */
const JSON_VALUE_PREVIEW = 120;

function jsonPhrase(value: unknown): string {
  if (value === null) return "nothing";
  if (Array.isArray(value)) {
    return value.length === 0
      ? "an empty list"
      : `${value.length} ${value.length === 1 ? "item" : "items"} — ${value
          .slice(0, 3)
          .map((entry) => jsonPhrase(entry))
          .join(", ")}${value.length > 3 ? ", …" : ""}`;
  }
  if (typeof value === "object") {
    const keys = Object.keys(value as Record<string, unknown>);
    return keys.length === 0 ? "nothing" : keys.join(", ");
  }
  const text = String(value).trim();
  return text.length > JSON_VALUE_PREVIEW ? `${text.slice(0, JSON_VALUE_PREVIEW)}…` : text;
}

/**
 * What an agent said, in English, whatever shape it sent it in.
 *
 * The protocol asks for prose and mostly gets it, but a model that has just
 * written four JSON envelopes will sometimes write the fifth body as JSON too,
 * or paste a tool result straight in. A brace-and-quote blob in a conversation
 * view is unreadable in exactly the moment the operator needs to read it, so a
 * body that parses as an object or a list is restated as `key — value` lines
 * and everything else is left exactly as it was typed. Markdown, code fences
 * and diffs are not JSON and are never touched.
 */
export function readableBody(content: string): string {
  const trimmed = content.trim();
  if (!trimmed.startsWith("{") && !trimmed.startsWith("[")) return content;
  let parsed: unknown;
  try {
    parsed = JSON.parse(trimmed);
  } catch {
    return content;
  }
  if (parsed === null || typeof parsed !== "object") return content;
  if (Array.isArray(parsed)) {
    if (parsed.length === 0) return "An empty list.";
    return parsed.map((entry, index) => `${index + 1}. ${jsonPhrase(entry)}`).join("\n");
  }
  const fields = Object.entries(parsed as Record<string, unknown>);
  if (fields.length === 0) return "An empty result.";
  return fields
    // `toolName` reads as "tool name": a structured call names its fields the
    // way code does, and the operator is reading a conversation, not a payload.
    .map(([key, value]) => `- **${key.replace(/([a-z\d])([A-Z])/g, "$1 $2").toLowerCase()}** — ${jsonPhrase(value)}`)
    .join("\n");
}

/** Merges bounded IPC pages without duplicating a boundary message. */
export function mergeMessagePages(...pages: AgentMessage[][]): AgentMessage[] {
  const byId = new Map<string, AgentMessage>();
  for (const page of pages) {
    for (const message of page) byId.set(message.id, message);
  }
  return orderedMessages([...byId.values()]);
}

/**
 * The tail of the feed, and how much of it is not being rendered.
 *
 * A long run produces hundreds of messages and the operator is almost always
 * reading the newest ones, so only the tail goes into the DOM; asking for the
 * earlier ones raises the limit rather than paginating, because scroll
 * position is the only place in this UI where history is indexed.
 */
export function feedWindow(
  entries: ChatEntry[],
  limit: number,
): { entries: ChatEntry[]; hidden: number } {
  if (entries.length <= limit) return { entries, hidden: 0 };
  return {
    entries: entries.slice(entries.length - limit),
    hidden: entries.length - limit,
  };
}

/* --- boards ------------------------------------------------------------- */

/** One run of a message: prose, or a file the editor can open. */
export interface ChatSegment {
  /** Exactly what to show. Shortened for a board file, verbatim otherwise. */
  text: string;
  /** Project-relative path to open, or null when this is prose. */
  path: string | null;
  /** Inside this run's boards root — a report an agent wrote, not a source file. */
  board: boolean;
}

/**
 * The project-relative boards root, with its trailing slash, or null when this
 * run has none — a pre-squad run, or one whose boards live outside the project.
 */
/** `scout-1`, `builder-2` — the shape every squad handle has. */
const HANDLE_SEGMENT = /^[a-z]+-\d+$/;

function boardsPrefixOf(roots: { projectRoot: string; boardsRoot: string }): string | null {
  if (roots.boardsRoot.length === 0) return null;
  const relative = projectRelativePath(roots.boardsRoot, roots.projectRoot);
  return relative === null || relative.length === 0 ? null : `${relative}/`;
}

/**
 * Splits a message into prose and the files inside it.
 *
 * Detection is `terminalLinks`' rules verbatim rather than a second regex:
 * what counts as a path is already a decision this codebase has made and
 * tested, and a completion report is the same kind of text a pane prints. A
 * path that resolves outside the project stays prose, because the editor is
 * jailed to the project and a link that fails when clicked is worse than no
 * link at all.
 *
 * A board file is shown relative to the boards root — `scout-1/findings.md`
 * rather than forty characters of absolute path — since the point of the link
 * is the filename.
 */
export function messageSegments(
  content: string,
  roots: { projectRoot: string; boardsRoot: string },
): ChatSegment[] {
  const boardsPrefix = boardsPrefixOf(roots);
  const segments: ChatSegment[] = [];

  const push = (text: string, path: string | null, board: boolean) => {
    if (text.length === 0) return;
    const last = segments[segments.length - 1];
    // Adjacent prose joins up, so a paragraph is one text node instead of one
    // per line and per gap between links.
    if (path === null && last !== undefined && last.path === null) {
      last.text += text;
      return;
    }
    segments.push({ text, path, board });
  };

  const lines = content.split("\n");
  lines.forEach((line, index) => {
    let cursor = 0;
    for (const link of findFileLinks(line)) {
      // The protocol tells agents to name a board the short way —
      // `scout-1/notes.md`, meaning that file inside the boards root — so that
      // is where a path beginning with a handle is looked for first. Resolving
      // it against the project root instead pointed every board link an agent
      // was ever told to write at a file that does not exist, which was the
      // whole of the boards feature. Only a handle-shaped first segment is
      // treated this way, so `site/index.html` is still an ordinary file.
      const shorthand =
        boardsPrefix !== null && HANDLE_SEGMENT.test(link.path.split("/")[0])
          ? `${boardsPrefix}${link.path}`
          : null;
      const relative = shorthand ?? projectRelativePath(link.path, roots.projectRoot);
      if (relative === null || relative.length === 0) continue;
      const board = boardsPrefix === null || !relative.startsWith(boardsPrefix)
        ? null
        : relative.slice(boardsPrefix.length);
      push(line.slice(cursor, link.start), null, false);
      push(board ?? line.slice(link.start, link.end), relative, board !== null);
      cursor = link.end;
    }
    push(line.slice(cursor), null, false);
    if (index < lines.length - 1) push("\n", null, false);
  });

  return segments;
}

/* --- reading what an agent wrote ---------------------------------------- */

/**
 * Agents write Markdown because that is what they write everywhere else.
 *
 * Only the three shapes that change whether a report is readable are
 * understood: a fenced block, because a diff or a command rendered as a
 * paragraph is unreadable; a list, because a coordinator's assignments arrive
 * as one; and everything else, which is prose. Headings, tables and links are
 * left as the characters the agent typed rather than half-supported.
 */
export type MessageBlock =
  | { kind: "code"; language: string; text: string }
  | { kind: "list"; ordered: boolean; start: number; items: MessageListItem[] }
  | { kind: "table"; headers: string[]; rows: string[][] }
  | { kind: "heading"; level: number; text: string }
  | { kind: "quote"; text: string }
  | { kind: "text"; text: string };

export interface MessageListItem {
  text: string;
  children: Extract<MessageBlock, { kind: "list" }>[];
}

/**
 * A fence at the start of its own line.
 *
 * Indentation is not allowed: an indented fence belongs to the list item it is
 * nested under, and treating it as a top-level one ended the list, opened a
 * `<pre>` beside it, and restarted the remaining items as a new list with their
 * numbering reset.
 */
const FENCE = /^(`{3,}|~{3,})(.*)$/;
const LIST_ITEM = /^(\s*)([-*+]|(\d+)[.)])\s+(.*)$/;

function tableCells(line: string): string[] {
  return line
    .trim()
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split("|")
    .map((cell) => cell.trim());
}

function isTableSeparator(line: string): boolean {
  const cells = tableCells(line);
  return cells.length > 0 && cells.every((cell) => /^:?-{2,}:?$/.test(cell));
}

export function messageBlocks(content: string): MessageBlock[] {
  const blocks: MessageBlock[] = [];
  const lines = content.split("\n");
  let prose: string[] = [];

  const flushProse = () => {
    const text = prose.join("\n").replace(/^\n+|\n+$/g, "");
    prose = [];
    if (text.length > 0) blocks.push({ kind: "text", text });
  };

  const parseList = (
    first: number,
    indent: number,
  ): { block: Extract<MessageBlock, { kind: "list" }>; next: number } => {
    const opening = LIST_ITEM.exec(lines[first]);
    if (opening === null) throw new Error("parseList requires a list item");
    const ordered = opening[3] !== undefined;
    const start = ordered ? Number(opening[3]) : 1;
    const items: MessageListItem[] = [];
    let index = first;
    while (index < lines.length) {
      const match = LIST_ITEM.exec(lines[index]);
      if (match === null) break;
      const lineIndent = match[1].replace(/\t/g, "    ").length;
      if (lineIndent < indent) break;
      if (lineIndent > indent) {
        if (items.length === 0) break;
        const nested = parseList(index, lineIndent);
        items[items.length - 1].children.push(nested.block);
        index = nested.next;
        continue;
      }
      const lineOrdered = match[3] !== undefined;
      if (lineOrdered !== ordered) break;
      items.push({ text: match[4], children: [] });
      index += 1;
      // Indented lines that follow belong to the item they are under — a code
      // block, a second paragraph, a continued sentence. Ending the list at the
      // first of them split one list of three steps into two lists with the
      // numbering restarting in the middle.
      while (index < lines.length && items.length > 0) {
        const line = lines[index];
        if (line.trim().length === 0) {
          const following = lines[index + 1];
          if (following === undefined || !/^\s+\S/.test(following)) break;
          items[items.length - 1].text += "\n";
          index += 1;
          continue;
        }
        const continuation = /^(\s+)(\S.*)$/.exec(line);
        if (continuation === null) break;
        if (continuation[1].replace(/\t/g, "    ").length <= indent) break;
        if (LIST_ITEM.test(line)) break;
        items[items.length - 1].text += `\n${continuation[2]}`;
        index += 1;
      }
    }
    return { block: { kind: "list", ordered, start, items }, next: index };
  };

  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index];

    const fence = FENCE.exec(line);
    if (fence !== null) {
      flushProse();
      const body: string[] = [];
      const marker = fence[1][0];
      const width = fence[1].length;
      index += 1;
      // An unterminated fence runs to the end rather than swallowing the
      // block: a report cut off mid-diff is still worth reading.
      while (index < lines.length) {
        const closing = FENCE.exec(lines[index]);
        if (closing !== null
          && closing[1][0] === marker
          && closing[1].length >= width
          && closing[2].trim().length === 0) break;
        body.push(lines[index]);
        index += 1;
      }
      blocks.push({
        kind: "code",
        language: fence[2].trim(),
        text: body.join("\n"),
      });
      continue;
    }

    if (
      line.includes("|") &&
      index + 1 < lines.length &&
      isTableSeparator(lines[index + 1])
    ) {
      flushProse();
      const headers = tableCells(line);
      index += 2;
      const rows: string[][] = [];
      while (
        index < lines.length &&
        lines[index].includes("|") &&
        lines[index].trim().length > 0
      ) {
        rows.push(tableCells(lines[index]));
        index += 1;
      }
      blocks.push({ kind: "table", headers, rows });
      index -= 1;
      continue;
    }

    const heading = /^\s{0,3}(#{1,6})\s+(.*)$/.exec(line);
    if (heading !== null) {
      flushProse();
      blocks.push({
        kind: "heading",
        level: heading[1].length,
        text: heading[2].trim(),
      });
      continue;
    }

    if (/^\s{0,3}>\s?/.test(line)) {
      flushProse();
      const quotes: string[] = [];
      while (index < lines.length && /^\s{0,3}>\s?/.test(lines[index])) {
        quotes.push(lines[index].replace(/^\s{0,3}>\s?/, ""));
        index += 1;
      }
      blocks.push({ kind: "quote", text: quotes.join("\n") });
      index -= 1;
      continue;
    }

    const listItem = LIST_ITEM.exec(line);
    if (listItem !== null) {
      flushProse();
      const indent = listItem[1].replace(/\t/g, "    ").length;
      const parsed = parseList(index, indent);
      blocks.push(parsed.block);
      index = parsed.next - 1;
      continue;
    }

    prose.push(line);
  }

  flushProse();
  return blocks;
}

/** A run of prose, and whether it was written as code or emphasis. */
export interface InlineSpan {
  text: string;
  code: boolean;
  strong: boolean;
}

const INLINE = /(`[^`\n]+`|\*\*[^*\n]+\*\*)/g;

/**
 * `like this` and **like this**, and nothing else.
 *
 * Backticks win over asterisks and never nest, which is the rule every
 * Markdown renderer agrees on and the only one worth having here: what an
 * agent means by backticks is "these characters, exactly".
 */
export function inlineSpans(text: string): InlineSpan[] {
  const spans: InlineSpan[] = [];
  let cursor = 0;
  for (const match of text.matchAll(INLINE)) {
    const at = match.index;
    if (at > cursor) spans.push({ text: text.slice(cursor, at), code: false, strong: false });
    const token = match[0];
    const code = token.startsWith("`");
    spans.push({ text: token.slice(code ? 1 : 2, code ? -1 : -2), code, strong: !code });
    cursor = at + token.length;
  }
  if (cursor < text.length) spans.push({ text: text.slice(cursor), code: false, strong: false });
  return spans;
}

/* --- who the operator is reading ---------------------------------------- */

/** The filter's value for "show everything". */
export const EVERY_AGENT = "";

/**
 * The conversation narrowed to one agent.
 *
 * Both halves of the route count: watching `builder-2` means watching what it
 * was told as much as what it said, and a filter that only matched the sender
 * would hide the assignment that explains the reply.
 *
 * Grouping is recomputed rather than inherited, because two messages that were
 * not adjacent in the whole feed are adjacent in this one.
 */
export function filterFeed(entries: ChatEntry[], handle: string): ChatEntry[] {
  if (handle === EVERY_AGENT) return entries;
  const kept = entries.filter(
    (entry) => entry.from === handle || entry.to.split(", ").includes(handle) || entry.to === "all agents",
  );
  return kept.map((entry, index) => {
    const previous = kept[index - 1];
    return {
      ...entry,
      continues: previous !== undefined
        && previous.from === entry.from
        && previous.to === entry.to
        && entry.message.createdAt - previous.message.createdAt < GROUPING_WINDOW_MS,
    };
  });
}

/* --- addressing --------------------------------------------------------- */

/** The target selector's value for a broadcast. */
export const ALL_AGENTS = "all";

export interface TargetOption {
  /** `all`, or an agent id. */
  value: string;
  label: string;
  /** Role and honest current status, so a wedged agent is visibly wedged. */
  detail: string;
  /** An agent that can never take delivery again cannot be chosen. */
  disabled: boolean;
}

export function targetOptions(agents: SwarmAgentRecord[]): TargetOption[] {
  const reachable = agents.filter(agentCanReceive);
  return [
    {
      value: ALL_AGENTS,
      label: "All agents",
      detail: `${reachable.length} can still receive`,
      disabled: reachable.length === 0,
    },
    ...agents.map((agent) => ({
      value: agent.id,
      label: agentHandle(agents, agent.id),
      detail: `${displayRole(agent.role)} · ${readableStatus(agent.status)}`,
      disabled: !agentCanReceive(agent),
    })),
  ];
}

/**
 * The agent ids a chosen target really means.
 *
 * An exited, failed, stopped or wedged agent has no pane left to type into, so
 * addressing it only leaves the message queued forever — "all agents" is every
 * agent that can still receive, and a single target that has left resolves to
 * nobody rather than to a message that will never arrive.
 */
export function resolveTarget(agents: SwarmAgentRecord[], value: string): string[] {
  const reachable = agents.filter(agentCanReceive);
  if (value === ALL_AGENTS) return reachable.map((agent) => agent.id);
  return reachable.filter((agent) => agent.id === value).map((agent) => agent.id);
}

/* --- is the swarm up? --------------------------------------------------- */

export type SwarmConnectionState =
  | "empty"
  | "reconnecting"
  | "needs_person"
  | "starting"
  | "connected"
  | "partial"
  | "ended";

export interface SwarmConnection {
  state: SwarmConnectionState;
  /** One line for the header. Never claims more than the statuses support. */
  label: string;
  /** Agents in `ready` or `working`. */
  up: number;
  /** Agents still queued or launching. */
  starting: number;
  /** Agents whose pane is waiting on a person right now. */
  blocked: SwarmAgentRecord[];
  total: number;
}

const UP_STATUSES: SwarmAgentStatus[] = ["ready", "working"];
const STARTING_STATUSES: SwarmAgentStatus[] = ["queued", "launching"];

/** `needs_permission` reads as `needs permission`. */
export function readableStatus(status: string): string {
  return status.replace(/_/g, " ");
}

/**
 * One honest sentence about whether the squad is up.
 *
 * The ladder matters more than the words. A login, trust or permission prompt
 * outranks everything: it is not a slow start, it is a pane sitting still
 * until a person walks over to it, and burying that under "connecting…" is how
 * an operator waits ten minutes for a swarm that was never going to move.
 * "Swarm connected" is only said when every agent is ready or working — with
 * anyone short of that the count is given instead of a claim.
 *
 * `reconciled` is false until one advance pass has compared the stored agents
 * against the processes that exist. Until then the records are only what was
 * true when the app last closed, so nothing here may claim a pane is up.
 */
export function swarmConnection(
  agents: SwarmAgentRecord[],
  reconciled = true,
): SwarmConnection {
  const blocked = agents.filter(agentNeedsUser);
  const up = agents.filter((agent) => UP_STATUSES.includes(agent.status)).length;
  const starting = agents.filter((agent) => STARTING_STATUSES.includes(agent.status)).length;
  const gone = agents.filter((agent) => !agentCanReceive(agent)).length;
  const total = agents.length;
  const shape = { up, starting, blocked, total };

  if (total === 0) return { ...shape, state: "empty", label: "No agents yet" };
  if (!reconciled) {
    return {
      ...shape,
      // Nothing is claimed to be up, and no count is given: neither is known.
      up: 0,
      blocked: [],
      state: "reconnecting",
      label: "Checking which agents are still running…",
    };
  }
  if (blocked.length > 0) {
    return {
      ...shape,
      state: "needs_person",
      label: blocked.length === 1
        ? `${agentHandle(agents, blocked[0].id)} needs you`
        : `${blocked.length} agents need you`,
    };
  }
  if (starting > 0) {
    return { ...shape, state: "starting", label: `Connecting — ${up} of ${total} up` };
  }
  if (gone === total) return { ...shape, state: "ended", label: "Every agent has finished" };
  if (up === total) return { ...shape, state: "connected", label: "Swarm connected" };
  return { ...shape, state: "partial", label: `${up} of ${total} agents working` };
}

/* --- following the tail ------------------------------------------------- */

export interface ScrollGeometry {
  scrollTop: number;
  scrollHeight: number;
  clientHeight: number;
}

/**
 * How far off the bottom still counts as being at the bottom.
 *
 * Sub-pixel scroll heights and a half-drawn last bubble both leave a few
 * pixels of slack, and a feed that stops following because of two of them
 * looks broken.
 */
export const BOTTOM_SLACK_PX = 48;

export function isPinnedToBottom(view: ScrollGeometry): boolean {
  return view.scrollHeight - view.scrollTop - view.clientHeight <= BOTTOM_SLACK_PX;
}

export interface FeedPosition {
  /** Scroll to the newest message. */
  follow: boolean;
  /** Messages that landed while the reader was scrolled up. */
  unread: number;
}

/**
 * What the feed does when messages arrive.
 *
 * At the bottom means "show me the swarm working", so it follows. Scrolled up
 * means the operator is reading something, and yanking the view away
 * mid-sentence is the one thing a live feed must never do — those messages
 * become a count on the jump-to-latest pill instead.
 *
 * Takes the answer rather than the geometry because the question is about the
 * moment *before* the new message was laid out: measured afterwards, anything
 * taller than the slack reads as "they scrolled away" the instant it appears,
 * and the feed stops following for the rest of the run.
 */
export function nextFeedPosition(
  atBottom: boolean,
  arrived: number,
  unread: number,
): FeedPosition {
  if (atBottom) return { follow: true, unread: 0 };
  return { follow: false, unread: unread + Math.max(arrived, 0) };
}
