/**
 * How an agent is described and what may be done with it.
 *
 * Pure and dependency-free (types only) so it can be unit tested with
 * `node --test`. Every judgement here is a reading of what Rust detected —
 * nothing upgrades a detection into a claim FlagForge AI cannot back. In
 * particular `launchable` is deliberately wider than `ready`: an agent whose
 * sign-in state could not be confirmed still launches, because its own first
 * screen is the honest place to find out.
 */

import type {
  AgentOverride,
  RuntimeCapability,
  RuntimeDetection,
  RuntimeReadiness,
  WorkingDirectoryMode,
} from "../types.ts";
import { CAPABILITY_LABELS } from "../types.ts";

/** The four states a user is shown, whatever Rust distinguished internally. */
export type AgentState =
  | "installed"
  | "notInstalled"
  | "authenticationRequired"
  | "unverified";

export function agentState(detection: RuntimeDetection): AgentState {
  switch (detection.readiness) {
    case "ready":
      return "installed";
    case "installationRequired":
      return "notInstalled";
    case "authenticationRequired":
      return "authenticationRequired";
    default:
      return "unverified";
  }
}

export const AGENT_STATE_LABELS: Record<AgentState, string> = {
  installed: "Installed",
  notInstalled: "Not installed",
  authenticationRequired: "Authentication required",
  unverified: "Unverified",
};

export type AgentTone = "idle" | "good" | "warn" | "bad";

export const AGENT_STATE_TONES: Record<AgentState, AgentTone> = {
  installed: "good",
  notInstalled: "idle",
  authenticationRequired: "warn",
  // Not a fault and not a success: it runs, we just cannot vouch for its
  // sign-in. Amber would read as a problem the user has to fix first.
  unverified: "idle",
};

/**
 * Whether a launch may be offered.
 *
 * `unverified` is included on purpose. Fifteen of the seventeen CLIs document
 * no sign-in status command, so refusing them would leave the app able to
 * start two agents while listing seventeen. What FlagForge AI does confirm
 * before this returns true is that a real, runnable executable was found.
 */
export function launchable(detection: RuntimeDetection): boolean {
  return detection.readiness === "ready" || detection.readiness === "unverified";
}

/** Agent Mode never falls back to a terminal UI. */
export function agentChatCapable(detection: RuntimeDetection): boolean {
  const hasAdapter =
    detection.runtimeId === "claude-code" ||
    detection.runtimeId === "codex-cli" ||
    detection.runtimeId === "opencode";
  return (
    hasAdapter &&
    launchable(detection) &&
    detection.kind !== "shell" &&
    detection.capabilities.headless &&
    detection.capabilities.structuredOutput &&
    detection.capabilities.mcp
  );
}

/**
 * Every CLI an agent may run through. Agent Mode is a chat product, so a CLI
 * is offered only after FlagForge AI has a native structured adapter for it.
 */
export function agentProvider(detection: RuntimeDetection): boolean {
  return agentChatCapable(detection);
}

export function needsSignIn(detection: RuntimeDetection): boolean {
  return detection.readiness === "authenticationRequired";
}

export function isInstalled(detection: RuntimeDetection): boolean {
  return detection.installationStatus === "installed";
}

/** True when the user must supply the command before anything can run. */
export function needsConfiguration(detection: RuntimeDetection): boolean {
  return !isInstalled(detection) && detection.executablePath === null;
}

/** `Claude Code 2.1.220` when a version is known, the name alone otherwise. */
export function agentLabel(detection: RuntimeDetection): string {
  return detection.version === null
    ? detection.displayName
    : `${detection.displayName} ${detection.version}`;
}

/** The capabilities an agent actually claims, in a stable order. */
export function claimedCapabilities(detection: RuntimeDetection): string[] {
  return (Object.keys(CAPABILITY_LABELS) as Array<keyof RuntimeCapability>)
    .filter((name) => detection.capabilities[name])
    .map((name) => CAPABILITY_LABELS[name]);
}

/**
 * The command a launch would run, as one line the user can read back.
 * Shows the resolved executable, so a configured agent shows what it really is.
 */
export function launchCommand(detection: RuntimeDetection): string | null {
  if (detection.executablePath === null) return null;
  return [detection.executablePath, ...detection.launchArguments].join(" ");
}

/**
 * What to do about an agent that is not simply ready, in one sentence.
 * `null` when there is nothing to do.
 */
export function remediation(detection: RuntimeDetection): string | null {
  switch (agentState(detection)) {
    case "installed":
      return null;
    case "authenticationRequired":
      return detection.loginCommand === ""
        ? "Sign in with this CLI's own command, then refresh detection."
        : `Sign in with \`${detection.loginCommand}\`, then refresh detection.`;
    case "notInstalled":
      return needsConfiguration(detection)
        ? "FlagForge AI has no confirmed executable for this agent. Set one below and it will launch exactly what you name."
        : "Install this CLI, then refresh detection.";
    case "unverified":
      return isInstalled(detection)
        ? "Runnable, but FlagForge AI could not confirm its sign-in. It will ask you itself when it starts."
        : "FlagForge AI could not confirm this agent. Check it before assigning it a pane.";
  }
}

