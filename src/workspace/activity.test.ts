/**
 * Switching workspaces while sessions run.
 *
 * The behaviour these cover is the point of the milestone: leaving a workspace
 * stops nothing, coming back shows what is really running, and no workspace can
 * read another's sessions however the two are keyed.
 */

import assert from "node:assert/strict";
import { test } from "node:test";
import type {
  RuntimeSessionRecord,
  TerminalConfiguration,
  WorkspaceConfiguration,
} from "../types";
import {
  agentTerminalKey,
  backgroundWorkspaceIds,
  basePaneKey,
  builderTerminalKey,
  chatTerminalKey,
  isBuilderTerminalKey,
  isChatTerminalKey,
  sessionsInWorkspace,
  withOpenedWorkspace,
  workspaceActivity,
  workspaceActivityLabel,
  workspaceSummaryLabel,
} from "./activity.ts";

import { patchOwnedSession } from "./session.ts";

test("agent chats use the session key that matches their transport", () => {
  assert.equal(agentTerminalKey("one", true), "agent-chat:one::chat");
  assert.equal(agentTerminalKey("one", false), "agent-chat:one");
});

/* --- fixtures --- */

function terminal(
  overrides: Partial<TerminalConfiguration> = {},
): TerminalConfiguration {
  return {
    id: "trm_wsc_1_0",
    paneId: "pane_0",
    position: 0,
    runtimeId: "claude-code",
    role: null,
    displayName: "Terminal 1",
    autoStart: false,
    createdAt: 1_000,
    ...overrides,
  };
}

function configuration(
  id: string,
  terminals: TerminalConfiguration[],
): WorkspaceConfiguration {
  return {
    id,
    projectId: "prj_1",
    name: `${id} workspace`,
    createdAt: 1_000,
    updatedAt: 1_000,
    lastOpenedAt: 1_000,
    productMode: "proofspace",
    layout: {
      presetId: "dual-runtime-team",
      rows: 2,
      columns: 2,
      terminalCount: terminals.length,
      custom: false,
      paneSizes: [],
    },
    terminals,
    setupVersion: 2,
    concurrency: {
      maximumConcurrentSessions: 8,
      autoStartAssignedTerminals: false,
      startupMode: "parallel",
      startupDelayMs: 200,
      stopAllOnWorkspaceClose: false,
      isolationMode: "sharedProjectFolder",
    },
  };
}

function session(
  overrides: Partial<RuntimeSessionRecord> = {},
): RuntimeSessionRecord {
  return {
    id: "ses_1",
    projectId: "prj_1",
    taskId: null,
    agentRole: "builder",
    runtimeId: "claude-code",
    runtimeName: "Claude Code",
    runtimeVersion: "2.1.220",
    executablePath: "/usr/local/bin/claude",
    workingDirectory: "/projects/proofstack",
    status: "running",
    startedAt: 1_000,
    completedAt: null,
    exitCode: null,
    terminationReason: null,
    terminalColumns: 80,
    terminalRows: 24,
    parentSessionId: null,
    agentRunId: null,
    workspaceConfigurationId: "wsc_1",
    terminalConfigurationId: "trm_wsc_1_0",
    ...overrides,
  };
}

/** Two workspaces of the same project, each with two panes. */
const ALPHA = configuration("wsc_1", [
  terminal({ id: "trm_wsc_1_0", position: 0 }),
  terminal({ id: "trm_wsc_1_1", position: 1, runtimeId: "codex-cli" }),
]);
const BETA = configuration("wsc_2", [
  terminal({ id: "trm_wsc_2_0", position: 0 }),
  terminal({ id: "trm_wsc_2_1", position: 1 }),
]);

/* --- background activity --- */

