import { useEffect, useState } from "react";
import { listAgentModels, listOpencodeModels } from "../lib/api";
import { modelOptionsFromLiveCatalog } from "./modelCatalog";

export interface SquadModelOption {
  id: string;
  label: string;
  provider?: string;
  name?: string;
}

export type SquadModelCatalogStatus = "loading" | "ready" | "unavailable" | "unsupported";

const MODEL_CATALOG_RUNTIMES = new Set([
  "claude-code",
  "codex-cli",
  "grok-build",
  "opencode",
]);

const modelCache = new Map<string, SquadModelOption[]>();
const modelRequests = new Map<string, Promise<SquadModelOption[]>>();

export function supportsSquadModelSelection(runtimeId: string): boolean {
  return MODEL_CATALOG_RUNTIMES.has(runtimeId);
}

function fetchModels(runtimeId: string): Promise<SquadModelOption[]> {
  const currentRequest = modelRequests.get(runtimeId);
  if (currentRequest !== undefined) return currentRequest;

  const request = (async () => {
    if (runtimeId === "opencode") {
      const models = await listOpencodeModels();
      return models.map((model) => ({
        id: model.id,
        label: model.name,
        provider: model.provider,
        name: model.name,
      }));
    }

    const models = await listAgentModels(runtimeId);
    return modelOptionsFromLiveCatalog(runtimeId, models)
      .filter((model) => model.id.length > 0)
      .map(({ id, label }) => ({ id, label }));
  })().finally(() => {
    modelRequests.delete(runtimeId);
  });

  modelRequests.set(runtimeId, request);
  return request;
}

/** Reads the selected CLI's current model list, sharing simultaneous requests. */
export function useSquadModelOptions(runtimeId: string): {
  options: ReadonlyArray<SquadModelOption>;
  status: SquadModelCatalogStatus;
} {
  const [state, setState] = useState<{
    runtimeId: string;
    options: SquadModelOption[];
    status: SquadModelCatalogStatus;
  }>(() => ({
    runtimeId,
    options: modelCache.get(runtimeId) ?? [],
    status: supportsSquadModelSelection(runtimeId)
      ? "loading"
      : "unsupported",
  }));

  useEffect(() => {
    if (!supportsSquadModelSelection(runtimeId)) {
      setState({ runtimeId, options: [], status: "unsupported" });
      return;
    }

    let active = true;
    const cached = modelCache.get(runtimeId) ?? [];
    setState({ runtimeId, options: cached, status: "loading" });
    void fetchModels(runtimeId)
      .then((options) => {
        modelCache.set(runtimeId, options);
        if (active) setState({ runtimeId, options, status: "ready" });
      })
      .catch(() => {
        if (active) setState({ runtimeId, options: cached, status: "unavailable" });
      });

    return () => {
      active = false;
    };
  }, [runtimeId]);

  if (state.runtimeId !== runtimeId) {
    return {
      options: modelCache.get(runtimeId) ?? [],
      status: supportsSquadModelSelection(runtimeId) ? "loading" : "unsupported",
    };
  }

  return state;
}
