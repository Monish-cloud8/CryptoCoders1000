import assert from "node:assert/strict";
import { test } from "node:test";
import { detectionFixture, TERMINAL_ONLY } from "./detectionFixture.ts";
import { activitySummaryProviderId } from "./activitySummary.ts";

test("an explicit default runtime is the activity summarizer", () => {
  const provider = activitySummaryProviderId(
    [detectionFixture(), detectionFixture({ runtimeId: "codex-cli", displayName: "Codex" })],
    "codex-cli",
    "claude-code",
  );

  assert.equal(provider, "codex-cli");
});

test("an explicit custom or terminal-only default is the activity summarizer", () => {
  const provider = activitySummaryProviderId(
    [
      detectionFixture({
        runtimeId: "custom-cli",
        displayName: "My Coding CLI",
        kind: "custom",
        capabilities: TERMINAL_ONLY,
      }),
    ],
    "custom-cli",
  );

  assert.equal(provider, "custom-cli");
  assert.equal(
    activitySummaryProviderId(null, "cli-my-coding-tool"),
    "cli-my-coding-tool",
  );
});

test("Auto Select uses a detected structured provider", () => {
  const nativeCapabilities = {
    ...detectionFixture().capabilities,
    mcp: true,
  };
  const provider = activitySummaryProviderId(
    [
      detectionFixture({
        runtimeId: "codex-cli",
        displayName: "Codex",
        capabilities: nativeCapabilities,
      }),
      detectionFixture({ capabilities: nativeCapabilities }),
    ],
    null,
  );

  assert.equal(provider, "claude-code");
});

test("Auto Select does not guess a terminal-only provider", () => {
  assert.equal(
    activitySummaryProviderId(
      [detectionFixture({ capabilities: TERMINAL_ONLY })],
      null,
    ),
    null,
  );
});

test("a native running runtime remains usable while detection is loading", () => {
  assert.equal(activitySummaryProviderId(null, null, "codex-cli"), "codex-cli");
  assert.equal(activitySummaryProviderId(null, null, "bash"), null);
});
