import assert from "node:assert/strict";
import { test } from "node:test";
import {
  pluginContextPrompt,
  providerAvailability,
  toolCountLabel,
  toolsByProvider,
} from "./agentTools.ts";
import type {
  AgentTool,
  PluginsView,
  ProviderToolStatus,
} from "../types.ts";

function tool(providerId: string, toolName: string): AgentTool {
  return {
    providerId,
    serverName: providerId,
    toolName,
    description: "",
    inputSchema: { type: "object" },
  };
}

function pluginsView(
  connections: Array<{ pluginId: string; status: "connected" | "expired" }>,
): PluginsView {
  return {
    storeAvailable: true,
    entries: connections.map((connection) => ({
      id: connection.pluginId,
      displayName: connection.pluginId.toUpperCase(),
      summary: "",
      category: "developer",
      authKind: "oauth",
      transport: { kind: "remote", url: "https://example.test/mcp" },
      headerName: null,
      endpointConfigurable: false,
      documentationUrl: "",
      keyLabel: null,
      keyUrl: null,
      permissions: [],
      setupSteps: [],
      flow: "authorize",
    })),
    connections: connections.map((connection) => ({
      pluginId: connection.pluginId,
      connectedAt: 0,
      authKind: "oauth",
      status: connection.status,
      accountLabel: null,
      lastFourCharacters: null,
      tokenExpiresAt: null,
    })),
    enabledAgents: {},
  };
}

test("tools group by provider and keep discovery order", () => {
  const grouped = toolsByProvider([
    tool("github", "search_issues"),
    tool("linear", "list_issues"),
    tool("github", "create_issue"),
  ]);
  assert.deepEqual(
    grouped.get("github")?.map((entry) => entry.toolName),
    ["search_issues", "create_issue"],
  );
  assert.deepEqual(
    grouped.get("linear")?.map((entry) => entry.toolName),
    ["list_issues"],
  );
  assert.equal(grouped.size, 2);
});

test("an empty tool list groups to nothing", () => {
  assert.equal(toolsByProvider([]).size, 0);
});

test("only connected providers get a standing at all", () => {
  const availability = providerAvailability(
    pluginsView([
      { pluginId: "github", status: "connected" },
      { pluginId: "linear", status: "expired" },
    ]),
    [{ providerId: "github", available: true, reason: null }],
  );
  assert.deepEqual(
    availability.map((entry) => entry.providerId),
    ["github"],
  );
});

test("the registry status decides availability, and its reason is shown", () => {
  const availability = providerAvailability(
    pluginsView([{ pluginId: "github", status: "connected" }]),
    [
      {
        providerId: "github",
        available: false,
        reason: "GitHub cannot be loaded by this agent runtime.",
      },
    ],
  );
  assert.equal(availability[0].available, false);
  assert.equal(
    availability[0].reason,
    "GitHub cannot be loaded by this agent runtime.",
  );
  assert.equal(availability[0].displayName, "GITHUB");
});

test("a connected provider the registry does not name is unavailable, not assumed", () => {
  const availability = providerAvailability(
    pluginsView([{ pluginId: "custom", status: "connected" }]),
    [],
  );
  assert.equal(availability[0].available, false);
  assert.ok(availability[0].reason);
});

test("an available provider carries no reason", () => {
  const availability = providerAvailability(
    pluginsView([{ pluginId: "github", status: "connected" }]),
    [{ providerId: "github", available: true, reason: null }],
  );
  assert.equal(availability[0].available, true);
  assert.equal(availability[0].reason, null);
});

test("plugin context names only servers prepared for this Agent", () => {
  const context = pluginContextPrompt(
    pluginsView([
      { pluginId: "x", status: "connected" },
      { pluginId: "apollo", status: "connected" },
    ]),
    ["x"],
  );
  assert.match(context, /Connected FlagForge AI plugins provisioned for this Agent: X \(@x\)\./);
  assert.doesNotMatch(context, /APOLLO/);
});

test("plugin context reports when no server was prepared", () => {
  const context = pluginContextPrompt(
    pluginsView([{ pluginId: "x", status: "connected" }]),
    [],
  );
  assert.match(context, /No connected FlagForge AI plugins are currently provisioned/);
});

test("tool counts read naturally", () => {
  assert.equal(toolCountLabel(1), "1 tool");
  assert.equal(toolCountLabel(4), "4 tools");
  assert.equal(toolCountLabel(0), "0 tools");
});
