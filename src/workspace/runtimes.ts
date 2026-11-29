/**
 * How a detected CLI runtime is described in the UI.
 *
 * Pure and dependency-free (types only) so it can be unit tested with
 * `node --test`. Detection reports what the official CLI says about itself;
 * nothing here upgrades that into a claim FlagForge AI cannot back — in
 * particular, "ready" is the narrow reading (installed *and* confirmed signed
 * in), which is not the same question as whether a launch may be offered. That
 * one is `launchable`, and `agents.ts` explains why the two differ.
 */

import type {
  RuntimeAuthenticationStatus,
  RuntimeDetection,
  RuntimeInstallationStatus,
  RuntimeReadiness,
} from "../types";
import { launchable } from "./agents.ts";

export const INSTALLATION_LABELS: Record<RuntimeInstallationStatus, string> = {
  installed: "Installed",
  notInstalled: "Not installed",
  invalid: "Installed but not runnable",
  unknown: "Unknown",
};

export const AUTHENTICATION_LABELS: Record<
  RuntimeAuthenticationStatus,
  string
> = {
  authenticated: "Signed in",
  notAuthenticated: "Not signed in",
  unsupported: "Not reported by this CLI",
  unknown: "Unknown",
  checkFailed: "Could not be checked",
};

export const READINESS_LABELS: Record<RuntimeReadiness, string> = {
  ready: "Ready to launch",
  installationRequired: "Installation required",
  authenticationRequired: "Sign-in required",
  unverified: "Sign-in not confirmed",
  unsupportedVersion: "Unsupported version",
  checkFailed: "Readiness unknown",
};

export type RuntimeTone = "idle" | "good" | "warn" | "bad";

export const READINESS_TONES: Record<RuntimeReadiness, RuntimeTone> = {
  ready: "good",
  installationRequired: "idle",
  authenticationRequired: "warn",
  // Neither good nor bad: it runs, FlagForge AI simply cannot vouch for its
  // sign-in. Amber would read as a problem to fix before starting it.
  unverified: "idle",
  unsupportedVersion: "warn",
  checkFailed: "bad",
};

/** True only when the CLI itself reported both installed and signed in. */
export function isReady(detection: RuntimeDetection): boolean {
  return detection.readiness === "ready";
}

/**
 * Whether a launch may be offered — wider than [`isReady`] on purpose.
 * Defined in `agents.ts`, re-exported here so the older call sites that read
 * from this module do not have to know that.
 */
export { launchable };

export function needsSignIn(detection: RuntimeDetection): boolean {
  return detection.readiness === "authenticationRequired";
}

/** `Claude Code 2.1.220` when a version is known, the name alone otherwise. */
export function runtimeLabel(detection: RuntimeDetection): string {
  return detection.version === null
    ? detection.displayName
    : `${detection.displayName} ${detection.version}`;
}

/**
 * One compact line per runtime for the workspace, e.g.
 * `Claude Code 2.1.220 · Ready to launch`.
 */
export function runtimeSummary(
  detections: RuntimeDetection[] | null,
): string | null {
  if (detections === null) return null;
  if (detections.length === 0) return "No runtimes are configured.";
  return detections
    .map(
      (detection) =>
        `${runtimeLabel(detection)} · ${READINESS_LABELS[detection.readiness]}`,
    )
    .join("  ·  ");
}

/**
 * What the Builder pane says about runtimes.
 *
 * Names only what was detected. With nineteen agents in the list, naming every
 * one of them would be a paragraph, so the count carries it past two.
 */
export function builderRuntimeMessage(
  detections: RuntimeDetection[] | null,
): string {
  if (detections === null) {
    return "Checking which coding-agent CLIs are installed…";
  }

  const ready = detections.filter(launchable);
  if (ready.length > 0) {
    const names =
      ready.length <= 2
        ? ready.map(runtimeLabel).join(" and ")
        : `${ready.length} agents`;
    return `${names} ${ready.length === 1 ? "is" : "are"} ready. Start one to begin.`;
  }

  const signIn = detections.filter(needsSignIn);
  if (signIn.length > 0) {
    const names =
      signIn.length <= 2
        ? signIn.map((detection) => detection.displayName).join(" and ")
        : `${signIn.length} agents`;
    return `${names} ${signIn.length === 1 ? "is" : "are"} installed but not signed in. Sign in with the CLI's own command, then refresh detection in Settings.`;
  }

  const installed = detections.filter(
    (detection) => detection.installationStatus === "installed",
  );
  if (installed.length > 0) {
    return "A coding-agent CLI is installed, but FlagForge AI could not confirm it is ready. See Settings.";
  }

  return "No coding-agent CLI was detected. Install one, then refresh detection in Settings.";
}
