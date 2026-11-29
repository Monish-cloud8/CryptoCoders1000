import assert from "node:assert/strict";
import { test } from "node:test";
import {
  ChatStreamParser,
  describeToolUse,
  permissionResponseLine,
  setModelLine,
  splitSlashCommands,
  stripAnsi,
  toolGroupStats,
  toolGroupSummary,
  usageSummary,
  userMessageLine,
  type ToolCall,
} from "./chatEvents.ts";

test("a saved stream transcript restores as settled history", () => {
  const restored = new ChatStreamParser({
    events: [
      { kind: "assistant", id: 4, text: "Saved answer", streaming: true },
    ],
    working: true,
    ready: true,
    model: "saved-model",
    structured: true,
    usage: null,
  });
  restored.localUser("Next question");
  const snapshot = restored.snapshot();
  assert.equal(snapshot.events[0].kind, "assistant");
  assert.equal(snapshot.events[0].kind === "assistant" && snapshot.events[0].streaming, false);
  assert.deepEqual(snapshot.events.map((event) => event.id), [4, 5]);
});

const line = (value: unknown): string => `${JSON.stringify(value)}\n`;

function assistantText(text: string): string {
  return line({
    type: "assistant",
    message: { role: "assistant", content: [{ type: "text", text }] },
  });
}

function toolUse(id: string, name: string, input: unknown): string {
  return line({
    type: "assistant",
    message: { role: "assistant", content: [{ type: "tool_use", id, name, input }] },
  });
}

function toolResult(id: string, content: string, isError = false): string {
  return line({
    type: "user",
    message: {
      role: "user",
      content: [
        { type: "tool_result", tool_use_id: id, content, is_error: isError },
      ],
    },
  });
}

/* --- routing --- */

test("a full exchange becomes user, tools and assistant events in order", () => {
  const parser = new ChatStreamParser();
  parser.feed(line({ type: "system", subtype: "init", model: "claude-sonnet-5" }));
  parser.feed(userMessageLine("Fix the login bug"));
  parser.feed(toolUse("t1", "Read", { file_path: "src/auth.ts" }));
  parser.feed(toolResult("t1", "file contents"));
  parser.feed(assistantText("Found it. The expiry check is off by one."));
  parser.feed(line({ type: "result", subtype: "success", is_error: false }));

  const transcript = parser.snapshot();
  assert.equal(transcript.ready, true);
  assert.equal(transcript.model, "claude-sonnet-5");
  assert.equal(transcript.structured, true);
  assert.equal(transcript.working, false);
  assert.deepEqual(
    transcript.events.map((event) => event.kind),
    ["user", "tools", "assistant"],
  );
});

test("the PTY echo and the replayed user message collapse into one turn", () => {
  const parser = new ChatStreamParser();
  const sent = userMessageLine("hello");
  parser.feed(sent); // the PTY echoing what FlagForge AI wrote
  parser.feed(sent); // --replay-user-messages acknowledging it
  const users = parser.snapshot().events.filter((event) => event.kind === "user");
  assert.equal(users.length, 1);
});

test("a commands-only message is one bubble of chips with no body text", () => {
  const parser = new ChatStreamParser();
  const sent = userMessageLine("/model");
  parser.feed(sent);
  parser.feed(sent); // echo + replay of the same turn
  const users = parser.snapshot().events.filter((event) => event.kind === "user");
  assert.equal(users.length, 1);
  assert.ok(users[0].kind === "user");
  assert.deepEqual(users[0].slashCommands, ["/model"]);
  assert.equal(users[0].text, "");
});

test("tool results attach to their call and mark it done", () => {
  const parser = new ChatStreamParser();
  parser.feed(toolUse("t1", "Bash", { command: "npm test" }));
  let tools = parser.snapshot().events.find((event) => event.kind === "tools");
  assert.ok(tools !== undefined && tools.kind === "tools");
  assert.equal(tools.calls[0].done, false);

  parser.feed(toolResult("t1", "42 passing"));
  tools = parser.snapshot().events.find((event) => event.kind === "tools");
  assert.ok(tools !== undefined && tools.kind === "tools");
  assert.equal(tools.calls[0].done, true);
  assert.equal(tools.calls[0].result, "42 passing");
});