test("a workspace you are not looking at still counts its running sessions", () => {
  // Alpha is left running; Beta is the one on screen.
  const byTerminal = {
    trm_wsc_1_0: session({ id: "ses_a", status: "running" }),
    trm_wsc_1_1: session({
      id: "ses_b",
      status: "running",
      runtimeId: "codex-cli",
      runtimeName: "Codex CLI",
      terminalConfigurationId: "trm_wsc_1_1",
    }),
  };

  const alpha = workspaceActivity(ALPHA, byTerminal);
  assert.equal(alpha.terminals, 2);
  assert.equal(alpha.live, 2);
  assert.deepEqual(alpha.runtimeNames, ["Claude Code", "Codex CLI"]);

  // Leaving Alpha for Beta changes nothing about Alpha.
  assert.deepEqual(backgroundWorkspaceIds([ALPHA, BETA], byTerminal, "wsc_2"), [
    "wsc_1",
  ]);
  // And the workspace on screen is never reported as background activity.
  assert.deepEqual(backgroundWorkspaceIds([ALPHA, BETA], byTerminal, "wsc_1"), []);
});

test("returning to a workspace finds the same live sessions it was left with", () => {
  const byTerminal = {
    trm_wsc_1_0: session({ id: "ses_a", status: "running" }),
    trm_wsc_2_0: session({
      id: "ses_c",
      status: "running",
      workspaceConfigurationId: "wsc_2",
      terminalConfigurationId: "trm_wsc_2_0",
    }),
  };

  // Switch away and back: the records are never keyed by which workspace is
  // open, so the round trip is an identity.
  const before = sessionsInWorkspace(byTerminal, ALPHA).map((r) => r.id);
  const away = sessionsInWorkspace(byTerminal, BETA).map((r) => r.id);
  const after = sessionsInWorkspace(byTerminal, ALPHA).map((r) => r.id);

  assert.deepEqual(before, ["ses_a"]);
  assert.deepEqual(away, ["ses_c"]);
  assert.deepEqual(after, before);
});

test("a workspace never reads another workspace's sessions", () => {
  // A record that names Beta but sits under one of Alpha's pane keys — the
  // shape a leak would take. It belongs to neither.
  const leaked = {
    trm_wsc_1_0: session({
      id: "ses_leak",
      workspaceConfigurationId: "wsc_2",
    }),
  };

  assert.deepEqual(sessionsInWorkspace(leaked, ALPHA), []);
  assert.deepEqual(sessionsInWorkspace(leaked, BETA), []);
  assert.equal(workspaceActivity(ALPHA, leaked).live, 0);
  assert.equal(workspaceActivity(BETA, leaked).live, 0);
});

test("a finished session stops being background activity", () => {
  const byTerminal = {
    trm_wsc_1_0: session({ id: "ses_a", status: "completed", exitCode: 0 }),
  };
  const activity = workspaceActivity(ALPHA, byTerminal);

  assert.equal(activity.live, 0);
  assert.deepEqual(activity.runtimeNames, []);
  assert.deepEqual(backgroundWorkspaceIds([ALPHA], byTerminal, null), []);
});

test("a session that exits in the background is still routed to its own pane", () => {
  // The exit arrives while another workspace is on screen. Nothing about the
  // switch changes where the event lands.
  const byTerminal = {
    trm_wsc_1_0: session({ id: "ses_a", status: "running" }),
    trm_wsc_2_0: session({
      id: "ses_c",
      status: "running",
      workspaceConfigurationId: "wsc_2",
      terminalConfigurationId: "trm_wsc_2_0",
    }),
  };
  const owners = new Map([
    ["ses_a", "trm_wsc_1_0"],
    ["ses_c", "trm_wsc_2_0"],
  ]);

  const patched = patchOwnedSession(byTerminal, owners, "ses_a", (record) => ({
    ...record,
    status: "completed",
    exitCode: 0,
  }));

  assert.equal(patched.trm_wsc_1_0.status, "completed");
  // The workspace on screen is untouched.
  assert.equal(patched.trm_wsc_2_0.status, "running");
  assert.equal(workspaceActivity(BETA, patched).live, 1);
});

/* --- sidebar rendering --- */

