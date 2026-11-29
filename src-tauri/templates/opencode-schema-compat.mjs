// Muse rejects recursive MCP schemas before inference. Only repair its outgoing
// tool parameters; tool execution, credentials and other models stay untouched.
function nonRecursiveSchema(root) {
  let remaining = 10000;
  const resolve = (ref) => {
    if (ref === "#") return root;
    if (!ref.startsWith("#/")) return undefined;
    try {
      return ref.slice(2).split("/").reduce((value, part) => {
        const key = decodeURIComponent(part).replaceAll("~1", "/").replaceAll("~0", "~");
        return value && Object.hasOwn(value, key) ? value[key] : undefined;
      }, root);
    } catch { return undefined; }
  };
  const maps = new Set(["properties", "patternProperties", "$defs", "definitions", "dependentSchemas"]);
  const singles = new Set(["items", "additionalItems", "additionalProperties", "contains", "not", "if", "then", "else", "propertyNames", "unevaluatedItems", "unevaluatedProperties"]);
  const arrays = new Set(["allOf", "anyOf", "oneOf", "prefixItems"]);
  function visit(schema, refs, depth = 0) {
    if (!schema || typeof schema !== "object" || Array.isArray(schema)) return schema;
    // Large shared reference graphs must not prevent the whole agent request.
    // The original MCP schema still validates execution arguments in OpenCode.
    if (--remaining < 0 || depth > 64) return {};
    const result = {};
    for (const [key, value] of Object.entries(schema)) {
      // References are expanded below, so do not also expand unused definitions.
      if (key === "$ref" || key === "$defs" || key === "definitions") continue;
      if (maps.has(key) && value && typeof value === "object") {
        result[key] = Object.fromEntries(Object.entries(value).map(([name, child]) => [name, visit(child, refs, depth + 1)]));
      } else if ((arrays.has(key) || key === "items") && Array.isArray(value)) {
        result[key] = value.map((child) => visit(child, refs, depth + 1));
      } else if (singles.has(key)) {
        result[key] = visit(value, refs, depth + 1);
      } else {
        Object.defineProperty(result, key, { value, enumerable: true, configurable: true, writable: true });
      }
    }
    const ref = schema.$ref;
    if (typeof ref !== "string") return result;
    const target = resolve(ref);
    if (target === undefined) return { ...result, $ref: ref };
    // The recursive boundary remains permissive JSON. Its siblings still apply.
    if (refs.has(ref)) return result;
    const resolved = visit(target, new Set([...refs, ref]), depth + 1);
    return Object.keys(result).length ? { allOf: [resolved, result] } : resolved;
  }
  return visit(root, new Set(["#"]));
}

export default async function ProofStackSchemaCompatibility() {
  return {
    config(config) {
      config.provider ??= {};
      for (const id of ["opencode", "opencode-go"]) {
        const provider = config.provider[id] ??= {};
        const options = provider.options ??= {};
        const nextFetch = options.fetch ?? globalThis.fetch;
        options.fetch = async (input, init) => {
          if (typeof init?.body === "string") {
            let body;
            try { body = JSON.parse(init.body); } catch { /* Non-JSON requests pass through. */ }
            if (typeof body?.model === "string" && body.model.startsWith("muse-spark-") && Array.isArray(body.tools)) {
              const tools = body.tools.map((tool) => {
                const definition = tool.function ?? tool;
                if (!definition.parameters) return tool;
                const repaired = { ...definition, parameters: nonRecursiveSchema(definition.parameters) };
                return tool.function ? { ...tool, function: repaired } : repaired;
              });
              init = { ...init, body: JSON.stringify({ ...body, tools }) };
            }
          }
          return nextFetch(input, init);
        };
      }
    },
  };
}
