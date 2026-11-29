/**
 * The application shell's navigation model.
 *
 * One place decides which primary destination is current and what the
 * contextual group has to show, so no route can quietly render without the
 * sidebar again. Pure: no React, no DOM, no capability of its own — switching
 * modes moves navigation state and nothing else, and sessions stay owned by
 * Rust exactly as they were.
 */

import type { ProductRoute } from "./routing";
import type { RuntimeDetection, WorkspaceConfiguration } from "../types";

export type NavId =
  | "release"
  | "agent"
  | "home"
  | "dashboard"
  | "updates"
  | "proofspace"
  | "proofswarm"
  | "routines"
  | "skills"
  | "plugins"
  | "proofcheck"
  | "account"
  | "settings";

export interface NavItem {
  id: NavId;
  label: string;
  /** Short line under the label, shown only when the sidebar is expanded. */
  hint: string;
}

/** Exactly the three product destinations, in the order they are learned. */
export const PRIMARY_NAV: ReadonlyArray<NavItem> = [
  { id: "home", label: "Home", hint: "Choose a mode" },
  { id: "proofspace", label: "Code", hint: "Visible terminals" },
  { id: "proofswarm", label: "ProofSwarm", hint: "Coordinated agents" },
];

/**
 * Which primary item is selected. Settings is a destination of its own, so it
 * takes the selection rather than leaving Home falsely marked as current.
 */
export function activeNavId(route: ProductRoute, settingsOpen: boolean): NavId {
  return settingsOpen ? "settings" : route.mode;
}

/** Where a primary item goes. Settings has no product route of its own. */
export function navRoute(id: Exclude<NavId, "settings">): ProductRoute {
  if (id === "release") return { mode: "release" };
  if (id === "dashboard") return { mode: "dashboard" };
  if (id === "updates") return { mode: "updates" };
  if (id === "proofspace") return { mode: "proofspace", workspaceId: null };
  if (id === "proofswarm") return { mode: "proofswarm", swarmId: null };
  if (id === "routines") return { mode: "routines" };
  if (id === "skills") return { mode: "skills" };
  if (id === "plugins") return { mode: "plugins" };
  if (id === "proofcheck") return { mode: "proofcheck" };
  if (id === "account") return { mode: "account" };
  return { mode: "home" };
}

export interface ShellContext {
  /** The ProofSpace workspace on screen, if any. */
  workspace: WorkspaceConfiguration | null;
  /** The ProofSwarm workspace on screen, if any. */
  swarm: WorkspaceConfiguration | null;
  /** Panes with a process alive right now, across every saved workspace. */
  liveSessions: number;
}

/**
 * What the contextual group shows for the current route. Both modes keep their
 * own record: leaving ProofSpace for ProofSwarm does not clear the workspace,
 * because its sessions are still running.
 */
export function shellContext(
  route: ProductRoute,
  workspace: WorkspaceConfiguration | null,
  swarm: WorkspaceConfiguration | null,
  liveSessions: number,
): ShellContext {
  return {
    workspace: route.mode === "proofswarm" ? null : workspace,
    swarm: route.mode === "proofswarm" ? swarm : null,
    liveSessions,
  };
}

/**
 * Whether the sidebar is an icon rail right now.
 *
 * A window too narrow for a full sidebar forces the rail, and it does so
 * without touching the stored preference — so widening the window restores
 * whatever the user actually chose.
 */
export function isRailed(narrowWindow: boolean, collapsedPreference: boolean): boolean {
  return narrowWindow || collapsedPreference;
}

/** False when the window is forcing the rail: there is nothing to toggle. */
export function canToggleRail(narrowWindow: boolean): boolean {
  return !narrowWindow;
}

/**
 * A path shortened from the middle, for chrome that has one line to give it.
 *
 * The two ends of a path are the parts that identify it — the root says where
 * you are, the leaf says what you are on. A plain trailing ellipsis throws the
 * leaf away, which is the half that was actually being read.
 */
export function middleTruncate(value: string, limit = 44): string {
  if (limit < 5 || value.length <= limit) return value;
  // The leaf gets the larger share of whatever is left after the ellipsis.
  const room = limit - 1;
  const tail = Math.ceil(room / 2);
  return `${value.slice(0, room - tail)}…${value.slice(value.length - tail)}`;
}

export type RuntimeTone = "ready" | "attention" | "none" | "checking";

export interface RuntimeStatus {
  tone: RuntimeTone;
  /** Written for a screen reader as much as for the eye: never colour alone. */
  label: string;
}

/** The one runtime line the sidebar foot and Home both read. */
export function runtimeStatus(
  detections: RuntimeDetection[] | null,
): RuntimeStatus {
  if (detections === null) return { tone: "checking", label: "Checking runtimes" };
  const ready = detections.filter((entry) => entry.readiness === "ready").length;
  if (detections.length === 0) return { tone: "none", label: "No runtimes found" };
  if (ready === 0) return { tone: "attention", label: "No runtime ready" };
  return {
    tone: "ready",
    label: `${ready} of ${detections.length} runtime${detections.length === 1 ? "" : "s"} ready`,
  };
}
