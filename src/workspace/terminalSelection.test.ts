import assert from "node:assert/strict";
import test from "node:test";
import { selectedInputDeleteSequence } from "./terminalSelection.ts";

test("deleting a highlighted tail sends one backspace per selected cell", () => {
  assert.equal(
    selectedInputDeleteSequence(6, 10, 10),
    "\u007f\u007f\u007f\u007f",
  );
});

test("deleting an earlier selection moves to its end before deleting", () => {
  assert.equal(
    selectedInputDeleteSequence(2, 5, 9),
    "\u001b[D\u001b[D\u001b[D\u001b[D\u007f\u007f\u007f",
  );
});

test("a cursor before the selection moves right before deleting", () => {
  assert.equal(
    selectedInputDeleteSequence(4, 7, 2),
    "\u001b[C\u001b[C\u001b[C\u001b[C\u001b[C\u007f\u007f\u007f",
  );
});

test("empty or invalid selections are ignored", () => {
  assert.equal(selectedInputDeleteSequence(3, 3, 3), null);
  assert.equal(selectedInputDeleteSequence(5, 3, 5), null);
  assert.equal(selectedInputDeleteSequence(-1, 3, 3), null);
});
