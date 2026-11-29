import assert from "node:assert/strict";
import { test } from "node:test";
import { CodexStreamParser } from "./agentChat.ts";

const line = (value: unknown): string => JSON.stringify(value);

test("Codex JSONL becomes a native assistant transcript", () => {
  const parser = new CodexStreamParser();
  parser.pushUser("Say hello");
  parser.beginTurn();
  parser.feed(
    line({
      type: "thread.started",
      thread_id: "019c2fe0-993c-70d1-8d38-33abcf5087a9",
    }),
  );
  parser.feed(line({ type: "turn.started" }));
  parser.feed(
    line({
      type: "item.completed",
      item: { id: "item_1", type: "agent_message", text: "Hello!" },
    }),
  );
  parser.feed(
    line({
      type: "turn.completed",
      usage: { input_tokens: 12, cached_input_tokens: 4, output_tokens: 2 },
    }),
  );

  const snapshot = parser.snapshot();
  assert.equal(snapshot.sessionId, "019c2fe0-993c-70d1-8d38-33abcf5087a9");
  assert.equal(snapshot.working, false);
  assert.deepEqual(snapshot.usage, {
    inputTokens: 12,
    cachedInputTokens: 4,
    outputTokens: 2,
    costUsd: null,
  });
  assert.deepEqual(
    snapshot.events.map((event) => event.kind),
    ["user", "assistant"],
  );
});

test("a saved Codex transcript restores and new turns append", () => {
  const original = new CodexStreamParser();
  original.pushUser("First turn");
  original.feed(
    line({
      type: "item.completed",
      item: { id: "item_1", type: "agent_message", text: "First answer" },
    }),
  );

  const restored = new CodexStreamParser(original.snapshot());
  restored.pushUser("Second turn");
  assert.deepEqual(
    restored.snapshot().events.map((event) => event.kind),
    ["user", "assistant", "user"],
  );
  assert.deepEqual(
    restored.snapshot().events.map((event) => event.id),
    [1, 2, 3],
  );
});

test("Codex command items render as tool work, not terminal text", () => {
  const parser = new CodexStreamParser();
  parser.feed(
    line({
      type: "item.completed",
      item: {
        id: "item_1",
        type: "command_execution",
        command: "npm test",
        aggregated_output: "42 tests passed",
        exit_code: 0,
        status: "completed",
      },
    }),
  );
  const event = parser.snapshot().events[0];
  assert.ok(event.kind === "tools");
  assert.equal(event.calls[0].label, "npm test");
  assert.equal(event.calls[0].result, "42 tests passed");
  assert.equal(event.calls[0].category, "command");
});

test("Codex computer_call and computer-use MCP tools are category computer", () => {
  const parser = new CodexStreamParser();
  parser.feed(
    line({
      type: "item.completed",
      item: {
        id: "item_cua",
        type: "computer_call",
        status: "completed",
        arguments: { x: 10, y: 20 },
      },
    }),
  );
  parser.feed(
    line({
      type: "item.completed",
      item: {
        id: "item_mcp",
        type: "mcp_tool_call",
        server: "computer-use",
        tool: "launch_app",
        status: "completed",
        arguments: { bundle_id: "com.apple.Safari" },
      },
    }),
  );
  const events = parser.snapshot().events.filter((event) => event.kind === "tools");
  assert.equal(events[0]?.calls[0]?.category, "computer");
  assert.equal(events[0]?.calls[1]?.category, "computer");
});

test("Codex preserves structured MCP results so generated media can render", () => {
  const parser = new CodexStreamParser();
  parser.feed(
    line({
      type: "item.completed",
      item: {
        id: "item_media",
        type: "mcp_tool_call",
        server: "fal",
        tool: "generate_video",
        status: "completed",
        arguments: { prompt: "a sunrise" },
        result: { video_url: "https://cdn.example.test/render/abc123" },
      },
    }),
  );
  const event = parser.snapshot().events[0];
  assert.ok(event.kind === "tools");
  assert.match(event.calls[0].result ?? "", /video_url/);
  assert.match(event.calls[0].result ?? "", /cdn\.example\.test/);
});

test("a provider failure stays visible in the transcript", () => {
  const parser = new CodexStreamParser();
  parser.beginTurn();
  parser.finishTurn(null, 1, "Authentication required. Run codex login.");
  const snapshot = parser.snapshot();
  assert.equal(snapshot.working, false);
  assert.equal(snapshot.error, "Authentication required. Run codex login.");
  const event = snapshot.events.at(-1);
  assert.ok(event?.kind === "error");
  assert.equal(event.text, "Authentication required. Run codex login.");
});

test("malformed provider output is visible as raw diagnostic text", () => {
  const parser = new CodexStreamParser();
  parser.feed("unexpected provider output");
  const event = parser.snapshot().events[0];
  assert.ok(event.kind === "raw");
  assert.equal(event.text, "unexpected provider output");
});
