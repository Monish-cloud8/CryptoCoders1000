import assert from "node:assert/strict";
import { test } from "node:test";
import { lastPaneColumnSpan } from "./paneTracks.ts";
import {
  columnsForLayout,
  cyclePaneLayout,
  gridColumnsFor,
  inferLayoutMode,
  parsePaneArrangement,
  paneLayoutLabel,
  resolvedPaneColumns,
  swapTerminals,
} from "./paneArrangement.ts";

test("three panes: grid is two on top and one wide below, row is three columns", () => {
  assert.equal(columnsForLayout("grid", 3), 2);
  assert.equal(lastPaneColumnSpan(3, 2), 2);
  assert.equal(columnsForLayout("row", 3), 3);
  assert.equal(lastPaneColumnSpan(3, 3), 1);
});

test("four panes: grid is 2×2, row is four columns", () => {
  assert.equal(columnsForLayout("grid", 4), 2);
  assert.equal(columnsForLayout("row", 4), 4);
  assert.equal(gridColumnsFor(2), 1);
  assert.equal(gridColumnsFor(5), 3);
  assert.equal(gridColumnsFor(8), 4);
});

test("cycling layout is an involution", () => {
  assert.equal(cyclePaneLayout("row"), "grid");
  assert.equal(cyclePaneLayout("grid"), "row");
  assert.equal(cyclePaneLayout(cyclePaneLayout("row")), "row");
});

test("a saved 2×2 workspace of four infers grid; four columns infers row", () => {
  assert.equal(inferLayoutMode(null, 4, 2), "grid");
  assert.equal(inferLayoutMode(4, 4, 2), "row");
  assert.equal(inferLayoutMode(2, 4, 2), "grid");
  assert.equal(inferLayoutMode(null, 2, 2), "row");
  assert.equal(inferLayoutMode(1, 2, 2), "grid");
});

test("an explicit row mode follows the new pane count", () => {
  const four = parsePaneArrangement(
    { order: ["a", "b", "c", "d"], layoutMode: "row", columns: 4 },
    ["a", "b", "c", "d"],
  );
  assert.equal(four.layoutMode, "row");
  assert.equal(four.columns, 4);

  const five = parsePaneArrangement(
    { order: ["a", "b", "c", "d"], layoutMode: "row", columns: 4 },
    ["a", "b", "c", "d", "e"],
  );
  assert.equal(five.layoutMode, "row");
  assert.equal(five.columns, 5);
  assert.deepEqual(five.order, ["a", "b", "c", "d", "e"]);
});

test("legacy records without layoutMode still read columns", () => {
  const saved = parsePaneArrangement(
    { order: ["b", "a"], columns: 2 },
    ["a", "b"],
  );
  assert.equal(saved.layoutMode, null);
  assert.equal(saved.columns, 2);
  assert.deepEqual(saved.order, ["b", "a"]);
  assert.equal(resolvedPaneColumns(saved, 2, 1), 2);

  const stacked = parsePaneArrangement(
    { order: ["a", "b"], orientation: "vertical" },
    ["a", "b"],
  );
  assert.equal(stacked.columns, 1);
});

test("swap exchanges two slots and leaves the others", () => {
  assert.deepEqual(swapTerminals(["a", "b", "c", "d"], "a", "d"), ["d", "b", "c", "a"]);
  assert.deepEqual(swapTerminals(["a", "b"], "a", "a"), ["a", "b"]);
  assert.deepEqual(swapTerminals(["a", "b"], "x", "b"), ["a", "b"]);
});

test("layout labels name the next shape", () => {
  assert.equal(paneLayoutLabel("row", 4), "four columns");
  assert.equal(paneLayoutLabel("grid", 4), "2×2 grid");
  assert.equal(paneLayoutLabel("grid", 3), "two on top, one below");
  assert.equal(paneLayoutLabel("row", 3), "three columns");
});
