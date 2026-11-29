import assert from "node:assert/strict";
import test from "node:test";
import {
  MAX_SWARM_WORLD_AGENTS,
  projectFolderName,
  swarmWorldActivityStatus,
  swarmWorldCameraPlan,
  swarmWorldHasRecentOutput,
  swarmWorldLayout,
  swarmWorldMovementBounds,
  swarmWorldOperatorSpawn,
  swarmWorldRuntimeStatus,
  swarmWorldStandingPosition,
} from "./swarmWorld.ts";
import type { TerminalActivitySnapshot } from "../types.ts";

function distance(
  a: readonly [number, number],
  b: readonly [number, number],
): number {
  return Math.hypot(a[0] - b[0], a[1] - b[1]);
}

for (const count of [5, 10, 15]) {
  test(`world layout keeps ${count} real stations separated around one circle`, () => {
    const layout = swarmWorldLayout(count);
    assert.equal(layout.stations.length, count);
    assert.equal(layout.count, count);

    for (let index = 0; index < count; index += 1) {
      const current = layout.stations[index];
      const next = layout.stations[(index + 1) % count];
      assert.ok(
        distance(current.chair, next.chair) > 1.8,
        `chairs ${index} and ${(index + 1) % count} overlap at ${count} agents`,
      );
      assert.ok(
        distance(current.monitor, next.monitor) > 1.25,
        `monitors ${index} and ${(index + 1) % count} overlap at ${count} agents`,
      );
    }
  });

  test(`world camera keeps ${count} agents in a padded third-person range`, () => {
    const layout = swarmWorldLayout(count);
    const camera = swarmWorldCameraPlan(layout);
    const contentRadius = layout.tableRadius + 2.35;
    assert.ok(camera.minDistance > 3, "camera must never collapse into first-person");
    assert.ok(camera.followDistance >= 7.8, "default third-person view should start comfortably zoomed out");
    assert.ok(camera.followDistance >= camera.minDistance);
    assert.ok(camera.maxDistance > camera.followDistance);
    assert.ok(camera.overviewDistance > contentRadius * 1.35);
  });

  test(`world exposes the surrounding office as walkable space at ${count} agents`, () => {
    const layout = swarmWorldLayout(count);
    const bounds = swarmWorldMovementBounds(layout);
    assert.ok(bounds.maxX > 11, "side offices should be reachable beyond the old movement wall");
    assert.ok(bounds.maxZ > 10, "front office should be reachable beyond the old movement wall");
    assert.ok(bounds.minZ < -9.5, "display-wall side should remain broadly traversable");
    assert.ok(
      bounds.tableExclusionRadius < layout.tableRadius + 0.6,
      "table collision should not block the whole chair/agent ring",
    );
  });

  test(`focused agent fully clears its chair without entering the table at ${count} agents`, () => {
    const layout = swarmWorldLayout(count);
    for (const station of layout.stations) {
      const standing = swarmWorldStandingPosition(station);
      assert.ok(
        distance(standing, station.chair) > 0.98,
        `standing agent still overlaps chair ${station.index} at ${count} agents`,
      );
      assert.ok(
        Math.hypot(standing[0], standing[1]) > layout.tableRadius + 0.32,
        `standing agent enters the collaboration table at ${count} agents`,
      );
    }
  });
}

for (let count = 1; count <= MAX_SWARM_WORLD_AGENTS; count += 1) {
  test(`operator spawn stays outside the shared table at ${count} agents`, () => {
    const layout = swarmWorldLayout(count);
    const [x, z] = swarmWorldOperatorSpawn(layout);
    assert.ok(
      Math.hypot(x, z) > layout.tableRadius + 1.15,
      `operator spawn intersects the ${count}-agent collaboration table`,
    );
  });
}

test("world layout clamps records beyond the supported visual ceiling", () => {
  assert.equal(swarmWorldLayout(MAX_SWARM_WORLD_AGENTS + 9).stations.length, MAX_SWARM_WORLD_AGENTS);
});

