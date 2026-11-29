#!/usr/bin/env node

const MCP_PROTOCOL_VERSION = "2025-11-25";
const DEFAULT_TIMEOUT_MS = 15_000;

function redact(value, token, endpoint) {
  let text = String(value);
  if (token) text = text.split(token).join("[redacted token]");
  if (endpoint) text = text.split(endpoint).join("[MCP endpoint]");
  return text;
}

function sanitize(value, token, endpoint) {
  if (typeof value === "string") return redact(value, token, endpoint);
  if (Array.isArray(value)) return value.map((item) => sanitize(item, token, endpoint));
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value).map(([key, item]) => [key, sanitize(item, token, endpoint)]),
    );
  }
  return value;
}

function parseSse(text) {
  const messages = [];
  let data = [];
  for (const line of text.split(/\r?\n/)) {
    if (line === "") {
      if (data.length) messages.push(data.join("\n"));
      data = [];
    } else if (line.startsWith("data:")) {
      data.push(line.slice(5).trimStart());
    }
  }
  if (data.length) messages.push(data.join("\n"));
  return messages.filter((message) => message.trim() !== "").map((message) => JSON.parse(message));
}

async function decodeResponse(response, { id, token, endpoint }) {
  const body = await response.text();
  if (!body.trim()) return undefined;
  const contentType = response.headers.get("content-type") ?? "";
  try {
    const messages = contentType.includes("text/event-stream")
      ? parseSse(body)
      : [JSON.parse(body)];
    const payload = id === undefined ? messages.at(-1) : messages.find((item) => item?.id === id);
    if (!payload && id !== undefined) {
      throw new Error("MCP response did not contain the matching JSON-RPC response");
    }
    if (payload?.error) {
      const details = sanitize(payload.error, token, endpoint);
      throw new Error(`MCP error: ${JSON.stringify(details)}`);
    }
    return payload?.result;
  } catch (error) {
    if (error instanceof SyntaxError) {
      const excerpt = redact(body.slice(0, 240), token, endpoint);
      throw new Error(`MCP server returned an unreadable response (${excerpt})`);
    }
    throw error;
  }
}

export class McpClient {
  constructor({ endpoint = process.env.PROOFSTACK_MCP_ENDPOINT, token = process.env.PROOFSTACK_MCP_TOKEN, timeoutMs = DEFAULT_TIMEOUT_MS } = {}) {
    if (!endpoint) throw new Error("Set PROOFSTACK_MCP_ENDPOINT to the local MCP /mcp URL.");
    let parsed;
    try {
      parsed = new URL(endpoint);
    } catch {
      throw new Error("PROOFSTACK_MCP_ENDPOINT must be a valid HTTP(S) URL.");
    }
    if (!["http:", "https:"].includes(parsed.protocol) || parsed.username || parsed.password) {
      throw new Error("PROOFSTACK_MCP_ENDPOINT must be an HTTP(S) URL without embedded credentials.");
    }
    if (!["127.0.0.1", "localhost", "[::1]"].includes(parsed.hostname) || parsed.pathname !== "/mcp" || parsed.search || parsed.hash) {
      throw new Error("PROOFSTACK_MCP_ENDPOINT must be a loopback URL ending in /mcp without a query or fragment.");
    }
    if (!Number.isSafeInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 120_000) {
      throw new Error("Timeout must be an integer from 1 to 120000 milliseconds.");
    }
    this.endpoint = parsed.toString();
    this.token = token || undefined;
    this.timeoutMs = timeoutMs;
    this.sessionId = undefined;
    this.protocolVersion = undefined;
    this.nextId = 1;
  }