test("the sidebar summary says what a workspace is, then what it is doing", () => {
  const idle = workspaceActivity(ALPHA, {});
  assert.equal(workspaceSummaryLabel(idle), "2 terminals");
  // Nothing running means no status line at all, rather than "0 running".
  assert.equal(workspaceActivityLabel(idle), null);

  const oneUp = workspaceActivity(ALPHA, {
    trm_wsc_1_0: session({ id: "ses_a" }),
  });
  assert.equal(workspaceActivityLabel(oneUp), "1 running · Claude Code");

  const both = workspaceActivity(ALPHA, {
    trm_wsc_1_0: session({ id: "ses_a" }),
    trm_wsc_1_1: session({
      id: "ses_b",
      runtimeName: "Codex CLI",
      terminalConfigurationId: "trm_wsc_1_1",
    }),
  });
  assert.equal(workspaceActivityLabel(both), "2 running · Claude Code, Codex CLI");

  assert.equal(
    workspaceSummaryLabel(workspaceActivity(configuration("wsc_3", [terminal()]), {})),
    "1 terminal",
  );
});

test("a starting or stopping session counts as running in the sidebar", () => {
  for (const status of ["preparing", "starting", "stopping"] as const) {
    const activity = workspaceActivity(ALPHA, {
      trm_wsc_1_0: session({ status }),
    });
    assert.equal(activity.live, 1, status);
  }
});

/* --- workspace selection --- */

test("opening a workspace leaves the sidebar order alone", () => {
  const reopened = { ...ALPHA, lastOpenedAt: 9_999 };
  const after = withOpenedWorkspace([ALPHA, BETA], reopened);

  // Same order, updated record: the row you are about to click stays put.
  assert.deepEqual(
    after.map((entry) => entry.id),
    ["wsc_1", "wsc_2"],
  );
  assert.equal(after[0].lastOpenedAt, 9_999);

  // Switching to the second one does not promote it either.
  assert.deepEqual(
    withOpenedWorkspace(after, BETA).map((entry) => entry.id),
    ["wsc_1", "wsc_2"],
  );
});

test("a workspace that is not in the list yet is added at the front", () => {
  const created = configuration("wsc_9", [terminal()]);
  assert.deepEqual(
    withOpenedWorkspace([ALPHA, BETA], created).map((entry) => entry.id),
    ["wsc_9", "wsc_1", "wsc_2"],
  );
});

/* --- the plain command centre's Builder pane --- */

test("two projects never share the Builder pane's session entry", () => {
  const alpha = builderTerminalKey("prj_1");
  const beta = builderTerminalKey("prj_2");

  assert.notEqual(alpha, beta);
  assert.ok(isBuilderTerminalKey(alpha));
  // A saved workspace's pane keys are terminal ids and are never mistaken for it.
  assert.equal(isBuilderTerminalKey("trm_wsc_1_0"), false);

  const byTerminal = { [alpha]: session({ workspaceConfigurationId: null }) };
  assert.equal(byTerminal[beta], undefined);
});

/* --- one pane, two surfaces --- */

test("a pane with a terminal and a chat companion counts once", () => {
  const chatKey = chatTerminalKey("trm_wsc_1_0");
  assert.equal(basePaneKey(chatKey), "trm_wsc_1_0");
  assert.equal(isChatTerminalKey(chatKey), true);
  assert.equal(isChatTerminalKey("trm_wsc_1_0"), false);

  const byTerminal = {
    trm_wsc_1_0: session({ id: "ses_term" }),
    [chatKey]: session({ id: "ses_chat", transport: "pipes" }),
  };
  const activity = workspaceActivity(ALPHA, byTerminal);
  assert.equal(activity.live, 1);
  // Both processes are still visible as sessions of the workspace.
  assert.equal(sessionsInWorkspace(byTerminal, ALPHA).length, 2);
});

test("a pane with only a chat companion still reads as live", () => {
  const byTerminal = {
    [chatTerminalKey("trm_wsc_1_1")]: session({
      id: "ses_chat_only",
      transport: "pipes",
      terminalConfigurationId: "trm_wsc_1_1",
    }),
  };
  assert.equal(workspaceActivity(ALPHA, byTerminal).live, 1);
});
