import assert from "node:assert/strict";
import { test } from "node:test";
import { DOCK_TABS, parseLayout, serializeLayout, defaultLayout } from "./layout.ts";

test("simulator is a dock surface", () => {
  assert.ok(DOCK_TABS.includes("simulator"));
  const saved = { ...defaultLayout(), dockOpen: true, dockTab: "simulator" as const };
  assert.equal(parseLayout(serializeLayout(saved)).dockTab, "simulator");
});

test("unknown dock tabs still fall back", () => {
  const stored = JSON.parse(serializeLayout(defaultLayout()));
  stored.dockTab = "telepathy";
  assert.equal(parseLayout(JSON.stringify(stored)).dockTab, defaultLayout().dockTab);
});
