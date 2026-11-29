import assert from "node:assert/strict";
import { test } from "node:test";
import {
  nextPollDelayMs,
  offersProofStackOAuth,
  pendingExpired,
  pollOutcome,
  usesBrowserAuthorization,
  waitingLine,
} from "./providerOAuth.ts";
import type { OAuthConfigView, OAuthFlowStatus } from "../types.ts";

function config(configured: boolean): OAuthConfigView {
  return {
    providerId: "linear",
    configured,
    authorizationEndpoint: configured ? "https://linear.app/oauth/authorize" : null,
    redirectUri: configured ? "http://127.0.0.1:43123/oauth/callback" : null,
    scopes: configured ? ["read"] : [],
    pkce: "required",
    tokenEndpointAuth: "clientSecretBasic",
    configurationError: configured
      ? null
      : "UNVERIFIED — CONFIGURATION REQUIRED: linear OAuth configuration is missing CLIENT_ID.",
  };
}

test("only a configured provider offers ProofStack-owned OAuth", () => {
  assert.equal(offersProofStackOAuth(config(true)), true);
  assert.equal(offersProofStackOAuth(config(false)), false);
  assert.equal(offersProofStackOAuth(null), false);
});

test("only keyless hosted OAuth starts from Authenticate", () => {
  assert.equal(usesBrowserAuthorization("authorize"), true);
  assert.equal(usesBrowserAuthorization("oauthClient"), false);
  assert.equal(usesBrowserAuthorization("pasteKey"), false);
  assert.equal(usesBrowserAuthorization("database"), false);
  assert.equal(usesBrowserAuthorization("enable"), false);
  assert.equal(usesBrowserAuthorization("configurable"), false);
});

test("a pending status keeps the flow waiting with the URL to open", () => {
  const status: OAuthFlowStatus = {
    kind: "pending",
    providerId: "linear",
    authorizationUrl: "https://linear.app/oauth/authorize?client_id=x",
    expiresAt: 1_700_000_600,
  };
  assert.deepEqual(pollOutcome(status), {
    kind: "keepWaiting",
    authorizationUrl: "https://linear.app/oauth/authorize?client_id=x",
    expiresAt: 1_700_000_600,
  });
});

test("a completed status reports the account, and never a token", () => {
  const status: OAuthFlowStatus = {
    kind: "completed",
    providerId: "linear",
    accountLabel: "octocat",
    expiresAt: 1_700_003_600,
    scopes: ["read"],
  };
  const outcome = pollOutcome(status);
  assert.deepEqual(outcome, {
    kind: "connected",
    accountLabel: "octocat",
    scopes: ["read"],
  });
  assert.ok(!JSON.stringify(outcome).toLowerCase().includes("token"));
});

test("a failed status surfaces the provider's safe error", () => {
  const status: OAuthFlowStatus = {
    kind: "failed",
    providerId: "linear",
    error: "Authorization was denied by the provider.",
  };
  assert.deepEqual(pollOutcome(status), {
    kind: "failed",
    error: "Authorization was denied by the provider.",
  });
});

test("no status at all means the flow is idle", () => {
  assert.deepEqual(pollOutcome(null), { kind: "idle" });
});

test("polling is fast at first and eases off", () => {
  assert.equal(nextPollDelayMs(0), 500);
  assert.equal(nextPollDelayMs(4), 500);
  assert.equal(nextPollDelayMs(5), 1000);
  assert.equal(nextPollDelayMs(19), 1000);
  assert.equal(nextPollDelayMs(20), 2000);
  assert.equal(nextPollDelayMs(500), 2000);
});

test("a pending request is expired once the clock passes it", () => {
  assert.equal(pendingExpired(100, 99), false);
  assert.equal(pendingExpired(100, 100), true);
  assert.equal(pendingExpired(100, 101), true);
});

test("the waiting line names the provider and nothing secret", () => {
  const line = waitingLine("Linear");
  assert.ok(line.includes("Linear"));
  assert.ok(!line.toLowerCase().includes("token"));
});
