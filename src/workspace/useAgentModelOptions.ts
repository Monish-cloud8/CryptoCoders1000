import { useCallback, useEffect, useRef, useState } from "react";
import { listAgentModels, type AgentModelOption } from "../lib/api";
import {
  modelOptionsFromLiveCatalog,
  type ModelOption,
} from "./modelCatalog";

const REFRESH_INTERVAL_MS = 60 * 60 * 1000;
const PROVIDERS_WITH_LIVE_CATALOG = new Set([
  "claude-code",
  "codex-cli",
  "grok-build",
  "kimi-cli",
  "gemini-cli",
  "antigravity",
  "deepseek",
  "copilot-cli",
  "qwen-code",
  "amazon-q",
]);

const liveOptions = new Map<string, ReadonlyArray<ModelOption>>();

function modelOptions(
  providerId: string,
  models: ReadonlyArray<AgentModelOption>,
): ReadonlyArray<ModelOption> {
  return modelOptionsFromLiveCatalog(providerId, models);
}

/**
 * Reads the current model catalog when a provider is selected, when the app
 * returns to the foreground, and hourly while Agent Mode stays open.
 */
export function useAgentModelOptions(providerId: string) {
  const [, setRevision] = useState(0);
  const mounted = useRef(true);

  const refresh = useCallback(async () => {
    if (!PROVIDERS_WITH_LIVE_CATALOG.has(providerId)) return;
    try {
      const current = await listAgentModels(providerId);
      if (current.length > 0) {
        liveOptions.set(providerId, modelOptions(providerId, current));
      }
    } catch {
      // Keep the last successful list. Built-in aliases/fallbacks remain
      // available when the first refresh cannot reach its public source.
    }
    if (mounted.current) setRevision((current) => current + 1);
  }, [providerId]);

  useEffect(() => {
    if (!PROVIDERS_WITH_LIVE_CATALOG.has(providerId)) return;
    mounted.current = true;
    void refresh();

    const refreshWhenVisible = () => {
      if (document.visibilityState === "visible") void refresh();
    };
    window.addEventListener("focus", refreshWhenVisible);
    document.addEventListener("visibilitychange", refreshWhenVisible);
    const timer = window.setInterval(() => void refresh(), REFRESH_INTERVAL_MS);

    return () => {
      mounted.current = false;
      window.removeEventListener("focus", refreshWhenVisible);
      document.removeEventListener("visibilitychange", refreshWhenVisible);
      window.clearInterval(timer);
    };
  }, [providerId, refresh]);

  return {
    modelOptions: liveOptions.get(providerId),
    refresh,
  };
}
