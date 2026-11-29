import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import {
  PRIMARY_NAV,
  activeNavId,
  canToggleRail,
  isRailed,
  navRoute,
  runtimeStatus,
  shellContext,
} from "./shell.ts";
import { parseProductRoute } from "./routing.ts";
import type { RuntimeDetection, WorkspaceConfiguration } from "../types.ts";

const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8");

function configuration(id: string, name: string): WorkspaceConfiguration {
  return { id, name } as WorkspaceConfiguration;
}

function detection(readiness: RuntimeDetection["readiness"]): RuntimeDetection {
  return { readiness } as RuntimeDetection;
}

test("every primary route keeps one, and only one, selected nav item", () => {
  for (const path of ["/", "/proofspace", "/proofspace/wsc-1", "/proofswarm", "/proofswarm/sw-1"]) {
    const route = parseProductRoute(path);
    const current = activeNavId(route, false);
    const selected = PRIMARY_NAV.filter((item) => item.id === current);
    assert.equal(selected.length, 1, `${path} selected ${selected.length} items`);
  }

  assert.equal(activeNavId(parseProductRoute("/proofswarm"), false), "proofswarm");
  assert.equal(activeNavId(parseProductRoute("/proofspace/a"), false), "proofspace");
  // An unknown path lands on the ProofSpace default, so that is what is current.
  assert.equal(activeNavId(parseProductRoute("/nonsense"), false), "proofspace");
  // Settings takes the selection rather than leaving ProofSpace falsely current.
  assert.equal(activeNavId(parseProductRoute("/"), true), "settings");
});

test("primary items round trip to the routes they claim", () => {
  assert.deepEqual(navRoute("home"), { mode: "home" });
  assert.deepEqual(navRoute("proofspace"), { mode: "proofspace", workspaceId: null });
  assert.deepEqual(navRoute("proofswarm"), { mode: "proofswarm", swarmId: null });
});

test("mode switching hides neither mode's record, and never a session count", () => {
  const space = configuration("wsc-1", "Terminals");
  const swarm = configuration("sw-1", "Commander");

  const inSpace = shellContext(parseProductRoute("/proofspace/wsc-1"), space, swarm, 3);
  assert.equal(inSpace.workspace?.id, "wsc-1");
  assert.equal(inSpace.swarm, null);
  assert.equal(inSpace.liveSessions, 3);

  const inSwarm = shellContext(parseProductRoute("/proofswarm/sw-1"), space, swarm, 3);
  assert.equal(inSwarm.swarm?.id, "sw-1");
  assert.equal(inSwarm.workspace, null);
  // The ProofSpace sessions are still running while ProofSwarm is on screen.
  assert.equal(inSwarm.liveSessions, 3);
});

test("a narrow window rails the sidebar without overwriting the preference", () => {
  // Collapse and expand, on a window with room for either.
  assert.equal(isRailed(false, true), true);
  assert.equal(isRailed(false, false), false);
  assert.equal(canToggleRail(false), true);

  // Too narrow: railed whatever was chosen, and there is nothing to toggle —
  // so the stored preference is never written over by a resize.
  assert.equal(isRailed(true, false), true);
  assert.equal(isRailed(true, true), true);
  assert.equal(canToggleRail(true), false);
});

test("runtime status names its state instead of relying on a colour", () => {
  assert.deepEqual(runtimeStatus(null), { tone: "checking", label: "Checking runtimes" });
  assert.deepEqual(runtimeStatus([]), { tone: "none", label: "No runtimes found" });
  assert.equal(runtimeStatus([detection("installationRequired")]).tone, "attention");
  assert.equal(
    runtimeStatus([detection("ready"), detection("checkFailed")]).label,
    "1 of 2 runtimes ready",
  );
});

/**
 * The sidebar went missing in ProofSwarm because a route-scoped rule hid it,
 * which no behavioural test could see. This reads the stylesheet instead.
 */
test("no route hides the sidebar or the shell's own navigation", () => {
  const hidden = styles
    .split("\n")
    .filter((line) => /\.wside\b[^{]*\{[^}]*display:\s*none/.test(line));
  assert.deepEqual(hidden, []);
  assert.equal(/\.app\[data-product=[^\]]*\]\s*>\s*\.wside/.test(styles), false);
});
