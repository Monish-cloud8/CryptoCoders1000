import assert from "node:assert/strict";
import { test } from "node:test";
import {
  PANE_IDS,
  WORKSPACE_LAYOUT_VERSION,
  clampDockWidth,
  defaultLayout,
  gridTemplateRows,
  parseLayout,
  resizeTracks,
  rowIsCollapsed,
  serializeLayout,
  toggleCollapsed,
} from "./layout.ts";

test("a saved layout survives a round trip", () => {
  const saved = toggleCollapsed(
    { ...defaultLayout(), sidebarCollapsed: true, columns: [0.5, 0.25, 0.25] },
    "tester",
  );

  const restored = parseLayout(serializeLayout(saved));

  assert.deepEqual(restored.columns, saved.columns);
  assert.deepEqual(restored.collapsed, ["tester"]);
  assert.equal(restored.sidebarCollapsed, true);
});

test("the drawer state persists", () => {
  const saved = { ...defaultLayout(), intelligenceDrawerOpen: true };

  assert.equal(
    parseLayout(serializeLayout(saved)).intelligenceDrawerOpen,
    true,
  );
});

test("corrupted or hostile layout data falls back to the defaults", () => {
  for (const raw of [
    null,
    undefined,
    "",
    "   ",
    "not json at all",
    "[]",
    "null",
    '"a string"',
    "42",
    JSON.stringify({ version: WORKSPACE_LAYOUT_VERSION, columns: "wide" }),
    JSON.stringify({ version: WORKSPACE_LAYOUT_VERSION, columns: [1, 2] }),
    JSON.stringify({ version: WORKSPACE_LAYOUT_VERSION, rows: [0, 0] }),
    JSON.stringify({
      version: WORKSPACE_LAYOUT_VERSION,
      columns: [Number.NaN, 1, 1],
    }),
    JSON.stringify({
      version: WORKSPACE_LAYOUT_VERSION,
      columns: [-1, 1, 1],
      rows: [1, 1],
    }),
  ]) {
    const layout = parseLayout(raw as string | null);

    assert.equal(layout.version, WORKSPACE_LAYOUT_VERSION, `for ${raw}`);
    assert.equal(layout.columns.length, 3, `for ${raw}`);
    assert.equal(layout.rows.length, 2, `for ${raw}`);
    assert.ok(
      layout.columns.every((track) => track > 0),
      `for ${raw}`,
    );
  }
});

test("a layout from another version is not trusted", () => {
  const stored = JSON.stringify({
    version: WORKSPACE_LAYOUT_VERSION + 1,
    columns: [0.8, 0.1, 0.1],
    rows: [0.9, 0.1],
    collapsed: ["planner"],
  });

  assert.deepEqual(parseLayout(stored), defaultLayout());
});

test("unknown pane ids are dropped from the collapsed list", () => {
  const stored = JSON.stringify({
    ...defaultLayout(),
    collapsed: ["planner", "dropped-pane", "planner"],
    focusedPaneId: "nope",
  });

  const layout = parseLayout(stored);

  assert.deepEqual(layout.collapsed, ["planner"]);
  assert.equal(layout.focusedPaneId, null);
  assert.ok(layout.collapsed.every((pane) => PANE_IDS.includes(pane)));
});

test("stored track sizes are normalised so the axis always sums to one", () => {
  const stored = JSON.stringify({
    ...defaultLayout(),
    columns: [40, 40, 20],
  });

  const total = parseLayout(stored).columns.reduce((sum, n) => sum + n, 0);

  assert.ok(Math.abs(total - 1) < 1e-9, `columns summed to ${total}`);
});

test("resizing moves space across one divider and keeps the total", () => {
  const resized = resizeTracks([0.3, 0.4, 0.3], 0, 0.1);

  assert.ok(Math.abs(resized[0] - 0.4) < 1e-9);
  assert.ok(Math.abs(resized[1] - 0.3) < 1e-9);
  assert.equal(resized[2], 0.3);
});

test("a pane can never be dragged out of existence", () => {
  const resized = resizeTracks([0.3, 0.4, 0.3], 1, 10);

  assert.ok(resized[2] >= 0.13, `last track collapsed to ${resized[2]}`);
  assert.ok(Math.abs(resized.reduce((sum, n) => sum + n, 0) - 1) < 1e-9);
});

test("resizing past the last divider is a no-op", () => {
  const tracks = [0.5, 0.5];

  assert.deepEqual(resizeTracks(tracks, 1, 0.2), tracks);
  assert.deepEqual(resizeTracks(tracks, -1, 0.2), tracks);
});

test("a row gives its height back only when every pane in it is collapsed", () => {
  let layout = toggleCollapsed(defaultLayout(), "builder");
  assert.equal(rowIsCollapsed(layout, 1), false);
  assert.ok(gridTemplateRows(layout).endsWith("fr"));

  layout = toggleCollapsed(toggleCollapsed(layout, "tester"), "reviewer");
  assert.equal(rowIsCollapsed(layout, 1), true);
  assert.ok(gridTemplateRows(layout).endsWith("auto"));
});

test("the dock restores the panel it was showing, its width and whether it was open", () => {
  // "Reopen the panel where I left it" is the dock's own persistence — this is
  // the record that has to survive. The tab chosen here is deliberately not the
  // default, so a restore that quietly fell back would fail rather than pass.
  const chosen = {
    ...defaultLayout(),
    dockOpen: true,
    dockTab: "browser" as const,
    dockWidth: 0.38,
  };
  const restored = parseLayout(serializeLayout(chosen));
  assert.equal(restored.dockOpen, true);
  assert.equal(restored.dockTab, "browser");
  assert.equal(restored.dockWidth, 0.38);

  // A tab this build does not have falls back rather than rendering nothing.
  const stored = JSON.parse(serializeLayout(chosen));
  stored.dockTab = "telepathy";
  assert.equal(parseLayout(JSON.stringify(stored)).dockTab, defaultLayout().dockTab);

  // And a width outside the dock's bounds is clamped, not honoured.
  stored.dockTab = "browser";
  stored.dockWidth = 0.99;
  assert.equal(parseLayout(JSON.stringify(stored)).dockWidth, clampDockWidth(0.99));
  stored.dockWidth = "wide";
  assert.equal(parseLayout(JSON.stringify(stored)).dockWidth, defaultLayout().dockWidth);
});
