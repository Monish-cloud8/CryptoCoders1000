/**
 * Copy and standing-instructions helpers for host-owned computer use.
 *
 * The renderer never invents a grant: `computerUseContextPrompt` only names
 * tools when the native status says the daemon is ready.
 */

import type { ComputerUseStatus } from "../types";

export type { ComputerUseStatus };

export const COMPUTER_USE_LEDE =
  "Let a directed Agent operate this Mac: open apps, click, type, and read the screen. Off until you enable it and grant Accessibility and Screen Recording to FlagForge AI.";

export const COMPUTER_USE_ENABLE_LABEL = "Enable computer use";

export const COMPUTER_USE_REMOTE_LABEL =
  "Allow agents started from the iPhone companion app to use computer use on this Mac.";

export const COMPUTER_USE_AGENT_ALLOW_LABEL = "Allow computer use";

export const COMPUTER_USE_COMPOSER_HINT = "Computer use is on for this agent.";

const READY_CONTEXT = [
  "FlagForge AI computer use is available for this Agent.",
  "Tools live on the computer-use MCP server. Prefer them over Bash for any GUI work.",
  "Loop: launch_app (bundle id); get_window_state for a fresh tree and screenshot; act with element_token; verify_state after every action. Pass session \"proofstack\" on tools that accept it.",
  "Do not steal focus. Ask before delivery_mode \"foreground\". Do not drive GUIs with Bash.",
].join("\n");

/** One-line standing for the settings status row and permission doctor. */
export function statusLabel(status: ComputerUseStatus): string {
  if (status.ready) return "Ready";
  if (!status.enabled) return "Off";
  if (status.driverPath === null) return "Driver missing";
  if (!status.accessibility && !status.screenRecording) {
    return "Needs Accessibility and Screen Recording";
  }
  if (!status.accessibility) return "Needs Accessibility";
  if (!status.screenRecording) return "Needs Screen Recording";
  if (!status.daemonRunning) return "Driver not running";
  return status.reason ?? "Not ready";
}

export function permissionLabel(granted: boolean): string {
  return granted ? "Granted" : "Missing";
}

/** Undefined means inherit the global setting (on when computer use is on). */
export function agentAllowsComputerUse(
  agent: { computerUse?: boolean } | null | undefined,
): boolean {
  return agent?.computerUse !== false;
}

export function computerUseActive(
  status: ComputerUseStatus | null | undefined,
  agent?: { computerUse?: boolean } | null,
): boolean {
  return status?.ready === true && agentAllowsComputerUse(agent);
}

/**
 * Standing instructions for a chat. Empty unless the native status is ready,
 * so a missing grant cannot be described as a working tool.
 */
export function computerUseContextPrompt(
  status: ComputerUseStatus | null | undefined,
): string {
  if (status == null || !status.ready) return "";
  return READY_CONTEXT;
}
