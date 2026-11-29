/**
 * The account session: vocabulary and pure logic.
 *
 * The flow spans two machines: the account lives on the website, the session
 * lands here through Rust's localhost capture. This module owns the words for
 * that crossing — the statuses the app moves between, how a plan payload is
 * read, what the plan costs on each cycle, and when the app re-asks the site
 * what it is looking at.
 *
 * Everything here is pure, because the state machine that uses it
 * (`useAuth.ts`) is not, and only the pure half runs under `node --test`.
 */

import type { BillingCycle, Plan, SessionView } from "../types";

/**
 * Where the account flow can stand.
 *
 * `connecting` is the sign-in request in flight — the form is submitted and
 * Supabase has not answered. It is distinct from `signedOut` so the button
 * can show progress instead of inviting a second click.
 */
export type AuthStatus = "loading" | "signedOut" | "connecting" | "free" | "pro";

/** How often the app re-asks the site while a free account sits on the paywall. */
export const FREE_POLL_MS = 4_000;

/**
 * The one plan question the app ever asks. Only a plan the site positively
 * names Pro unlocks; anything else — free, unknown, a renamed tier — is free.
 */
export function normalizePlan(raw: unknown): Plan {
  return typeof raw === "string" && raw.trim().toLowerCase() === "pro"
    ? "pro"
    : "free";
}

/** Reads the billing cadence returned by the website's verified plan lookup. */
export function normalizeBillingCycle(raw: unknown): BillingCycle | null {
  if (typeof raw !== "string") return null;
  const value = raw.trim().toLowerCase();
  if (value === "monthly" || value === "month") return "monthly";
  if (value === "annual" || value === "year" || value === "yearly") {
    return "annual";
  }
  return null;
}

/**
 * Reads a session payload leniently. The documented shape comes from Rust,
 * but an event listener is a boundary, and a boundary that throws on an
 * unexpected field takes the whole account flow down with it.
 */
export function parseSessionView(raw: unknown): SessionView {
  const fallback: SessionView = {
    signedIn: false,
    email: null,
    name: null,
    plan: "free",
    interval: null,
  };
  if (typeof raw !== "object" || raw === null) return fallback;
  const record = raw as Record<string, unknown>;
  const readText = (value: unknown): string | null => {
    if (typeof value !== "string") return null;
    const trimmed = value.trim();
    return trimmed === "" ? null : trimmed;
  };
  return {
    signedIn: record.signedIn === true,
    email: readText(record.email),
    name: readText(record.name),
    plan: normalizePlan(record.plan),
    interval: normalizeBillingCycle(record.interval ?? record.billingInterval),
  };
}

/**
 * Whether the current status should be re-checked against the site. Only the
 * paywall polls: a sign-in now resolves inside its own request, and a Pro
 * account has nothing left to wait for.
 */
export function shouldPoll(status: AuthStatus): boolean {
  return status === "free";
}

export function pollIntervalFor(_status: AuthStatus): number {
  return FREE_POLL_MS;
}

/* --- The plan, as the paywall states it -----------------------------------
   These values mirror the website's shared pricing source. */

export interface PlanPrice {
  /** The monthly anchor, struck through. */
  was: string;
  /** What the plan costs per month on this cycle. */
  now: string;
  /** The per-month suffix, beside `now`. */
  per: string;
  /** The billing sentence under the price. */
  billed: string;
  /** The checkout query the site expects for this cycle. */
  cycle: BillingCycle;
}

export function priceFor(cycle: BillingCycle): PlanPrice {
  if (cycle === "annual") {
    return {
      was: "$20",
      now: "$15",
      per: "/month",
      billed: "Billed annually as $180.",
      cycle: "annual",
    };
  }
  return {
    was: "$30",
    now: "$20",
    per: "/month",
    billed: "Billed monthly.",
    cycle: "monthly",
  };
}

/** The feature list on the paywall card, in the order the card reads. */
export const PRO_FEATURES: ReadonlyArray<string> = [
  "All six tools — Space, Swarm, Agent, Voice, Check, Shot",
  "Unlimited agents, workspaces, and chats",
  "Claude Code, Codex, Gemini CLI — your CLIs, your keys",
  "Push-to-talk dictation",
  "Vulnerability scans on every diff",
  "Early access to new features",
  "Priority email support",
];

/**
 * The name the account row shows.
 *
 * The session carries the profile name when Supabase has one (OAuth accounts
 * usually do; password accounts often do not), and falls back to the part of
 * the email a person actually typed — the local part reads as a name in a
 * sidebar in a way the domain never does.
 */
export function accountDisplayName(session: SessionView | null): string {
  const name = session?.name?.trim();
  if (name) return name;
  const local = session?.email?.split("@")[0].trim();
  if (local) return local;
  return "Account";
}
