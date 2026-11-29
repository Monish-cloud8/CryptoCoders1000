/**
 * What a saved workspace is *called* in the sidebar.
 *
 * A workspace lives inside a project directory, and the directory node already
 * says which directory it is. Repeating that in the workspace name — the old
 * "proofstack web — 6 terminals" — was the same fact twice, so the name is now
 * read off what actually differs between workspaces: the agents that run in
 * them. The pane count belongs to the directory node above, not the name.
 *
 * Pure and dependency-free (types only) so it runs under `node --test`.
 */

import type { RuntimeDetection, WorkspaceConfiguration } from "../types";

/**
 * The short, name-like form of each agent. The manifest's own display names
 * are phrases ("Claude Code", "GitHub Copilot CLI"); a workspace name reads as
 * a name, so the known agents get a short form and anything unknown falls back
 * to the display name FlagForge AI already reports.
 */
const RUNTIME_SHORT_NAMES: Readonly<Record<string, string>> = {
  "claude-code": "Claude",
  "codex-cli": "Codex",
  "gemini-cli": "Gemini",
  opencode: "Open Code",
  "cursor-cli": "Cursor",
  "kimi-cli": "Kimi",
  "grok-build": "Grok",
  antigravity: "Antigravity",
  "factory-droid": "Droid",
  "copilot-cli": "Copilot",
  "custom-cli": "Custom",
  terminal: "Terminal",
};

export function runtimeShortName(runtimeId: string, fallback: string): string {
  return RUNTIME_SHORT_NAMES[runtimeId] ?? fallback;
}

/**
 * Whether a stored name is one FlagForge AI suggested rather than one the user
 * typed. Suggested names are "6 terminals" (the current form) or the older
 * "proofstack web — 6 terminals"; both end in a bare count. A name that does
 * not is the user's own and is never rewritten.
 */
export function isAutoName(name: string): boolean {
  return /(?:^|[-–—]\s*)\d+ terminals?$/.test(name);
}

/**
 * The name a workspace's panes really describe.
 *
 * The agents are the part that differs between workspaces, so the name is the
 * agents: "Claude" for a grid of one, "Kimi · Claude Code" for a mix. It never
 * carries a pane count — that is the directory node's job — and it never
 * mentions the project, because the directory node above already does.
 */
export function workspaceName(
  configuration: WorkspaceConfiguration,
  runtimes: RuntimeDetection[] | null,
): string {
  const names: string[] = [];
  const seen = new Set<string>();
  for (const terminal of configuration.terminals) {
    if (terminal.runtimeId === null || seen.has(terminal.runtimeId)) continue;
    seen.add(terminal.runtimeId);
    const detected = (runtimes ?? []).find(
      (runtime) => runtime.runtimeId === terminal.runtimeId,
    );
    names.push(
      runtimeShortName(
        terminal.runtimeId,
        detected?.displayName ?? terminal.runtimeId,
      ),
    );
  }
  return names.length === 0 ? "Unassigned" : names.join(" · ");
}

/**
 * What the sidebar shows. A name the user typed is kept verbatim; a name the
 * wizard auto-filled is replaced by the derived one, so the directory above is
 * the only place the project is named.
 */
export function displayWorkspaceName(
  configuration: WorkspaceConfiguration,
  runtimes: RuntimeDetection[] | null,
): string {
  return isAutoName(configuration.name)
    ? workspaceName(configuration, runtimes)
    : configuration.name;
}
