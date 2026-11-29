import assert from "node:assert/strict";
import { test } from "node:test";
import {
  COMPUTER_USE_COMPOSER_HINT,
  COMPUTER_USE_LEDE,
  COMPUTER_USE_REMOTE_LABEL,
  agentAllowsComputerUse,
  computerUseActive,
  computerUseContextPrompt,
  permissionLabel,
  statusLabel,
  type ComputerUseStatus,
} from "./computerUse.ts";

function status(overrides: Partial<ComputerUseStatus> = {}): ComputerUseStatus {
  return {
    enabled: false,
    allowRemoteComputerUse: false,
    accessibility: false,
    screenRecording: false,
    driverPath: null,
    daemonRunning: false,
    ready: false,
    reason: "Computer use is turned off.",
    ...overrides,
  };
}

test("statusLabel is Ready only when the native status is ready", () => {
  assert.equal(
    statusLabel(
      status({
        enabled: true,
        accessibility: true,
        screenRecording: true,
        driverPath: "/usr/local/bin/cua-driver",
        daemonRunning: true,
        ready: true,
        reason: null,
      }),
    ),
    "Ready",
  );
});

test("statusLabel is Off when computer use is disabled", () => {
  assert.equal(statusLabel(status()), "Off");
});

test("statusLabel names the missing grant", () => {
  assert.equal(
    statusLabel(
      status({
        enabled: true,
        driverPath: "/usr/local/bin/cua-driver",
        reason: "Grant Accessibility to FlagForge AI in System Settings.",
      }),
    ),
    "Needs Accessibility and Screen Recording",
  );
  assert.equal(
    statusLabel(
      status({
        enabled: true,
        driverPath: "/usr/local/bin/cua-driver",
        accessibility: true,
        reason: "Grant Screen Recording to FlagForge AI in System Settings.",
      }),
    ),
    "Needs Screen Recording",
  );
});

test("statusLabel names a missing driver", () => {
  assert.equal(statusLabel(status({ enabled: true })), "Driver missing");
});

test("permissionLabel is Granted or Missing", () => {
  assert.equal(permissionLabel(true), "Granted");
  assert.equal(permissionLabel(false), "Missing");
});

test("computerUseContextPrompt is empty when not ready", () => {
  assert.equal(computerUseContextPrompt(null), "");
  assert.equal(computerUseContextPrompt(undefined), "");
  assert.equal(computerUseContextPrompt(status()), "");
  assert.equal(
    computerUseContextPrompt(
      status({
        enabled: true,
        accessibility: true,
        screenRecording: true,
        driverPath: "/usr/local/bin/cua-driver",
        daemonRunning: true,
        ready: false,
        reason: "The computer-use driver is not running yet.",
      }),
    ),
    "",
  );
});

test("computerUseContextPrompt names tools only when ready", () => {
  const prompt = computerUseContextPrompt(
    status({
      enabled: true,
      accessibility: true,
      screenRecording: true,
      driverPath: "/usr/local/bin/cua-driver",
      daemonRunning: true,
      ready: true,
      reason: null,
    }),
  );
  assert.match(prompt, /computer-use MCP/);
  assert.match(prompt, /launch_app/);
  assert.doesNotMatch(prompt, /turned off/i);
});

test("an agent inherits computer use unless it opted out", () => {
  assert.equal(agentAllowsComputerUse(undefined), true);
  assert.equal(agentAllowsComputerUse({}), true);
  assert.equal(agentAllowsComputerUse({ computerUse: undefined }), true);
  assert.equal(agentAllowsComputerUse({ computerUse: true }), true);
  assert.equal(agentAllowsComputerUse({ computerUse: false }), false);
});

test("computerUseActive requires a ready host and an allowing agent", () => {
  const ready = status({ ready: true, enabled: true });
  assert.equal(computerUseActive(ready), true);
  assert.equal(computerUseActive(ready, { computerUse: false }), false);
  assert.equal(computerUseActive(status({ ready: false })), false);
  assert.equal(computerUseActive(null), false);
});

test("copy helpers keep the settings and composer wording", () => {
  assert.match(COMPUTER_USE_LEDE, /Accessibility and Screen Recording/);
  assert.match(COMPUTER_USE_REMOTE_LABEL, /iPhone companion app/);
  assert.equal(COMPUTER_USE_COMPOSER_HINT, "Computer use is on for this agent.");
});
