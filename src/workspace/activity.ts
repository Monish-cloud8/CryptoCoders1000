/**
 * What a workspace is doing while you are not looking at it.
 *
 * Leaving a workspace no longer stops anything, so the sidebar has to be able
 * to say — honestly and cheaply — that a workspace you are not in still has
 * processes running. Everything here is derived from session records FlagForge AI
 * actually holds; nothing is invented, and a workspace only ever counts the
 * sessions that name both it and one of its own panes.
 *
 * Pure and dependency-free (types only) so it can be unit tested with
 * `node --test`.
 */

import { isSessionLive } from "./session.ts";
import type { RuntimeSessionRecord, WorkspaceConfiguration } from "../types";

const BUILDER_KEY_PREFIX = "builder-pane:";
const AGENT_KEY_PREFIX = "agent-chat:";

/**
 * The pane key for the plain command centre's Builder, scoped to its project.
 *
 * Saved workspaces key their panes by terminal id, which is unique per
 * workspace. The Builder pane has no terminal configuration, so without this
 * scope two projects would share one entry and the second would open showing
 * the first one's session.
 */
export function builderTerminalKey(projectId: string): string {
  return `${BUILDER_KEY_PREFIX}${projectId}`;
}

export function isBuilderTerminalKey(terminalId: string): boolean {
  return terminalId.startsWith(BUILDER_KEY_PREFIX);
}

/**
 * One pane, two surfaces. A pane's terminal session sits under its own id and
 * its chat companion under this derived key, so the two coexist in the same
 * map without either shadowing the other — and everything that counts panes
 * keeps counting panes.
 */
const CHAT_KEY_SUFFIX = "::chat";

export function chatTerminalKey(terminalId: string): string {
  return `${terminalId}${CHAT_KEY_SUFFIX}`;
}

/** Agent chats use the chat companion key only for structured pipe sessions. */
export function agentTerminalKey(chatId: string, structured: boolean): string {
  const terminalId = `${AGENT_KEY_PREFIX}${chatId}`;
  return structured ? chatTerminalKey(terminalId) : terminalId;
}

export function isChatTerminalKey(key: string): boolean {
  return key.endsWith(CHAT_KEY_SUFFIX);
}

/** The pane id behind either surface key. */
export function basePaneKey(key: string): string {
  return isChatTerminalKey(key) ? key.slice(0, -CHAT_KEY_SUFFIX.length) : key;
}

export interface WorkspaceActivity {
  /** Panes the saved workspace has. Always the configuration's own count. */
  terminals: number;
  /** Panes with a process alive right now. Counted, never guessed. */
  live: number;
  /** Distinct runtimes behind those live sessions, in first-seen order. */
  runtimeNames: string[];
}

/**
 * The sessions belonging to one saved workspace.
 *
 * A session has to name the workspace *and* be held by one of that workspace's
 * own panes. Two conditions rather than one, so a stale record can never be
 * read into a workspace it does not belong to.
 */
export function sessionsInWorkspace(
  byTerminal: Readonly<Record<string, RuntimeSessionRecord>>,
  configuration: WorkspaceConfiguration,
): RuntimeSessionRecord[] {
  return configuration.terminals
    .flatMap((terminal) => [
      byTerminal[terminal.id],
      byTerminal[chatTerminalKey(terminal.id)],
    ])
    .filter(
      (record): record is RuntimeSessionRecord =>
        record !== undefined &&
        record.workspaceConfigurationId === configuration.id,
    );
}

export function workspaceActivity(
  configuration: WorkspaceConfiguration,
  byTerminal: Readonly<Record<string, RuntimeSessionRecord>>,
): WorkspaceActivity {
  // A pane is one unit however many of its surfaces are open: a pane with a
  // terminal and a chat companion running counts once, not twice.
  const isLiveHere = (record: RuntimeSessionRecord | undefined): boolean =>
    record !== undefined &&
    record.workspaceConfigurationId === configuration.id &&
    isSessionLive(record.status);
  const livePanes = configuration.terminals.filter(
    (terminal) =>
      isLiveHere(byTerminal[terminal.id]) ||
      isLiveHere(byTerminal[chatTerminalKey(terminal.id)]),
  ).length;

  const runtimeNames: string[] = [];
  for (const record of sessionsInWorkspace(byTerminal, configuration)) {
    if (!isSessionLive(record.status)) continue;
    if (!runtimeNames.includes(record.runtimeName)) {
      runtimeNames.push(record.runtimeName);
    }
  }
  return {
    terminals: configuration.terminals.length,
    live: livePanes,
    runtimeNames,
  };
}

/** The one line every workspace row shows. Structure, not status. */
export function workspaceSummaryLabel(activity: WorkspaceActivity): string {
  return `${activity.terminals} terminal${activity.terminals === 1 ? "" : "s"}`;
}

/**
 * The second line, shown only when there is something running. Null keeps the
 * row to a single quiet line rather than padding it with "0 running".
 */
export function workspaceActivityLabel(
  activity: WorkspaceActivity,
): string | null {
  if (activity.live === 0) return null;
  const running = `${activity.live} running`;
  return activity.runtimeNames.length === 0
    ? running
    : `${running} · ${activity.runtimeNames.join(", ")}`;
}

/**
 * The saved list after a workspace is opened.
 *
 * Opening updates the record where it already sits. Switching is something you
 * now do constantly, and a list that reordered itself on every switch would
 * move the row you were about to click. A workspace that is not in the list yet
 * — a brand new one — goes to the front.
 */
export function withOpenedWorkspace(
  configurations: ReadonlyArray<WorkspaceConfiguration>,
  opened: WorkspaceConfiguration,
): WorkspaceConfiguration[] {
  return configurations.some((entry) => entry.id === opened.id)
    ? configurations.map((entry) => (entry.id === opened.id ? opened : entry))
    : [opened, ...configurations];
}

/**
 * Every workspace with something alive in it, whether or not it is the one on
 * screen. This is the whole background-activity model: the sidebar reads it,
 * and nothing else changes behaviour because of it.
 */
export function backgroundWorkspaceIds(
  configurations: ReadonlyArray<WorkspaceConfiguration>,
  byTerminal: Readonly<Record<string, RuntimeSessionRecord>>,
  currentId: string | null,
): string[] {
  return configurations
    .filter(
      (configuration) =>
        configuration.id !== currentId &&
        workspaceActivity(configuration, byTerminal).live > 0,
    )
    .map((configuration) => configuration.id);
}
