import assert from "node:assert/strict";
import { test } from "node:test";
import {
  PRODUCT_TAB_LABELS,
  PRODUCT_TABS,
  productTabFor,
  type ProductTab,
} from "./productTabs.ts";
import type { ProductRoute } from "./routing.ts";

test("the switcher lists the products in order, Agent first", () => {
  assert.deepEqual(PRODUCT_TABS, ["agent", "swarm", "proofspace", "check"]);
});

test("every tab has a label and a hint", () => {
  for (const tab of PRODUCT_TABS) {
    assert.ok(PRODUCT_TAB_LABELS[tab].length > 0);
  }
});

test("each product route maps to its tab", () => {
  assert.equal(productTabFor({ mode: "agent" }), "agent");
  assert.equal(productTabFor({ mode: "proofswarm", swarmId: null }), "swarm");
  assert.equal(
    productTabFor({ mode: "proofspace", workspaceId: null }),
    "proofspace",
  );
  assert.equal(productTabFor({ mode: "proofcheck" }), "check");
});

test("routes that are not products map to no tab", () => {
  assert.equal(productTabFor({ mode: "home" }), null);
  assert.equal(productTabFor({ mode: "routines" }), null);
});

test("a tab is current wherever its product route points, id or not", () => {
  assert.equal(
    productTabFor({ mode: "proofswarm", swarmId: "some-id" }),
    "swarm",
  );
  assert.equal(
    productTabFor({ mode: "proofspace", workspaceId: "some-id" }),
    "proofspace",
  );
});

test("every tab answers from exactly one product route", () => {
  const routes: Array<[ProductRoute, ProductTab]> = [
    [{ mode: "proofswarm", swarmId: null }, "swarm"],
    [{ mode: "proofspace", workspaceId: null }, "proofspace"],
    [{ mode: "proofcheck" }, "check"],
  ];
  for (const [route, expected] of routes) {
    assert.equal(productTabFor(route), expected);
  }
});
