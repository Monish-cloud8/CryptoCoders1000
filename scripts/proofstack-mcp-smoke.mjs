#!/usr/bin/env node

import { McpClient } from "./proofstack-mcp-client.mjs";

const DEFAULT_STATUS_TOOL = "get_projects_and_workspaces";

export function selectReadOnlyStatusTool(tools, requestedName = DEFAULT_STATUS_TOOL) {
  const tool = tools.find((candidate) => candidate?.name === requestedName);
  if (!tool) throw new Error(`The MCP server did not advertise status tool ${requestedName}.`);
  if (tool.annotations?.readOnlyHint !== true) {
    throw new Error(`Status tool ${requestedName} is not explicitly annotated read-only; refusing to call it.`);
  }
  return tool;
}

function requestHeaders(client, { accept = "application/json, text/event-stream", protocolVersion = client.protocolVersion, origin } = {}) {
  const headers = {
    Accept: accept,
    Authorization: `Bearer ${client.token}`,
    "Content-Type": "application/json",
  };
  if (protocolVersion) headers["MCP-Protocol-Version"] = protocolVersion;
  if (client.sessionId) headers["MCP-Session-Id"] = client.sessionId;
  if (origin) headers.Origin = origin;
  return headers;
}

async function expectHttp(client, label, expectedStatus, { method = "POST", body, headers } = {}) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), client.timeoutMs);
  let response;
  try {
    response = await fetch(client.endpoint, {
      method,
      headers,
      body,
      redirect: "error",
      signal: controller.signal,
    });
  } catch (error) {
    const reason = error?.name === "AbortError" ? `timed out after ${client.timeoutMs} ms` : "failed before receiving an HTTP response";
    throw new Error(`${label} ${reason}.`);
  } finally {
    clearTimeout(timer);
  }
  if (response.body) {
    try {
      await response.body.cancel();
    } catch {
      // The status is the assertion; the response body is intentionally discarded.
    }
  }
  if (response.status !== expectedStatus) {
    throw new Error(`${label} expected HTTP ${expectedStatus}, received HTTP ${response.status}.`);
  }
  return response.status;
}

async function verifyTransportRejections(client) {
  const request = { jsonrpc: "2.0", id: 7, method: "tools/list", params: {} };
  const body = JSON.stringify(request);
  const origin403 = await expectHttp(client, "Invalid Origin probe", 403, {
    body,
    headers: requestHeaders(client, { origin: "https://invalid-origin.example" }),
  });
  const protocol400 = await expectHttp(client, "Unsupported protocol-version probe", 400, {
    body,
    headers: requestHeaders(client, { protocolVersion: "1900-01-01" }),
  });
  const get405 = await expectHttp(client, "GET transport probe", 405, {
    method: "GET",
    headers: requestHeaders(client, { accept: "text/event-stream" }),
  });
  const invalidRpc400 = await expectHttp(client, "Invalid JSON-RPC probe", 400, {
    body: JSON.stringify({ jsonrpc: "1.0", id: 8, method: "tools/list" }),
    headers: requestHeaders(client),
  });
  return { invalidOrigin: origin403, unsupportedProtocol: protocol400, getTransport: get405, invalidJsonRpc: invalidRpc400 };
}

function parseOptions(argv) {
  const options = { statusTool: process.env.PROOFSTACK_MCP_STATUS_TOOL || DEFAULT_STATUS_TOOL, timeoutMs: 15_000 };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    if (flag === "--help" || flag === "-h") return { help: true };
    if (flag === "--status-tool" && argv[index + 1]) {
      options.statusTool = argv[++index];
    } else if (flag === "--timeout-ms" && argv[index + 1]) {
      options.timeoutMs = Number(argv[++index]);
    } else {
      throw new Error("Usage: node scripts/proofstack-mcp-smoke.mjs [--status-tool NAME] [--timeout-ms N]");
    }
  }
  if (!Number.isSafeInteger(options.timeoutMs) || options.timeoutMs < 1 || options.timeoutMs > 120_000) {
    throw new Error("--timeout-ms must be an integer from 1 to 120000.");
  }
  return options;
}

function usage() {
  return [
    "Usage: node scripts/proofstack-mcp-smoke.mjs [--status-tool NAME] [--timeout-ms N]",
    "Requires PROOFSTACK_MCP_ENDPOINT and PROOFSTACK_MCP_TOKEN from Control > Copy client config.",
    `Default read-only status tool: ${DEFAULT_STATUS_TOOL}`,
  ].join("\n");
}

async function main(argv) {
  const options = parseOptions(argv);
  if (options.help) {
    process.stdout.write(`${usage()}\n`);
    return;
  }
  if (!process.env.PROOFSTACK_MCP_TOKEN) {
    throw new Error("Set PROOFSTACK_MCP_TOKEN so the smoke can verify unauthenticated access is rejected.");
  }

  const client = new McpClient({ timeoutMs: options.timeoutMs });
  const unauthenticatedStatus = await client.checkUnauthenticatedRejection();
  if (unauthenticatedStatus !== 401) {
    if (unauthenticatedStatus === 403) {
      throw new Error("Unauthenticated probe received HTTP 403; origin/host rejection does not verify bearer authentication.");
    }
    throw new Error(`Unauthenticated initialize was not rejected with HTTP 401 (received ${unauthenticatedStatus}).`);
  }

  await client.connect();
  const tools = await client.listTools();
  const statusTool = selectReadOnlyStatusTool(tools, options.statusTool);
  const transportRejections = await verifyTransportRejections(client);
  const invalidArguments = await client.callTool(statusTool.name, { __proofstack_smoke_invalid_argument: true });
  if (invalidArguments?.isError !== true) {
    throw new Error("Read-only status tool did not reject unsupported arguments with isError: true.");
  }
  const result = await client.callTool(statusTool.name, {});
  if (result?.isError) throw new Error("Read-only status tool returned an MCP tool error.");

  const report = client.printSafe({
    smoke: "passed",
    protocolVersion: "2025-11-25",
    unauthenticatedInitialize: { result: "rejected", httpStatus: unauthenticatedStatus },
    transportRejections,
    advertisedToolCount: tools.length,
    calledTool: statusTool.name,
    readOnly: true,
    invalidToolArguments: { result: "rejected", isError: invalidArguments.isError },
    result,
  });
  process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
}

if (import.meta.url === new URL(process.argv[1], "file:").href) {
  main(process.argv.slice(2)).catch((error) => {
    const token = process.env.PROOFSTACK_MCP_TOKEN;
    process.stderr.write(`${token ? String(error?.message ?? error).split(token).join("[redacted token]") : error?.message ?? error}\n`);
    process.exitCode = 1;
  });
}