/** Agents first, sorted so what you can use is at the top. */
export function byUsefulness(
  left: RuntimeDetection,
  right: RuntimeDetection,
): number {
  const rank = (detection: RuntimeDetection) =>
    launchable(detection) ? 0 : needsSignIn(detection) ? 1 : 2;
  return rank(left) - rank(right) || left.displayName.localeCompare(right.displayName);
}

/**
 * The agents offered as a default: every installed one, plus whatever is
 * already stored as the default even when this machine no longer has it.
 *
 * A picker that quietly drops the current choice is a picker that lies about
 * what the app will reach for.
 *
 * The plain shell is never offered: it is a place a pane can open into, not an
 * agent — it plans nothing and proves nothing, so "default agent: Terminal"
 * would be a promise nothing keeps.
 */
export function defaultChoiceAgents(
  runtimes: RuntimeDetection[] | null,
  defaultAgentId: string | null,
): RuntimeDetection[] {
  return (runtimes ?? [])
    .filter(
      (detection) =>
        detection.kind !== "shell" &&
        (isInstalled(detection) || detection.runtimeId === defaultAgentId),
    )
    .sort(byUsefulness);
}

/** True for the standard terminal, which is a pane surface rather than an agent. */
export function isShell(detection: RuntimeDetection): boolean {
  return detection.kind === "shell";
}

/* --- editing an agent ---------------------------------------------------- */

/** An override as the editor holds it, before it is sent to Rust. */
export interface AgentDraft {
  executablePath: string;
  /** One argument per line, which is how a user reads a command. */
  argumentsText: string;
  /** Comma or newline separated variable names. Never values. */
  environmentText: string;
  displayName: string;
  iconKey: string;
  workingDirectory: string;
}

export function draftFrom(detection: RuntimeDetection): AgentDraft {
  return {
    executablePath: detection.configured ? (detection.executablePath ?? "") : "",
    argumentsText: detection.launchArguments.join("\n"),
    environmentText: detection.forwardedEnvironmentNames.join("\n"),
    displayName: "",
    iconKey: detection.iconKey,
    workingDirectory: "",
  };
}

/** Splits on newlines and commas, dropping blanks. */
export function splitList(text: string): string[] {
  return text
    .split(/[\n,]/)
    .map((entry) => entry.trim())
    .filter((entry) => entry.length > 0);
}

/**
 * Turns a draft into the override Rust validates.
 *
 * Nothing here is a security check — Rust refuses a bad value whatever this
 * does. It exists so the shape sent over the boundary is the shape Rust
 * expects, and so an empty field means "unset" rather than "empty string".
 */
export function overrideFrom(
  agentId: string,
  draft: AgentDraft,
): AgentOverride {
  const workingDirectory: WorkingDirectoryMode =
    draft.workingDirectory.trim() === ""
      ? "projectRoot"
      : { subdirectory: draft.workingDirectory.trim() };
  const blankToNull = (value: string) =>
    value.trim() === "" ? null : value.trim();

  return {
    agentId,
    executablePath: blankToNull(draft.executablePath),
    args: splitList(draft.argumentsText),
    environmentNames: splitList(draft.environmentText),
    displayName: blankToNull(draft.displayName),
    iconKey: blankToNull(draft.iconKey),
    workingDirectory,
  };
}

/**
 * A local objection to a draft, so the obvious mistakes are named next to the
 * field rather than bounced back from Rust. `null` means "nothing obvious" —
 * never "valid", which only Rust decides.
 */
export function draftObjection(
  detection: RuntimeDetection,
  draft: AgentDraft,
): string | null {
  const executable = draft.executablePath.trim();
  if (executable !== "" && !executable.startsWith("/")) {
    return "An executable must be an absolute path, starting with /.";
  }
  if (detection.kind === "custom" && executable === "") {
    return "A custom agent needs an executable before it can run.";
  }
  const badName = splitList(draft.environmentText).find(
    (name) => !/^[A-Z_][A-Z0-9_]*$/.test(name),
  );
  if (badName !== undefined) {
    return badName.includes("=")
      ? "Name the variable only — FlagForge AI reads its value from your shell and never stores it."
      : `\`${badName}\` is not a variable name. Use capitals, digits and underscores.`;
  }
  if (detection.kind !== "custom" && splitList(draft.environmentText).length > 0) {
    return "Only a custom agent forwards environment variables.";
  }
  const directory = draft.workingDirectory.trim();
  if (directory.startsWith("/") || directory.split("/").includes("..")) {
    return "A working directory must stay inside the project folder.";
  }
  return null;
}

/* --- the fleet at a glance ------------------------------------------------ */

export interface AgentSummary {
  launchable: number;
  total: number;
  label: string;
}

export function summarize(
  detections: RuntimeDetection[] | null,
): AgentSummary | null {
  if (detections === null) return null;
  const count = detections.filter(launchable).length;
  return {
    launchable: count,
    total: detections.length,
    label:
      count === 0
        ? "No agent is ready"
        : `${count} of ${detections.length} agents ready`,
  };
}

/** Readiness a screen reader can hear, never colour alone. */
export const READINESS_ANNOUNCEMENTS: Record<RuntimeReadiness, string> = {
  ready: "Installed and signed in",
  installationRequired: "Not installed",
  authenticationRequired: "Installed, not signed in",
  unverified: "Installed, sign-in not confirmed",
  unsupportedVersion: "Unsupported version",
  checkFailed: "Could not be checked",
};
