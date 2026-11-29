import assert from "node:assert/strict";
import { test } from "node:test";
import {
  ONBOARDING_STEPS,
  defaultChoices,
  nextStep,
  parseChoices,
  previousStep,
  stepNumber,
} from "./onboarding.ts";

test("the three steps are in the order the header counts them", () => {
  assert.deepEqual(ONBOARDING_STEPS, ["agent", "theme", "notifications"]);
  assert.equal(stepNumber("agent"), 1);
  assert.equal(stepNumber("theme"), 2);
  assert.equal(stepNumber("notifications"), 3);
});

test("the last step has no next, and the first has no back", () => {
  assert.equal(nextStep("agent"), "theme");
  assert.equal(nextStep("theme"), "notifications");
  // Null is what tells the footer to say "Add your first project" and to
  // finish rather than advance.
  assert.equal(nextStep("notifications"), null);

  assert.equal(previousStep("notifications"), "theme");
  assert.equal(previousStep("theme"), "agent");
  assert.equal(previousStep("agent"), null);
});

test("the permission answer is not a renderer preference", () => {
  // It decides what a launch really passes, so it lives in the workspace and is
  // read in Rust. Storing a copy here is how the two come to disagree.
  assert.equal("yolo" in defaultChoices(), false);
  assert.equal("autoPermissions" in defaultChoices(), false);
});

test("dark is the default theme, matching what the app paints before a choice", () => {
  assert.equal(defaultChoices().theme, "dark");
});

test("nothing stored means the defaults, not a crash", () => {
  assert.deepEqual(parseChoices(null), defaultChoices());
  assert.deepEqual(parseChoices(undefined), defaultChoices());
  assert.deepEqual(parseChoices(""), defaultChoices());
  assert.deepEqual(parseChoices("   "), defaultChoices());
});

test("damaged storage falls back rather than throwing into first run", () => {
  // A first run that cannot start because a preference file is corrupt is a
  // first run nobody can get past.
  assert.deepEqual(parseChoices("{not json"), defaultChoices());
  assert.deepEqual(parseChoices("[]"), defaultChoices());
  assert.deepEqual(parseChoices("null"), defaultChoices());
  assert.deepEqual(parseChoices('"a string"'), defaultChoices());
});

test("a stored choice is read back exactly", () => {
  const stored = JSON.stringify({
    defaultAgentId: "claude-code",
    theme: "system",
    sound: false,
  });
  assert.deepEqual(parseChoices(stored), {
    defaultAgentId: "claude-code",
    theme: "system",
    sound: false,
  });
});

test("a file written before the permission answer moved to Rust still loads", () => {
  // `yolo` was a renderer preference that never reached a launch. A file that
  // still carries it reads as the choices that remain, and the stale key is
  // dropped rather than mistaken for consent to anything.
  const stored = JSON.stringify({
    defaultAgentId: "codex-cli",
    yolo: true,
    theme: "light",
    sound: true,
  });
  assert.deepEqual(parseChoices(stored), {
    defaultAgentId: "codex-cli",
    theme: "light",
    sound: true,
  });
});

test("a field of the wrong type falls back to its default alone", () => {
  const stored = JSON.stringify({
    defaultAgentId: 7,
    theme: "chartreuse",
    sound: null,
  });
  // Each field is validated on its own, so one bad value does not discard a
  // choice the user did legitimately make.
  assert.deepEqual(parseChoices(stored), defaultChoices());
});

test("an empty agent id is no choice rather than an agent named nothing", () => {
  const stored = JSON.stringify({ ...defaultChoices(), defaultAgentId: "" });
  assert.equal(parseChoices(stored).defaultAgentId, null);
});

test("a partial record keeps what it has and defaults the rest", () => {
  const stored = JSON.stringify({ theme: "light" });
  assert.deepEqual(parseChoices(stored), { ...defaultChoices(), theme: "light" });
});