test("consecutive tool calls join one group; prose splits the next group", () => {
  const parser = new ChatStreamParser();
  parser.feed(toolUse("t1", "Read", { file_path: "a.ts" }));
  parser.feed(toolUse("t2", "Read", { file_path: "b.ts" }));
  parser.feed(assistantText("Both read."));
  parser.feed(toolUse("t3", "Bash", { command: "ls" }));

  const kinds = parser.snapshot().events.map((event) => event.kind);
  assert.deepEqual(kinds, ["tools", "assistant", "tools"]);
  const first = parser.snapshot().events[0];
  assert.ok(first.kind === "tools" && first.calls.length === 2);
});

test("stream deltas accumulate and the full message supersedes them", () => {
  const parser = new ChatStreamParser();
  const delta = (text: string) =>
    line({
      type: "stream_event",
      event: {
        type: "content_block_delta",
        delta: { type: "text_delta", text },
      },
    });
  parser.feed(delta("Gro"));
  parser.feed(delta("q cloud"));
  let events = parser.snapshot().events;
  assert.equal(events.length, 1);
  assert.ok(events[0].kind === "assistant" && events[0].streaming);
  assert.equal(events[0].text, "Groq cloud");

  parser.feed(assistantText("Groq cloud default"));
  events = parser.snapshot().events;
  assert.equal(events.length, 1);
  assert.ok(events[0].kind === "assistant" && !events[0].streaming);
  assert.equal(events[0].text, "Groq cloud default");
});

test("an error result becomes a distinct error event", () => {
  const parser = new ChatStreamParser();
  parser.feed(
    line({ type: "result", subtype: "error_during_execution", is_error: true }),
  );
  const events = parser.snapshot().events;
  assert.equal(events.length, 1);
  assert.equal(events[0].kind, "error");
});

test("an error result carries the CLI's diagnostics instead of an empty bubble", () => {
  const parser = new ChatStreamParser();
  parser.feed(
    line({
      type: "result",
      subtype: "error_during_execution",
      is_error: true,
      result: "",
      errors: ["[ede_diagnostic] the provider refused the request"],
    }),
  );
  const event = parser.snapshot().events[0];
  assert.ok(event.kind === "error");
  assert.ok(event.text.includes("the provider refused the request"));
});

test("api retries before a failed turn are named in the error", () => {
  const parser = new ChatStreamParser();
  parser.feed(line({ type: "system", subtype: "api_retry", error: "unknown" }));
  parser.feed(line({ type: "system", subtype: "api_retry", error: "unknown" }));
  parser.feed(
    line({ type: "result", subtype: "error_during_execution", is_error: true }),
  );
  const event = parser.snapshot().events[0];
  assert.ok(event.kind === "error");
  assert.ok(event.text.includes("Unable to connect to API"));
  assert.ok(event.text.includes("2 attempts"));
});

test("api retries show a live notice that clears when the result lands", () => {
  const parser = new ChatStreamParser();
  parser.feed(line({ type: "system", subtype: "api_retry", error: "unknown" }));
  let events = parser.snapshot().events;
  assert.equal(events.length, 1);
  assert.ok(events[0].kind === "raw");
  assert.ok(events[0].text.includes("attempt 1"));
  parser.feed(line({ type: "system", subtype: "api_retry", error: "unknown" }));
  events = parser.snapshot().events;
  assert.equal(events.length, 1);
  assert.ok(events[0].kind === "raw");
  assert.ok(events[0].text.includes("attempt 2"));
  parser.feed(line({ type: "result", subtype: "success", is_error: false }));
  assert.equal(parser.snapshot().events.length, 0);
});

test("a locally pushed user bubble dedupes a late echo after other events", () => {
  const parser = new ChatStreamParser();
  assert.equal(parser.localUser("hi"), true);
  parser.feed(line({ type: "system", subtype: "api_retry", error: "unknown" }));
  parser.feed(userMessageLine("hi"));
  parser.feed(userMessageLine("hi"));
  const snapshot = parser.snapshot();
  const users = snapshot.events.filter((event) => event.kind === "user");
  assert.equal(users.length, 1);
  assert.equal(snapshot.working, true);
});

