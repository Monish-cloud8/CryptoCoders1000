import { agentChatCapable, byUsefulness } from "./agents.ts";
import type { RuntimeDetection } from "../types";

const NATIVE_SUMMARY_RUNTIME_IDS = new Set([
  "claude-code",
  "codex-cli",
  "opencode",
]);

/**
 * Resolves the runtime that is allowed to write a pane's private activity
 * label. An explicit Settings choice always wins, including a configured
 * custom or discovered CLI. Auto Select stays conservative because it has no
 * user-selected provider to drive when a runtime only exposes a terminal UI.
 */
export function activitySummaryProviderId(
  runtimes: RuntimeDetection[] | null,
  configuredDefaultId: string | null,
  runningRuntimeId: string | null = null,
): string | null {
  if (configuredDefaultId !== null) {
    return configuredDefaultId === "terminal" ? null : configuredDefaultId;
  }

  const detected = (runtimes ?? [])
    .filter(agentChatCapable)
    .sort(byUsefulness)[0];
  if (detected !== undefined) return detected.runtimeId;

  return runningRuntimeId !== null &&
    NATIVE_SUMMARY_RUNTIME_IDS.has(runningRuntimeId)
    ? runningRuntimeId
    : null;
}
