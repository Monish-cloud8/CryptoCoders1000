import assert from "node:assert/strict";
import { test } from "node:test";
import {
  LAST_ROUTE_KEY,
  commitProductRoute,
  parseProductRoute,
  productRoutePath,
  restoredProductRoute,
  leavesRouteOrphaned,
  showsOpenWorkspace,
  type ProductRoute,
} from "./routing.ts";

test("the root lands on ProofSpace, and ProofSpace and ProofSwarm keep isolated routes", () => {
  // There is no launcher any more: an unknown or empty path opens ProofSpace,
  // the same place a fresh launch starts.
  assert.deepEqual(parseProductRoute("/"), {
    mode: "proofspace",
    workspaceId: null,
  });
  assert.deepEqual(parseProductRoute("/proofspace"), {
    mode: "proofspace",
    workspaceId: null,
  });
  assert.deepEqual(parseProductRoute("/proofspace/work%20one"), {
    mode: "proofspace",
    workspaceId: "work one",
  });
  assert.deepEqual(parseProductRoute("/proofswarm/swarm-1"), {
    mode: "proofswarm",
    swarmId: "swarm-1",
  });
});

test("deep links round trip without mixing record ids", () => {
  assert.equal(
    productRoutePath({ mode: "proofspace", workspaceId: "workspace/a" }),
    "/proofspace/workspace%2Fa",
  );
  assert.equal(
    productRoutePath({ mode: "proofswarm", swarmId: "swarm/a" }),
    "/proofswarm/swarm%2Fa",
  );
});

test("app restart restores last product mode from the shell root", () => {
  assert.deepEqual(restoredProductRoute("/", "/proofswarm/swarm-1"), {
    mode: "proofswarm",
    swarmId: "swarm-1",
  });
  assert.deepEqual(restoredProductRoute("/proofspace/wsc-1", "/proofswarm"), {
    mode: "proofspace",
    workspaceId: "wsc-1",
  });
  assert.deepEqual(restoredProductRoute("/", "/"), {
    mode: "proofspace",
    workspaceId: null,
  });
});

test("the removed Control route falls back to ProofSpace for links and saved routes", () => {
  const defaultRoute = { mode: "proofspace", workspaceId: null };
  assert.deepEqual(parseProductRoute("/control"), defaultRoute);
  assert.deepEqual(restoredProductRoute("/", "/control"), defaultRoute);
});

test("legacy account links and restored account routes open ProofSpace", () => {
  const workspace = { mode: "proofspace", workspaceId: null };
  assert.deepEqual(parseProductRoute("/account"), workspace);
  assert.deepEqual(restoredProductRoute("/", "/account"), workspace);
});

test("proofcheck routes parse, print, and survive a restart", () => {
  assert.deepEqual(parseProductRoute("/proofcheck"), { mode: "proofcheck" });
  assert.equal(productRoutePath({ mode: "proofcheck" }), "/proofcheck");
  // The restore allowlist is a separate list from the parser; a mode missing
  // from it silently loses its route on every app restart.
  assert.deepEqual(restoredProductRoute("/", "/proofcheck"), {
    mode: "proofcheck",
  });
});

test("skills routes parse, print, and survive a restart", () => {
  assert.deepEqual(parseProductRoute("/skills"), { mode: "skills" });
  assert.equal(productRoutePath({ mode: "skills" }), "/skills");
  assert.deepEqual(restoredProductRoute("/", "/skills"), { mode: "skills" });
});

test("routines routes parse, print, and survive a restart", () => {
  assert.deepEqual(parseProductRoute("/routines"), { mode: "routines" });
  assert.equal(productRoutePath({ mode: "routines" }), "/routines");
  assert.deepEqual(restoredProductRoute("/", "/routines"), {
    mode: "routines",
  });
});

test("agent routes parse, print, and survive a restart", () => {
  assert.deepEqual(parseProductRoute("/agent"), { mode: "agent" });
  assert.equal(productRoutePath({ mode: "agent" }), "/agent");
  assert.deepEqual(restoredProductRoute("/", "/agent"), { mode: "agent" });
});