test("an adapted skill keeps its short command when the provider echoes the expansion", () => {
  const parser = new ChatStreamParser();
  const expanded = `<proofstack_skill>\nprivate instructions\n</proofstack_skill>`;
  parser.localUser("/review inspect auth", {
    echoText: expanded,
    skill: {
      skillId: "skill-review-abc123",
      contentDigest: "a".repeat(64),
      delivery: "promptExpansion",
      providerId: "claude-code",
    },
  });
  parser.feed(userMessageLine(expanded));
  const users = parser.snapshot().events.filter((event) => event.kind === "user");
  assert.equal(users.length, 1);
  assert.ok(users[0].kind === "user");
  assert.equal(users[0].text, "inspect auth");
  assert.equal(users[0].skill?.delivery, "promptExpansion");
  assert.ok(!JSON.stringify(users).includes("private instructions"));
});

test("failTurn ends a stuck turn with an error event", () => {
  const parser = new ChatStreamParser();
  parser.localUser("hi");
  assert.equal(parser.snapshot().working, true);
  parser.failTurn("The CLI ended the session with exit code 1 before answering.");
  const snapshot = parser.snapshot();
  assert.equal(snapshot.working, false);
  const last = snapshot.events[snapshot.events.length - 1];
  assert.ok(last.kind === "error");
  assert.ok(last.text.includes("exit code 1"));
});

test("a can_use_tool control request becomes a permission card and a reply line", () => {
  const parser = new ChatStreamParser();
  parser.feed(
    line({
      type: "control_request",
      request_id: "req-9",
      request: {
        subtype: "can_use_tool",
        tool_name: "Bash",
        input: { command: "rm -rf node_modules" },
      },
    }),
  );
  const event = parser.snapshot().events[0];
  assert.ok(event.kind === "permission");
  assert.equal(event.requestId, "req-9");
  assert.equal(event.label, "rm -rf node_modules");
  assert.equal(event.decided, null);

  assert.equal(parser.decide("req-9", "allow"), true);
  const decided = parser.snapshot().events[0];
  assert.ok(decided.kind === "permission" && decided.decided === "allow");

  const reply = JSON.parse(permissionResponseLine("req-9", true));
  assert.equal(reply.type, "control_response");
  assert.equal(reply.response.request_id, "req-9");
  assert.equal(reply.response.response.behavior, "allow");
});

test("model changes use the live Claude control protocol", () => {
  const request = JSON.parse(setModelLine("sonnet"));
  assert.deepEqual(request.request, { subtype: "set_model", model: "sonnet" });
  assert.equal(request.type, "control_request");
  assert.match(request.request_id, /^proofstack-model-/);
});

test("chunks split mid-line reassemble; CRLF from the PTY is fine", () => {
  const parser = new ChatStreamParser();
  const full = assistantText("split across chunks").replace("\n", "\r\n");
  parser.feed(full.slice(0, 25));
  parser.feed(full.slice(25));
  const events = parser.snapshot().events;
  assert.equal(events.length, 1);
  assert.ok(events[0].kind === "assistant");
  assert.equal(events[0].text, "split across chunks");
});

test("lines that are not protocol degrade to merged raw events, ANSI stripped", () => {
  const parser = new ChatStreamParser();
  parser.feed("\x1b[31mWelcome to the TUI\x1b[0m\nplain output\n");
  const events = parser.snapshot().events;
  assert.equal(events.length, 1);
  assert.ok(events[0].kind === "raw");
  assert.equal(events[0].text, "Welcome to the TUI\nplain output");
  assert.equal(parser.snapshot().structured, false);
});

test("control_response echoes never render", () => {
  const parser = new ChatStreamParser();
  parser.feed(permissionResponseLine("req-1", false));
  assert.equal(parser.snapshot().events.length, 0);
});

test("protocol housekeeping like rate_limit_event never renders", () => {
  const parser = new ChatStreamParser();
  parser.feed(
    line({
      type: "rate_limit_event",
      rate_limit_info: { status: "allowed", resetsAt: 1785873600 },
    }),
  );
  parser.feed(line({ type: "some_future_event", detail: "ignored" }));
  assert.equal(parser.snapshot().events.length, 0);
});

