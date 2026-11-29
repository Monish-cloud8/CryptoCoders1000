import assert from "node:assert/strict";
import { test } from "node:test";
import { OpencodeStreamParser } from "./opencodeChat.ts";

const line = (value: unknown): string => `${JSON.stringify(value)}\n`;

test("a text part becomes an assistant event", () => {
  const parser = new OpencodeStreamParser();
  parser.feed(
    line({
      type: "text",
      sessionID: "ses_one",
      part: { type: "text", text: "PONG" },
    }),
  );
  const events = parser.snapshot().events;
  assert.equal(events.length, 1);
  assert.ok(events[0].kind === "assistant");
  assert.equal(events[0].text, "PONG");
});

test("step_start shows the caret until a stopping step_finish", () => {
  const parser = new OpencodeStreamParser();
  parser.feed(line({ type: "step_start", part: { type: "step-start" } }));
  assert.equal(parser.snapshot().working, true);
  parser.feed(
    line({
      type: "step_finish",
      part: { type: "step-finish", reason: "tool-calls" },
    }),
  );
  // A tool-calls finish hands over to the next step; the turn is still live.
  assert.equal(parser.snapshot().working, true);
  parser.feed(
    line({
      type: "step_finish",
      part: {
        type: "step-finish",
        reason: "stop",
        tokens: { input: 10, output: 3, cache: { read: 5 } },
        cost: 0.01,
      },
    }),
  );
  const snapshot = parser.snapshot();
  assert.equal(snapshot.working, false);
  assert.deepEqual(snapshot.usage, {
    inputTokens: 10,
    outputTokens: 3,
    cachedInputTokens: 5,
    costUsd: 0.01,
  });
});

test("a tool_use part becomes a tool call with its state", () => {
  const parser = new OpencodeStreamParser();
  parser.feed(
    line({
      type: "tool_use",
      part: {
        type: "tool",
        tool: "bash",
        callID: "call_1",
        state: {
          status: "completed",
          input: { command: "ls" },
          output: "hello.txt\n",
          metadata: { exit: 0 },
          title: "ls",
        },
      },
    }),
  );
  const event = parser.snapshot().events[0];
  assert.ok(event.kind === "tools");
  assert.equal(event.calls.length, 1);
  const call = event.calls[0];
  assert.equal(call.name, "bash");
  assert.equal(call.category, "command");
  assert.equal(call.label, "ls");
  assert.equal(call.result, "hello.txt");
  assert.equal(call.done, true);
  assert.equal(call.errored, false);
});

test("consecutive tool calls share one group", () => {
  const parser = new OpencodeStreamParser();
  for (const command of ["ls", "pwd"]) {
    parser.feed(
      line({
        type: "tool_use",
        part: {
          type: "tool",
          tool: "bash",
          callID: `call_${command}`,
          state: { status: "completed", input: { command }, metadata: {} },
        },
      }),
    );
  }
  const events = parser.snapshot().events;
  assert.equal(events.length, 1);
  assert.ok(events[0].kind === "tools");
  assert.equal(events[0].calls.length, 2);
});

test("a nonzero exit becomes an error event and the turn's record", () => {
  const parser = new OpencodeStreamParser();
  parser.beginTurn();
  parser.finishTurn("ses_one", 1, "model not found: nope/missing");
  const snapshot = parser.snapshot();
  assert.equal(snapshot.working, false);
  assert.equal(snapshot.sessionId, "ses_one");
  assert.equal(snapshot.error, "model not found: nope/missing");
  const last = snapshot.events[snapshot.events.length - 1];
  assert.ok(last.kind === "error");
  assert.equal(last.text, "model not found: nope/missing");
});

test("a clean exit clears the previous error and keeps the session", () => {
  const parser = new OpencodeStreamParser();
  parser.finishTurn("ses_one", 1, "boom");
  parser.beginTurn();
  assert.equal(parser.snapshot().error, null);
  parser.finishTurn(null, 0, null);
  const snapshot = parser.snapshot();
  assert.equal(snapshot.sessionId, "ses_one");
  assert.equal(snapshot.error, null);
});

test("the user's own words land as a user event", () => {
  const parser = new OpencodeStreamParser();
  parser.pushUser("Say exactly: PONG");
  const event = parser.snapshot().events[0];
  assert.ok(event.kind === "user");
  assert.equal(event.text, "Say exactly: PONG");
});

test("unstructured output degrades to a raw event", () => {
  const parser = new OpencodeStreamParser();
  parser.feed("opencode boot banner");
  const event = parser.snapshot().events[0];
  assert.ok(event.kind === "raw");
  assert.equal(event.text, "opencode boot banner");
});