  async #post(message, { unauthenticated = false } = {}) {
    const headers = {
      Accept: "application/json, text/event-stream",
      "Content-Type": "application/json",
    };
    if (!unauthenticated && this.token) headers.Authorization = `Bearer ${this.token}`;
    if (this.protocolVersion) headers["MCP-Protocol-Version"] = this.protocolVersion;
    if (this.sessionId) headers["MCP-Session-Id"] = this.sessionId;

    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), this.timeoutMs);
    try {
      const response = await fetch(this.endpoint, {
        method: "POST",
        headers,
        body: JSON.stringify(message),
        signal: controller.signal,
        redirect: "error",
      });
      if (response.status === 401 || response.status === 403) {
        await response.body?.cancel();
        return { response, result: undefined };
      }
      if (!response.ok && response.status !== 202) {
        throw new Error(`MCP server returned HTTP ${response.status}`);
      }
      if (response.status === 202) return { response, result: undefined };
      return {
        response,
        result: await decodeResponse(response, {
          id: Object.hasOwn(message, "id") ? message.id : undefined,
          token: this.token,
          endpoint: this.endpoint,
        }),
      };
    } catch (error) {
      if (error?.name === "AbortError") throw new Error(`MCP request timed out after ${this.timeoutMs} ms.`);
      throw new Error(redact(error?.message ?? error, this.token, this.endpoint));
    } finally {
      clearTimeout(timer);
    }
  }

  async checkUnauthenticatedRejection() {
    const message = {
      jsonrpc: "2.0",
      id: this.nextId++,
      method: "initialize",
      params: {
        protocolVersion: MCP_PROTOCOL_VERSION,
        capabilities: {},
        clientInfo: { name: "proofstack-mcp-smoke", version: "0.1.0" },
      },
    };
    const { response } = await this.#post(message, { unauthenticated: true });
    return response.status;
  }

  async initialize() {
    const message = {
      jsonrpc: "2.0",
      id: this.nextId++,
      method: "initialize",
      params: {
        protocolVersion: MCP_PROTOCOL_VERSION,
        capabilities: {},
        clientInfo: { name: "proofstack-mcp-cli", version: "0.1.0" },
      },
    };
    const { response, result } = await this.#post(message);
    if (response.status === 401) throw new Error("MCP authentication failed (HTTP 401). Check PROOFSTACK_MCP_TOKEN.");
    if (response.status === 403) throw new Error("MCP server denied the request (HTTP 403). Check its origin/host policy.");
    this.sessionId = response.headers.get("MCP-Session-Id") ?? undefined;
    if (result?.protocolVersion !== MCP_PROTOCOL_VERSION) {
      throw new Error(`MCP server negotiated ${result?.protocolVersion ?? "no protocol version"}; expected ${MCP_PROTOCOL_VERSION}.`);
    }
    this.protocolVersion = result.protocolVersion;
    return result;
  }

  async notifyInitialized() {
    const message = { jsonrpc: "2.0", method: "notifications/initialized" };
    const { response } = await this.#post(message);
    if (response.status === 401) throw new Error("MCP authentication failed during initialized notification (HTTP 401).");
    if (response.status === 403) throw new Error("MCP server denied the initialized notification (HTTP 403).");
  }

  async request(method, params = {}) {
    const message = { jsonrpc: "2.0", id: this.nextId++, method, params };
    const { response, result } = await this.#post(message);
    if (response.status === 401) throw new Error("MCP authentication failed (HTTP 401). Check PROOFSTACK_MCP_TOKEN.");
    if (response.status === 403) throw new Error("MCP server denied the request (HTTP 403). Check its origin/host policy.");
    return result;
  }

  async connect() {
    await this.initialize();
    await this.notifyInitialized();
    return this;
  }

  async listTools() {
    const result = await this.request("tools/list");
    if (!Array.isArray(result?.tools)) throw new Error("MCP server returned no tools list.");
    return result.tools;
  }

  async callTool(name, args = {}) {
    return this.request("tools/call", { name, arguments: args });
  }

  printSafe(value) {
    return sanitize(value, this.token, this.endpoint);
  }
}

export function parseToolArguments(text) {
  if (text === undefined) return {};
  let value;
  try {
    value = JSON.parse(text);
  } catch {
    throw new Error("Tool arguments must be valid JSON.");
  }
  if (!value || Array.isArray(value) || typeof value !== "object") {
    throw new Error("Tool arguments must be a JSON object.");
  }
  return value;
}

function usage() {
  return [
    "Usage:",
    "  node scripts/proofstack-mcp-client.mjs list",
    "  node scripts/proofstack-mcp-client.mjs call <tool-name> [JSON_ARGS]",
    "",
    "Set PROOFSTACK_MCP_ENDPOINT to the app's local Streamable HTTP /mcp URL.",
    "Set PROOFSTACK_MCP_TOKEN when bearer authentication is enabled.",
  ].join("\n");
}

async function main(argv) {
  const [command, name, rawArgs, ...extra] = argv;
  if (command === "--help" || command === "-h" || command === undefined) {
    process.stdout.write(`${usage()}\n`);
    return;
  }
  if (extra.length || !["list", "call"].includes(command)) throw new Error(usage());
  if (command === "call" && (!name || name.startsWith("-"))) throw new Error(usage());
  if (command === "list" && (name || rawArgs !== undefined)) throw new Error(usage());
  const args = command === "call" ? parseToolArguments(rawArgs) : undefined;
  const client = await new McpClient().connect();
  const result = command === "list"
    ? { tools: await client.listTools() }
    : await client.callTool(name, args);
  process.stdout.write(`${JSON.stringify(client.printSafe(result), null, 2)}\n`);
  if (result?.isError) process.exitCode = 1;
}

if (import.meta.url === new URL(process.argv[1], "file:").href) {
  main(process.argv.slice(2)).catch((error) => {
    process.stderr.write(`${redact(error?.message ?? error, process.env.PROOFSTACK_MCP_TOKEN, process.env.PROOFSTACK_MCP_ENDPOINT)}\n`);
    process.exitCode = 1;
  });
}
