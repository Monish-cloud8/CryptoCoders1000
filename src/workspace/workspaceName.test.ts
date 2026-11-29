import assert from "node:assert/strict";
import { test } from "node:test";
import {
  displayWorkspaceName,
  isAutoName,
  runtimeShortName,
  workspaceName,
} from "./workspaceName.ts";
import type {
  RuntimeDetection,
  TerminalConfiguration,
  WorkspaceConfiguration,
} from "../types.ts";

const terminal = (over: Partial<TerminalConfiguration> = {}): TerminalConfiguration => ({
  id: "t",
  paneId: "p",
  position: 0,
  runtimeId: null,
  role: null,
  displayName: "Terminal 1",
  autoStart: false,
  workingDir: null,
  createdAt: 0,
  ...over,
});

const workspace = (terminals: TerminalConfiguration[]): WorkspaceConfiguration => ({
  id: "w",
  projectId: "proj",
  name: "proofstack web — 6 terminals",
  createdAt: 0,
  updatedAt: 0,
  lastOpenedAt: 0,
  productMode: "proofspace",
  layout: {
    presetId: "custom",
    rows: 2,
    columns: 3,
    terminalCount: terminals.length,
    custom: true,
    paneSizes: [],
  },
  terminals,
  setupVersion: 1,
  concurrency: {
    maximumConcurrentSessions: terminals.length,
    autoStartAssignedTerminals: false,
    startupMode: "manual",
    startupDelayMs: 0,
    stopAllOnWorkspaceClose: false,
    isolationMode: "sharedProjectFolder",
  },
});

const runtimes: RuntimeDetection[] = [
  { runtimeId: "claude-code", displayName: "Claude Code" },
  { runtimeId: "opencode", displayName: "OpenCode" },
  { runtimeId: "grok-build", displayName: "Grok Build" },
].map((entry) => ({
  runtimeId: entry.runtimeId,
  displayName: entry.displayName,
  iconKey: "claude",
  kind: "cli",
  installationStatus: "installed",
  authenticationStatus: "authenticated",
  readiness: "ready",
  executablePath: null,
  version: null,
  authenticationMethodSummary: null,
  authenticationMethod: "cliManaged",
  capabilities: {
    interactivePty: true,
    headless: false,
    structuredOutput: false,
    sessionResume: false,
    modelSelection: false,
    mcp: false,
    approvalHandling: false,
    usageReporting: false,
  },
  outputFormats: ["terminal"],
  confidence: "documented",
  launchArguments: [],
  configured: false,
  forwardedEnvironmentNames: [],
  warnings: [],
  note: null,
  checkedAt: "0",
  loginCommand: "",
  documentationUrl: "",
}));

test("a known agent shortens to a name, an unknown one falls back", () => {
  assert.equal(runtimeShortName("claude-code", "Claude Code"), "Claude");
  assert.equal(runtimeShortName("opencode", "OpenCode"), "Open Code");
  assert.equal(runtimeShortName("grok-build", "Grok Build"), "Grok");
  assert.equal(runtimeShortName("mystery", "Mystery CLI"), "Mystery CLI");
});

test("every pane on one agent names that agent", () => {
  const name = workspaceName(
    workspace([
      terminal({ id: "1", runtimeId: "claude-code" }),
      terminal({ id: "2", runtimeId: "claude-code" }),
    ]),
    runtimes,
  );
  assert.equal(name, "Claude");
});

test("a mix of agents names them both", () => {
  const name = workspaceName(
    workspace([
      terminal({ id: "1", runtimeId: "claude-code" }),
      terminal({ id: "2", runtimeId: "opencode" }),
    ]),
    runtimes,
  );
  assert.equal(name, "Claude · Open Code");
});

test("an unassigned pane is left out of the name", () => {
  const name = workspaceName(
    workspace([
      terminal({ id: "1", runtimeId: "claude-code" }),
      terminal({ id: "2", runtimeId: null }),
    ]),
    runtimes,
  );
  assert.equal(name, "Claude");
});

test("a single pane names its agent", () => {
  const name = workspaceName(
    workspace([terminal({ id: "1", runtimeId: "grok-build" })]),
    runtimes,
  );
  assert.equal(name, "Grok");
});

test("no agents reads as unassigned", () => {
  assert.equal(workspaceName(workspace([]), runtimes), "Unassigned");
});

test("a user's own name is kept, an auto name is replaced", () => {
  const auto = workspace([terminal({ id: "1", runtimeId: "claude-code" })]);
  assert.equal(displayWorkspaceName(auto, runtimes), "Claude");

  const custom = workspace([terminal({ id: "1", runtimeId: "claude-code" })]);
  custom.name = "Release night";
  assert.equal(displayWorkspaceName(custom, runtimes), "Release night");
});

test("auto names are recognised in both old and new forms", () => {
  assert.equal(isAutoName("6 terminals"), true);
  assert.equal(isAutoName("1 terminal"), true);
  assert.equal(isAutoName("proofstack web — 6 terminals"), true);
  assert.equal(isAutoName("proofstack web - 6 terminals"), true);
  assert.equal(isAutoName("Claude"), false);
  assert.equal(isAutoName("My workspace"), false);
});