/* --- helpers --- */

test("stripAnsi removes CSI, OSC and stray controls but keeps tabs", () => {
  assert.equal(
    stripAnsi("\x1b[1;32mok\x1b[0m\tdone\x1b]0;title\x07"),
    "ok\tdone",
  );
});

/**
 * The private-parameter sequences a modern CLI actually sends. With a
 * parameter class of `[0-9;?]` every one of these stopped at its `<`, `=`,
 * `>` or `:`, lost only the escape, and printed the remainder into the chat —
 * `78>0q` in the transcript is this bug, not the agent's output.
 */
test("stripAnsi removes private-parameter CSI and DCS payloads", () => {
  const cases: Array<[string, string]> = [
    ["\x1b[>4;2mok", "ok"], // modifyOtherKeys
    ["\x1b[>1uok", "ok"], // kitty keyboard protocol
    ["\x1b[?78>0qok", "ok"], // the reply in the screenshot
    ["\x1b[=5hok", "ok"], // DEC private mode set
    ["\x1b[38:2:255:0:0mok", "ok"], // colon-delimited truecolour
    ["\x1bP>|ghostty 1.0\x1b\\ok", "ok"], // DCS: payload goes with it
    ["\x1b_G a=T\x1b\\ok", "ok"], // APC (kitty graphics)
  ];
  for (const [input, expected] of cases) {
    assert.equal(stripAnsi(input), expected, JSON.stringify(input));
  }
  // Still a plain escape strip when there is no terminator to find.
  assert.equal(stripAnsi("\x1b[1;32mok\x1b[0m"), "ok");
});

test("leading slash commands split from the body", () => {
  const { slashCommands, body } = splitSlashCommands(
    "/ponytail /caveman\nMake the chat pane.",
  );
  assert.deepEqual(slashCommands, ["/ponytail", "/caveman"]);
  assert.equal(body, "Make the chat pane.");

  const none = splitSlashCommands("just words / not a command");
  assert.deepEqual(none.slashCommands, []);
});

test("describeToolUse categorises and counts edit lines", () => {
  const edit = describeToolUse("t", "Edit", {
    file_path: "src/secrets.rs",
    old_string: "a",
    new_string: "a\nb\nc",
  });
  assert.equal(edit.category, "edit");
  assert.equal(edit.file, "src/secrets.rs");
  assert.equal(edit.added, 3);
  assert.equal(edit.removed, 1);

  const bash = describeToolUse("t", "Bash", { command: "cargo check\n# more" });
  assert.equal(bash.category, "command");
  assert.equal(bash.label, "cargo check");

  const click = describeToolUse("t", "click", { x: 12, y: 40 });
  assert.equal(click.category, "computer");
  const prefixed = describeToolUse("t", "computer-use.launch_app", {
    bundle_id: "com.apple.Safari",
  });
  assert.equal(prefixed.category, "computer");
  const mcp = describeToolUse("t", "mcp__computer-use__type_text", {
    text: "hello",
  });
  assert.equal(mcp.category, "computer");
});

const call = (overrides: Partial<ToolCall>): ToolCall => ({
  id: "t",
  name: "Read",
  category: "read",
  label: "a.ts",
  file: null,
  added: 0,
  removed: 0,
  input: "{}",
  result: null,
  errored: false,
  done: true,
  ...overrides,
});

test("computer-use calls summarise as screen work, not generic tools", () => {
  assert.equal(
    toolGroupSummary([call({ category: "computer", name: "click", label: "click" })]),
    "Used the screen",
  );
});