test("world runtime status never leaves a dead terminal labeled working", () => {
  assert.equal(swarmWorldRuntimeStatus("working", "running", true), "working");
  assert.equal(swarmWorldRuntimeStatus("working", "starting", true), "launching");
  assert.equal(swarmWorldRuntimeStatus("working", "preparing", true), "launching");
  assert.equal(swarmWorldRuntimeStatus("working", "waitingForConfirmation", true), "needs_permission");
  assert.equal(swarmWorldRuntimeStatus("working", "stopping", true), "stopped");
  assert.equal(swarmWorldRuntimeStatus("working", "stopped", true), "stopped");
  assert.equal(swarmWorldRuntimeStatus("working", "failed", true), "failed");
  assert.equal(swarmWorldRuntimeStatus("working", "completed", true), "exited");
  assert.equal(swarmWorldRuntimeStatus("working", null, true), "exited");
  assert.equal(swarmWorldRuntimeStatus("queued", null, false), "queued");
});

function activity(
  currentCommandStatus: TerminalActivitySnapshot["currentCommandStatus"],
): TerminalActivitySnapshot {
  return {
    terminalId: "terminal-1",
    sessionId: "session-1",
    projectId: "project-1",
    workspaceConfigurationId: "workspace-1",
    agentId: "builder-1",
    workspacePath: "/workspace",
    currentTask: currentCommandStatus === "running" ? "Running npm test" : null,
    currentCommand: currentCommandStatus === null ? null : "npm test",
    currentCommandStatus,
    activeFile: null,
    files: [],
    git: null,
    status: "working",
    attribution: "reliable",
    attributionNotice: null,
    updatedAt: 10_000,
    revision: 1,
  };
}

test("world only claims active work when the live terminal has command-proven activity", () => {
  assert.equal(
    swarmWorldActivityStatus("working", "running", true, activity("running"), false),
    "working",
  );
  assert.equal(
    swarmWorldActivityStatus("working", "running", true, activity("lastObserved"), false),
    "ready",
  );
  assert.equal(
    swarmWorldActivityStatus("working", "running", true, activity(null), false),
    "ready",
  );
  assert.equal(
    swarmWorldActivityStatus("working", "running", true, null, false),
    "ready",
  );
  assert.equal(
    swarmWorldActivityStatus("working", "running", true, null, true),
    "working",
  );
});

test("world activity truth preserves lifecycle and non-working swarm states", () => {
  assert.equal(swarmWorldActivityStatus("working", "failed", true, activity("running"), true), "failed");
  assert.equal(swarmWorldActivityStatus("working", "stopped", true, activity("running"), true), "stopped");
  assert.equal(swarmWorldActivityStatus("working", "starting", true, activity("running"), true), "launching");
  assert.equal(swarmWorldActivityStatus("ready", "running", true, activity("running"), true), "ready");
  assert.equal(
    swarmWorldActivityStatus("awaiting_verification", "running", true, activity("running"), true),
    "awaiting_verification",
  );
});

test("world recent output ignores startup noise and settles after the shared quiet window", () => {
  const promptAt = 10_000;
  assert.equal(swarmWorldHasRecentOutput(null, 12_000, 12_000), false);
  assert.equal(swarmWorldHasRecentOutput(promptAt, 9_999, 12_000), false);
  assert.equal(swarmWorldHasRecentOutput(promptAt, 12_000, 12_001), true);
  assert.equal(swarmWorldHasRecentOutput(promptAt, 12_000, 20_000), false);
  assert.equal(swarmWorldHasRecentOutput(promptAt, 21_000, 20_000), false);
});

test("project display name comes from the active folder with a safe fallback", () => {
  assert.equal(projectFolderName("/Users/example/Desktop/proofstack-tauri/", "Friendly name"), "proofstack-tauri");
  assert.equal(projectFolderName("C:\\work\\ProofStack", "Friendly name"), "ProofStack");
  assert.equal(projectFolderName("", "Friendly name"), "Friendly name");
  assert.equal(projectFolderName("", ""), "FlagForge AI Project");
});