test("dashboard routes parse, print, and survive a restart", () => {
  assert.deepEqual(parseProductRoute("/dashboard"), { mode: "dashboard" });
  assert.equal(productRoutePath({ mode: "dashboard" }), "/dashboard");
  assert.deepEqual(restoredProductRoute("/", "/dashboard"), {
    mode: "dashboard",
  });
});

test("updates routes parse, print, and survive a restart", () => {
  assert.deepEqual(parseProductRoute("/updates"), { mode: "updates" });
  assert.equal(productRoutePath({ mode: "updates" }), "/updates");
  assert.deepEqual(restoredProductRoute("/", "/updates"), {
    mode: "updates",
  });
});

test("a second workspace can be created after the first one is open", () => {
  const inSetup: ProductRoute = { mode: "proofspace", workspaceId: null };

  // First workspace open: the route carries its id and it renders.
  assert.equal(
    showsOpenWorkspace({ mode: "proofspace", workspaceId: "wsc-1" }, true, "home"),
    true,
  );

  // Every "new workspace" entry point clears the id and asks for the wizard.
  // The project stays selected, which used to keep the open workspace on
  // screen and made the first workspace the only one a session could create.
  assert.equal(showsOpenWorkspace(inSetup, true, "setup"), false);

  // Cancelling returns to the workspace that was open rather than losing it,
  // and creating the second one lands in it the same way the first did.
  assert.equal(showsOpenWorkspace(inSetup, true, "home"), true);
  assert.equal(
    showsOpenWorkspace({ mode: "proofspace", workspaceId: "wsc-2" }, true, "home"),
    true,
  );

  // With nothing selected the wizard is the only thing `/proofspace` can show.
  assert.equal(showsOpenWorkspace(inSetup, false, "home"), false);
  // And another product's route never renders a ProofSpace workspace.
  assert.equal(showsOpenWorkspace({ mode: "home" }, true, "home"), false);
});

test("mode switching only updates navigation state, never sessions", () => {
  const effects: string[] = [];
  const route = commitProductRoute(
    { mode: "proofswarm", swarmId: null },
    {
      writeHistory: (path, replace) => effects.push(`history:${replace}:${path}`),
      persist: (key, path) => effects.push(`persist:${key}:${path}`),
    },
  );

  assert.deepEqual(route, { mode: "proofswarm", swarmId: null });
  assert.deepEqual(effects, [
    "history:false:/proofswarm",
    `persist:${LAST_ROUTE_KEY}:/proofswarm`,
  ]);
});


/* --- deleting a workspace ------------------------------------------------ */

test("deleting the workspace you are inside sends you back to the launcher", () => {
  assert.equal(
    leavesRouteOrphaned({ mode: "proofspace", workspaceId: "wsc-1" }, "wsc-1"),
    true,
  );
  assert.equal(
    leavesRouteOrphaned({ mode: "proofswarm", swarmId: "swm-1" }, "swm-1"),
    true,
  );
});

/**
 * The regression this guards: deleting a row from the sidebar while working in
 * a different workspace must not move you. Being thrown to the launcher
 * mid-session would be worse than the empty grid this change removes.
 */
test("deleting any other workspace leaves you where you are", () => {
  assert.equal(
    leavesRouteOrphaned({ mode: "proofspace", workspaceId: "wsc-1" }, "wsc-2"),
    false,
  );
  assert.equal(
    leavesRouteOrphaned({ mode: "proofswarm", swarmId: "swm-1" }, "wsc-1"),
    false,
  );
  // A swarm id never matches a ProofSpace route, and vice versa.
  assert.equal(
    leavesRouteOrphaned({ mode: "proofspace", workspaceId: "shared" }, "shared"),
    true,
  );
  assert.equal(leavesRouteOrphaned({ mode: "home" }, "wsc-1"), false);
});

/**
 * And what going home actually buys: the open grid cannot render on the home
 * route, however much workspace state is still selected behind it.
 */
test("the launcher renders even with a project still selected", () => {
  assert.equal(showsOpenWorkspace({ mode: "home" }, true, "home"), false);
  assert.equal(showsOpenWorkspace({ mode: "home" }, false, "home"), false);
});