test("summaries pluralise, name the single file, and carry diff stats", () => {
  assert.equal(
    toolGroupSummary([
      call({ category: "command" }),
      call({ category: "command" }),
      call({}),
      call({}),
      call({}),
      call({}),
    ]),
    "Ran 2 commands, read 4 files",
  );
  assert.equal(
    toolGroupSummary([
      call({ category: "edit", file: "secrets.rs", added: 21, removed: 1 }),
    ]),
    "Edited secrets.rs +21 -1",
  );
  assert.equal(
    toolGroupSummary([
      call({ category: "edit", file: "a.ts", added: 70, removed: 2 }),
      call({ category: "edit", file: "b.ts", added: 7, removed: 2 }),
    ]),
    "Edited 2 files +77 -4",
  );
  assert.equal(
    toolGroupSummary([
      call({ category: "edit", file: "a.ts", added: 100, removed: 10 }),
      call({ category: "edit", file: "b.ts", added: 30, removed: 8 }),
      call({ category: "edit", file: "c.ts", added: 6, removed: 0 }),
      call({ category: "command" }),
    ]),
    "Edited 3 files, ran a command +136 -18",
  );
  assert.equal(
    toolGroupSummary([
      call({}),
      call({ category: "web" }),
      call({ category: "other", name: "Task" }),
    ]),
    "Read a file, browsed the web, used a tool",
  );
  assert.deepEqual(
    toolGroupStats([
      call({ category: "edit", added: 5, removed: 2 }),
      call({ category: "command" }),
    ]),
    { added: 5, removed: 2 },
  );
});

test("the transcript stays bounded", () => {
  const parser = new ChatStreamParser();
  for (let index = 0; index < 700; index += 1) {
    parser.feed(assistantText(`message ${index}`));
  }
  assert.ok(parser.snapshot().events.length <= 600);
});


/* --- usage ---------------------------------------------------------------
 *
 * `usage_reporting` is a capability the Claude Code manifest claims, so it has
 * to be a promise this parser keeps. These tests are what makes it one.
 */

test("a turn's reported usage is read off its result message", () => {
  const parser = new ChatStreamParser();
  parser.feed(line({ type: "system", subtype: "init", model: "claude-opus-5" }));
  parser.feed(
    line({
      type: "result",
      subtype: "success",
      total_cost_usd: 0.0123,
      usage: {
        input_tokens: 1200,
        output_tokens: 340,
        cache_read_input_tokens: 8000,
      },
    }),
  );

  const usage = parser.snapshot().usage;
  assert.equal(usage?.inputTokens, 1200);
  assert.equal(usage?.outputTokens, 340);
  assert.equal(usage?.cachedInputTokens, 8000);
  assert.equal(usage?.costUsd, 0.0123);
});

test("a CLI that reports no usage leaves it null rather than zero", () => {
  const parser = new ChatStreamParser();
  parser.feed(line({ type: "result", subtype: "success" }));

  assert.equal(parser.snapshot().usage, null);
});

test("a nonsense usage value is dropped rather than rendered", () => {
  const parser = new ChatStreamParser();
  parser.feed(
    line({
      type: "result",
      subtype: "success",
      total_cost_usd: "free",
      usage: { input_tokens: 10, output_tokens: null },
    }),
  );

  const usage = parser.snapshot().usage;
  assert.equal(usage?.inputTokens, 10);
  assert.equal(usage?.outputTokens, null);
  assert.equal(usage?.costUsd, null);
});

/** A later turn that says nothing must not erase what the last one reported. */
test("usage survives a turn that reports none", () => {
  const parser = new ChatStreamParser();
  parser.feed(
    line({ type: "result", subtype: "success", usage: { output_tokens: 5 } }),
  );
  parser.feed(line({ type: "result", subtype: "success" }));

  assert.equal(parser.snapshot().usage?.outputTokens, 5);
});

test("the usage line names only what was reported", () => {
  assert.equal(
    usageSummary({
      inputTokens: 1200,
      outputTokens: 340,
      cachedInputTokens: 8000,
      costUsd: 0.0123,
    }),
    "1,200 in · 340 out · 8,000 cached tokens  ·  $0.0123",
  );

  assert.equal(
    usageSummary({
      inputTokens: null,
      outputTokens: 340,
      cachedInputTokens: 0,
      costUsd: null,
    }),
    "340 out tokens",
  );

  // Nothing reported is an empty line, not a row of zeroes.
  assert.equal(
    usageSummary({
      inputTokens: null,
      outputTokens: null,
      cachedInputTokens: null,
      costUsd: null,
    }),
    "",
  );
});
