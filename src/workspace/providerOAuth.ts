import type {
  OAuthConfigView,
  OAuthFlowStatus,
  PluginConnectFlow,
} from "../types";

/**
 * The ProofStack-owned side of one provider's OAuth connection.
 *
 * The authorization-code/PKCE loop itself runs in Rust (`oauth_session.rs`):
 * one loopback listener catches the provider's redirect, exchanges the code,
 * and stores both tokens in the OS keychain. This module only decides what the
 * renderer should do next — offer the official sign-in or keep the manual
 * path, and how to read each status poll while it waits for the browser.
 *
 * Nothing here ever sees a token. The native status types are metadata-only.
 */

/**
 * Whether FlagForge AI itself can run this provider's OAuth, decided by what the
 * native layer resolved from the environment. When false the provider keeps
 * its existing manual or CLI-managed path, and is never shown as
 * OAuth-connected without a real credential.
 */
export function offersProofStackOAuth(config: OAuthConfigView | null): boolean {
  return config !== null && config.configured;
}

/**
 * Hosted MCP OAuth that FlagForge AI can start from the row's Authenticate
 * button. These providers do not ask for a pasted key or client secret —
 * clicking Authenticate opens the vendor's authorize page.
 *
 * `oauthClient` is excluded: those vendors still need the user's own client
 * ID and secret before any browser sign-in can start.
 */
export function usesBrowserAuthorization(flow: PluginConnectFlow): boolean {
  return flow === "authorize";
}

/** What one polled native status means for the person waiting on it. */
export type OAuthPollOutcome =
  | {
      kind: "keepWaiting";
      authorizationUrl: string;
      /** Epoch seconds after which the pending request is stale. */
      expiresAt: number;
    }
  | { kind: "connected"; accountLabel: string | null; scopes: string[] }
  | { kind: "failed"; error: string }
  | { kind: "idle" };

/** Reduces one status poll to the single thing the UI should do with it. */
export function pollOutcome(status: OAuthFlowStatus | null): OAuthPollOutcome {
  if (status === null) return { kind: "idle" };
  switch (status.kind) {
    case "pending":
      return {
        kind: "keepWaiting",
        authorizationUrl: status.authorizationUrl,
        expiresAt: status.expiresAt,
      };
    case "completed":
      return {
        kind: "connected",
        accountLabel: status.accountLabel,
        scopes: status.scopes,
      };
    case "failed":
      return { kind: "failed", error: status.error };
  }
}

/**
 * Poll cadence in milliseconds. The loopback callback lands the instant the
 * browser redirects, so poll quickly while that round-trip is expected, then
 * ease off so a flow the person walked away from does not hammer the native
 * layer.
 */
export function nextPollDelayMs(attempt: number): number {
  if (attempt < 5) return 500;
  if (attempt < 20) return 1000;
  return 2000;
}

/**
 * Whether the pending request has aged out. A stale request can never
 * validate, so the UI stops waiting and offers to start again rather than
 * polling forever.
 */
export function pendingExpired(expiresAt: number, nowSecs: number): boolean {
  return nowSecs >= expiresAt;
}

/**
 * The message a waiting person sees. Names the provider, never a token, and
 * points at the browser where the actual sign-in happens.
 */
export function waitingLine(displayName: string): string {
  return `Waiting for ${displayName} to send you back…`;
}
