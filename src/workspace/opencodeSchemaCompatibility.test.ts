import assert from "node:assert/strict";
import test from "node:test";
import plugin from "../../src-tauri/templates/opencode-schema-compat.mjs";

async function send(model: string, schema: unknown, responses = false) {
  let captured: any;
  const originalFetch = async (url: unknown, init: any) => {
    captured = { url, init, body: JSON.parse(init.body) };
    return "provider response";
  };
  const config: any = { provider: { opencode: { options: { fetch: originalFetch, apiKey: "kept" } } } };
  (await plugin()).config(config);
  const definition = { name: "V_test", description: "kept", parameters: schema };
  const body = JSON.stringify({ model, tools: [responses ? { type: "function", ...definition } : { type: "function", function: definition }], messages: [] });
  const init = { body, headers: { Authorization: "kept" }, signal: new AbortController().signal };
  assert.equal(await config.provider.opencode.options.fetch("https://provider.test", init), "provider response");
  assert.equal(config.provider.opencode.options.apiKey, "kept");
  assert.equal(captured.init.headers, init.headers);
  assert.equal(captured.init.signal, init.signal);
  return { schema: responses ? captured.body.tools[0].parameters : captured.body.tools[0].function.parameters, body, captured };
}

test("Muse receives nonrecursive MCP schemas while execution arguments remain JSON", async () => {
  const schema = {
    type: "object", required: ["value"], properties: { value: { $ref: "#/$defs/json" } },
    $defs: { json: { anyOf: [{ type: "string" }, { type: "array", items: { $ref: "#/$defs/json" } }, { type: "object", additionalProperties: { $ref: "#/$defs/json" } }] } },
  };
  const before = JSON.stringify(schema);
  const result = await send("muse-spark-1.3-contributor-free", schema);
  assert.equal(JSON.stringify(schema), before);
  assert.equal(JSON.stringify(result.schema).includes('"$ref"'), false);
  assert.deepEqual(result.schema.required, ["value"]);
  assert.deepEqual(result.schema.properties.value.anyOf[1], { type: "array", items: {} });
});

test("root and mutual recursion terminate, preserving sibling constraints", async () => {
  const root = await send("muse-spark-1.3-contributor-free", { type: "object", properties: { child: { $ref: "#", description: "child" } } }, true);
  assert.deepEqual(root.schema.properties.child, { description: "child" });
  const mutual = await send("muse-spark-1.3-contributor-free", {
    type: "object", properties: { value: { $ref: "#/$defs/a" } },
    $defs: { a: { type: "array", items: { $ref: "#/$defs/b" } }, b: { type: "array", items: { $ref: "#/$defs/a", maxItems: 2 } } },
  });
  assert.equal(JSON.stringify(mutual.schema).includes('"$ref"'), false);
  assert.deepEqual(mutual.schema.properties.value.items.items, { maxItems: 2 });
});

test("acyclic references, escaped pointer names and literal defaults retain their meaning", async () => {
  const result = await send("muse-spark-1.3-contributor-free", {
    type: "object", properties: { value: { $ref: "#/definitions/a~1b~0c", maxLength: 5 } },
    definitions: { "a/b~c": { type: "string", minLength: 1 } }, default: { $ref: "literal value" },
  });
  assert.deepEqual(result.schema.properties.value, { allOf: [{ type: "string", minLength: 1 }, { maxLength: 5 }] });
  assert.deepEqual(result.schema.default, { $ref: "literal value" });
});

test("other models pass through byte-for-byte, including recursive schemas", async () => {
  const result = await send("gpt-5", { type: "object", properties: { child: { $ref: "#" } } });
  assert.equal(result.captured.init.body, result.body);
});

test("non-JSON requests use the existing fetch unchanged", async () => {
  let captured: unknown;
  const config: any = { provider: { opencode: { options: { fetch: async (_url: unknown, init: unknown) => { captured = init; } } } } };
  (await plugin()).config(config);
  const init = { body: "not json" };
  await config.provider.opencode.options.fetch("https://provider.test", init);
  assert.equal(captured, init);
});

test("many tools each get an independent schema expansion budget", async () => {
  const schema = { type: "object", properties: { value: { $ref: "#" } } };
  let captured: any;
  const config: any = { provider: { "opencode-go": { options: { fetch: async (_url: unknown, init: any) => {
    captured = JSON.parse(init.body);
  } } } } };
  (await plugin()).config(config);
  await config.provider["opencode-go"].options.fetch("https://provider.test", {
    body: JSON.stringify({ model: "muse-spark-1.3-contributor-free", tools: Array.from({ length: 150 }, (_, i) => ({
      type: "function", function: { name: `tool_${i}`, parameters: schema },
    })) }),
  });
  assert.equal(captured.tools.length, 150);
  for (const tool of captured.tools) {
    assert.deepEqual(tool.function.parameters.properties.value, {});
  }
});

test("large acyclic reference graphs cannot abort inference", async () => {
  const defs: any = { leaf: { type: "string" } };
  let previous = "leaf";
  for (let i = 0; i < 15; i++) {
    defs[`level${i}`] = { type: "object", properties: {
      left: { $ref: `#/$defs/${previous}` }, right: { $ref: `#/$defs/${previous}` },
    } };
    previous = `level${i}`;
  }
  const result = await send("muse-spark-1.3-contributor-free", { type: "object", properties: {
    value: { $ref: `#/$defs/${previous}` },
  }, $defs: defs });
  assert.equal(JSON.stringify(result.schema).includes('"$ref"'), false);
  assert.equal(result.schema.type, "object");
});

test("unused definitions are omitted and malformed references do not crash the request", async () => {
  const result = await send("muse-spark-1.3-contributor-free", {
    type: "object", properties: { value: { $ref: "#/%invalid" } },
    $defs: { unused: { $ref: "#" } },
  });
  assert.equal(result.schema.$defs, undefined);
  assert.equal(result.schema.properties.value.$ref, "#/%invalid");
});

test("deep reference chains stay bounded instead of overflowing the stack", async () => {
  const defs: any = {};
  for (let i = 0; i < 1000; i++) defs[`level${i}`] = { $ref: `#/$defs/level${i + 1}` };
  defs.level1000 = { type: "string" };
  const result = await send("muse-spark-1.3-contributor-free", {
    type: "object", properties: { value: { $ref: "#/$defs/level0" } }, $defs: defs,
  });
  assert.deepEqual(result.schema, { type: "object", properties: { value: {} } });
});
