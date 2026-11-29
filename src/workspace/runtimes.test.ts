import assert from "node:assert/strict";
import { test } from "node:test";
import { detectionFixture } from "./detectionFixture.ts";
import type { RuntimeDetection } from "../types";
import { builderPaneModel } from "./panes.ts";
import {
  READINESS_LABELS,
  builderRuntimeMessage,
  isReady,
  runtimeLabel,
  runtimeSummary,
} from "./runtimes.ts";

const detection = detectionFixture;

const notInstalled = detection({
  runtimeId: "codex-cli",
  displayName: "Codex CLI",
  kind: "codexCli",
  installationStatus: "notInstalled",
  authenticationStatus: "unknown",
  readiness: "installationRequired",
  executablePath: null,
  version: null,
  authenticationMethodSummary: null,
  loginCommand: "codex login",
});

const signedOut = detection({
  authenticationStatus: "notAuthenticated",
  readiness: "authenticationRequired",
  authenticationMethodSummary: null,
});

test("every readiness state has wording that does not rely on colour", () => {
  for (const label of Object.values(READINESS_LABELS)) {
    assert.ok(label.length > 0);
  }
  assert.equal(READINESS_LABELS.ready, "Ready to launch");
  assert.equal(READINESS_LABELS.checkFailed, "Readiness unknown");
});

test("a runtime is only ready when detection said so", () => {
  assert.equal(isReady(detection()), true);
  assert.equal(isReady(signedOut), false);
  assert.equal(isReady(notInstalled), false);
  assert.equal(isReady(detection({ readiness: "checkFailed" })), false);
  assert.equal(isReady(detection({ readiness: "unsupportedVersion" })), false);
});

test("a runtime without a version is named without inventing one", () => {
  assert.equal(runtimeLabel(detection()), "Claude Code 2.1.220");
  assert.equal(runtimeLabel(notInstalled), "Codex CLI");
});

test("the summary is null until detection has actually run", () => {
  assert.equal(runtimeSummary(null), null);
  assert.equal(
    builderRuntimeMessage(null),
    "Checking which coding-agent CLIs are installed…",
  );
});

test("the summary reports each runtime's real state", () => {
  const summary = runtimeSummary([detection(), notInstalled]);

  assert.ok(summary?.includes("Claude Code 2.1.220 · Ready to launch"));
  assert.ok(summary?.includes("Codex CLI · Installation required"));
});

test("nothing installed is said plainly", () => {
  const message = builderRuntimeMessage([notInstalled]);

  assert.match(message, /No coding-agent CLI was detected/);
  assert.match(message, /refresh detection in Settings/i);
});

test("an installed but signed-out runtime is not called ready", () => {
  const message = builderRuntimeMessage([signedOut]);

  assert.match(message, /installed but not signed in/);
  assert.doesNotMatch(message, /ready/i);
});

test("a runtime that can be launched is named, with its version", () => {
  const message = builderRuntimeMessage([detection()]);

  assert.match(message, /Claude Code 2\.1\.220 is ready/);
});

/// Twelve agents would be a paragraph, so past two the count carries it.
test("a long list of ready agents is counted rather than recited", () => {
  const many = ["a", "b", "c"].map((suffix) =>
    detection({ runtimeId: `agent-${suffix}`, displayName: `Agent ${suffix}` }),
  );

  const message = builderRuntimeMessage(many);

  assert.match(message, /3 agents are ready/);
  assert.doesNotMatch(message, /Agent a/);
});

/// An agent whose sign-in could not be confirmed is still startable, and the
/// pane says so rather than reporting nothing available.
test("an unconfirmed sign-in still counts as ready to start", () => {
  const message = builderRuntimeMessage([
    detection({ readiness: "unverified", authenticationStatus: "unsupported" }),
  ]);

  assert.match(message, /is ready/);
});

test("an unconfirmed runtime is never upgraded to ready", () => {
  const message = builderRuntimeMessage([
    detection({ readiness: "checkFailed", authenticationStatus: "unknown" }),
  ]);

  assert.match(message, /could not confirm it is ready/);
  assert.doesNotMatch(message, /signed in/);
});

test("detecting a ready runtime does not activate the builder pane", () => {
  const model = builderPaneModel([detection()]);

  assert.equal(model.status, "notStarted");
  assert.equal(model.statusLabel, "Not started");
  assert.equal(model.runtimeId, null, "a pane claimed a session runtime");
  assert.equal(model.modelId, null);
  assert.deepEqual(model.events, []);
  assert.deepEqual(model.filesChanged, []);
  assert.equal(model.estimatedCostUsd, null);
  assert.match(model.message, /own official interface/i);

  const [action] = model.actions;
  assert.equal(action.id, "start-builder");
  assert.equal(action.disabled, true, "a detected runtime enabled the builder");
});

test("the builder pane reports what was detected", () => {
  const model = builderPaneModel([detection(), notInstalled]);

  assert.ok(model.runtimeSummary?.includes("Claude Code 2.1.220"));
  assert.ok(model.runtimeSummary?.includes("Codex CLI"));
  assert.match(model.message, /Claude Code 2\.1\.220 is ready/);
});

test("with no detection yet the builder pane claims nothing", () => {
  const model = builderPaneModel();

  assert.equal(model.runtimeSummary, null);
  assert.equal(model.status, "notStarted");
  assert.match(model.message, /Checking which coding-agent CLIs/);
});
