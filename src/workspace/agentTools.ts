import type {
  AgentTool,
  PluginEntry,
  PluginsView,
  ProviderToolStatus,
} from "../types";
import { computerUseContextPrompt } from "./computerUse.ts";

export { computerUseContextPrompt };

/**
 * The renderer's read of the central tool registry for one agent.
 *
 * The registry itself lives in Rust (`tools.rs`): availability is derived from
 * real connection state at call time, and discovery/execution speak the
 * provider's MCP server. This module only reshapes those answers for the chat
 * UI — grouping tools by provider and merging per-provider standing with the
 * catalog's names. It never sees a credential.
 */

/** Groups a flat tool list by the provider that serves it, keeping each
 * provider's tools in discovery order. */
export function toolsByProvider(
  tools: AgentTool[],
): Map<string, AgentTool[]> {
  const grouped = new Map<string, AgentTool[]>();
  for (const tool of tools) {
    const list = grouped.get(tool.providerId);
    if (list === undefined) {
      grouped.set(tool.providerId, [tool]);
    } else {
      list.push(tool);
    }
  }
  return grouped;
}

/** One provider's standing for one agent, merged with its catalog identity so
 * the UI can name it. `available` is the registry's answer, never a guess. */
export interface ProviderAvailability {
  providerId: string;
  displayName: string;
  available: boolean;
  /** Why the provider contributes no tools, when it does not. Safe to show. */
  reason: string | null;
}

/**
 * Merges the plugins view with the registry's per-provider statuses for one
 * agent.
 *
 * Only providers with a live connection are considered at all — a provider
 * that is not connected has no standing to report. Among those, the registry
 * status decides availability; a connected provider the status does not name
 * (for example one with no transport yet) is reported as unavailable rather
 * than silently assumed usable.
 */
export function providerAvailability(
  plugins: PluginsView,
  statuses: ProviderToolStatus[],
): ProviderAvailability[] {
  const byId = new Map(statuses.map((status) => [status.providerId, status]));
  const names = new Map<string, PluginEntry>(
    plugins.entries.map((entry) => [entry.id, entry]),
  );
  const connected = plugins.connections.filter(
    (connection) => connection.status === "connected",
  );
  return connected.map((connection) => {
    const status = byId.get(connection.pluginId);
    const entry = names.get(connection.pluginId);
    return {
      providerId: connection.pluginId,
      displayName: entry?.displayName ?? connection.pluginId,
      available: status?.available ?? false,
      reason:
        status?.reason ??
        (status === undefined
          ? "This provider has no endpoint FlagForge AI can reach yet."
          : null),
    };
  });
}

/**
 * Gives the provider a truthful connection summary for this chat. The ids are
 * returned by the native launch planner, so a stale or unusable connection
 * record cannot be mistaken for an MCP server that the Agent can use.
 */
export function pluginContextPrompt(
  plugins: PluginsView | null,
  injectedPluginIds: string[] | null,
): string {
  if (plugins === null || injectedPluginIds === null) return "";

  const names = new Map(
    plugins.entries.map((entry) => [entry.id, entry.displayName]),
  );
  const connected = [...new Set(injectedPluginIds)].map((id) => {
    const displayName = names.get(id) ?? id;
    return `${displayName} (@${id})`;
  });
  const summary = connected.length > 0
    ? `Connected FlagForge AI plugins provisioned for this Agent: ${connected.join(", ")}.`
    : "No connected FlagForge AI plugins are currently provisioned for this Agent.";

  return [
    "FlagForge AI plugin context (authoritative for this chat):",
    summary,
    "These services are available through MCP when their tools are relevant. If the user asks about connection status, answer from this context. Do not claim a plugin is disconnected merely because it is not configured inside the provider CLI.",
  ].join("\n");
}

/** Counts the tools a provider offers, phrased for a menu row. */
export function toolCountLabel(count: number): string {
  if (count === 1) return "1 tool";
  return `${count} tools`;
}
