/**
 * The products the titlebar switcher hops between.
 *
 * The segmented control in the titlebar used to switch *within* a workspace —
 * Agent / Code / Chat, a view of one grid. It is now the app's top-level
 * product navigation: Agent, Swarm, ProofSpace and Check, one tab per product,
 * always on screen. Each tab routes to that product's own entry point; which
 * tab is current is derived from the route, never stored beside it, so the
 * switcher and the address bar cannot disagree.
 *
 * Pure logic, no imports from the app, so it runs under `node --test`.
 */

import type { ProductRoute } from "./routing";

export type ProductTab = "agent" | "swarm" | "proofspace" | "check";

/** Stable display order; the titlebar gives each product one equal segment. */
export const PRODUCT_TABS: ReadonlyArray<ProductTab> = [
  "agent",
  "swarm",
  "proofspace",
  "check",
];

export const PRODUCT_TAB_LABELS: Readonly<Record<ProductTab, string>> = {
  agent: "Agent",
  swarm: "Swarm",
  proofspace: "Code",
  check: "Check",
};

/** What each segment means, for its tooltip — the words alone are one label short. */
export const PRODUCT_TAB_HINTS: Readonly<Record<ProductTab, string>> = {
  agent: "Chat with an agent that uses your plugins",
  swarm: "Set up a ProofSwarm",
  proofspace: "Open Code",
  check: "Run ProofCheck on your product",
};

/**
 * Which tab reads as current for a route.
 *
 * Null on Home, Settings and Routines — those are not products, so none of
 * the segments is selected rather than one of them lying about where you are.
 */
export function productTabFor(route: ProductRoute): ProductTab | null {
  if (route.mode === "agent") return "agent";
  if (route.mode === "proofswarm") return "swarm";
  if (route.mode === "proofspace") return "proofspace";
  if (route.mode === "proofcheck") return "check";
  return null;
}
