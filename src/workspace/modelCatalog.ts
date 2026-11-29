/**
 * The model and reasoning-effort catalog, shared by every surface that lets a
 * person choose how an agent thinks: the Agent composer, the agent defaults
 * pane, and the workspace chat pane. Keeping it in one place keeps those three
 * surfaces offering the same models with the same vendor marks.
 */

/** The runtime with a structured chat stream. Everything else degrades. */
export const STRUCTURED_RUNTIME = "claude-code";

/** `--effort` choices from the installed `claude --help`, plus its default. */
export type EffortOption = { id: string; label: string };

export const EFFORT_OPTIONS: ReadonlyArray<EffortOption> = [
  { id: "", label: "Default effort" },
  { id: "low", label: "low" },
  { id: "medium", label: "medium" },
  { id: "high", label: "high" },
  { id: "xhigh", label: "xhigh" },
  { id: "max", label: "max" },
];

export type ModelOption = {
  id: string;
  label: string;
  effortOptions?: ReadonlyArray<EffortOption>;
};

/**
 * The model aliases the installed CLI documents and Rust's catalog names.
 * The empty id is the CLI's own default, which is never claimed to be a model.
 */
export const MODEL_OPTIONS: ReadonlyArray<ModelOption> = [
  { id: "", label: "Provider default", effortOptions: EFFORT_OPTIONS },
  { id: "fable", label: "Latest Fable", effortOptions: EFFORT_OPTIONS },
  { id: "opus", label: "Latest Opus", effortOptions: EFFORT_OPTIONS },
  { id: "sonnet", label: "Latest Sonnet", effortOptions: EFFORT_OPTIONS },
];

/** Current Codex CLI / Codex app models available to Agent Mode. */
export const CODEX_MODEL_OPTIONS: ReadonlyArray<ModelOption> = [
  { id: "", label: "Codex default", effortOptions: EFFORT_OPTIONS },
  { id: "gpt-6.1-sol", label: "GPT-6.1 Sol", effortOptions: EFFORT_OPTIONS },
  { id: "gpt-6-astra", label: "GPT-6 Astra", effortOptions: EFFORT_OPTIONS },
  { id: "gpt-6-sol", label: "GPT-6 Sol", effortOptions: EFFORT_OPTIONS },
  { id: "gpt-6-luna", label: "GPT-6 Luna", effortOptions: EFFORT_OPTIONS },
  { id: "gpt-5.6-sol", label: "GPT-5.6 Sol", effortOptions: EFFORT_OPTIONS },
  { id: "gpt-5.6-terra", label: "GPT-5.6 Terra", effortOptions: EFFORT_OPTIONS },
  { id: "gpt-5.6-luna", label: "GPT-5.6 Luna", effortOptions: EFFORT_OPTIONS },
  { id: "gpt-5.5", label: "GPT-5.5", effortOptions: EFFORT_OPTIONS },
];

/** Current Grok Build CLI models. */
export const GROK_MODEL_OPTIONS: ReadonlyArray<ModelOption> = [
  { id: "", label: "Provider default" },
  { id: "grok-4.7", label: "Grok 4.7" },
  { id: "grok-4.7-build-fast", label: "Grok 4.7 Build Fast" },
  { id: "grok-4.6", label: "Grok 4.6" },
  { id: "grok-4.5", label: "Grok 4.5" },
];

/** Current Kimi Code CLI models. */
export const KIMI_MODEL_OPTIONS: ReadonlyArray<ModelOption> = [
  { id: "", label: "Provider default" },
  { id: "kimi-k3", label: "Kimi K3" },
  { id: "kimi-k2.7-code", label: "Kimi K2.7 Code" },
  { id: "kimi-k2.7-code-highspeed", label: "Kimi K2.7 Code HighSpeed" },
];

/**
 * Merge a provider's current catalog with its provider-default choice. Claude
 * keeps its rolling aliases beside full model IDs, so aliases keep selecting
 * whichever release the installed CLI currently treats as latest.
 */
export function modelOptionsFromLiveCatalog(
  providerId: string,
  models: ReadonlyArray<{
    id: string;
    label: string;
    effortLevels: ReadonlyArray<string>;
  }>,
): ReadonlyArray<ModelOption> {
  const defaults =
    providerId === STRUCTURED_RUNTIME
      ? MODEL_OPTIONS
      : providerId === "codex-cli"
        ? CODEX_MODEL_OPTIONS.slice(0, 1)
        : providerId === "grok-build"
          ? GROK_MODEL_OPTIONS.slice(0, 1)
          : providerId === "kimi-cli"
            ? KIMI_MODEL_OPTIONS.slice(0, 1)
            : [{ id: "", label: "Provider default" } satisfies ModelOption];
  const effortById = new Map(EFFORT_OPTIONS.map((option) => [option.id, option]));
  const dynamic = models
    .filter((model) => isCurrentProviderModel(providerId, model.id))
    .map((model) => ({
      id: model.id,
      label: model.label,
      effortOptions:
        providerId === STRUCTURED_RUNTIME || providerId === "codex-cli"
          ? EFFORT_OPTIONS
          : model.effortLevels
              .map((id) => effortById.get(id))
              .filter((option): option is EffortOption => option !== undefined),
    }));
  const ids = new Set(defaults.map((option) => option.id));
  return [...defaults, ...dynamic.filter((option) => !ids.has(option.id))];
}

export function modelOptionsForProvider(
  providerId: string,
  customModelOptions?: ReadonlyArray<ModelOption>,
): ReadonlyArray<ModelOption> {
  if (customModelOptions !== undefined) {
    return customModelOptions.filter(
      (option) => option.id.length === 0 || isCurrentProviderModel(providerId, option.id),
    );
  }
  if (providerId === "codex-cli") return CODEX_MODEL_OPTIONS;
  if (providerId === STRUCTURED_RUNTIME) return MODEL_OPTIONS;
  if (providerId === "grok-build") return GROK_MODEL_OPTIONS;
  if (providerId === "kimi-cli") return KIMI_MODEL_OPTIONS;
  return [];
}

/** Models a coding CLI currently accepts, excluding retired API and media ids. */
export function isCurrentProviderModel(providerId: string, modelId: string): boolean {
  const id = modelId.toLowerCase();
  if (id.length === 0) return true;
  if (providerId === "codex-cli") return isCodexReleaseModel(id);
  if (providerId === STRUCTURED_RUNTIME) return isClaudeCodeModel(id);
  if (providerId === "grok-build") return isGrokBuildModel(id);
  if (providerId === "kimi-cli") return isKimiCodeModel(id);
  if (providerId === "gemini-cli" || providerId === "antigravity") {
    return id.startsWith("gemini-") && !isNonAgentModelId(id);
  }
  if (providerId === "deepseek") {
    return id.includes("deepseek") && !id.includes("vision") && !isNonAgentModelId(id);
  }
  return !isNonAgentModelId(id);
}

function isNonAgentModelId(id: string): boolean {
  return [
    "image",
    "imagine",
    "realtime",
    "audio",
    "tts",
    "whisper",
    "transcribe",
    "embed",
    "veo",
    "lyria",
    "daybreak",
    "chatgpt-image",
    "video",
    "omni",
    "computer-use",
    "deep-research",
  ].some((needle) => id.includes(needle));
}

function isCodexReleaseModel(id: string): boolean {
  if (
    isNonAgentModelId(id) ||
    id.includes("pro") ||
    id.includes("mini") ||
    id.includes("nano") ||
    id.includes("chat") ||
    id.includes("spark") ||
    id.startsWith("gpt-4") ||
    id.startsWith("chatgpt") ||
    id.startsWith("o1") ||
    id.startsWith("o3") ||
    id.startsWith("o4")
  ) {
    return false;
  }
  return (
    id === "gpt-5.5" ||
    id.startsWith("gpt-6-") ||
    id.startsWith("gpt-6.") ||
    id.startsWith("gpt-5.6-")
  );
}

function isClaudeCodeModel(id: string): boolean {
  if (id === "fable" || id === "opus" || id === "sonnet") return true;
  if (id.includes("haiku") || /-\d{8}$/.test(id)) return false;
  if (id.includes("sonnet-4") || id.includes("opus-4")) return false;
  return id.includes("sonnet") || id.includes("opus") || id.includes("fable");
}

function isGrokBuildModel(id: string): boolean {
  if (isNonAgentModelId(id) || id.includes("multi-agent") || id.startsWith("grok-build-")) {
    return false;
  }
  const match = /^grok-4\.(\d+)/.exec(id);
  if (match === null) return false;
  return Number(match[1]) >= 5;
}

function isKimiCodeModel(id: string): boolean {
  return id.startsWith("kimi-k2.7") || id.startsWith("kimi-k3");
}

export function effortOptionsForModel(
  providerId: string,
  modelId: string,
  customModelOptions?: ReadonlyArray<ModelOption>,
): ReadonlyArray<EffortOption> {
  return (
    modelOptionsForProvider(providerId, customModelOptions).find(
      (option) => option.id === modelId,
    )?.effortOptions ?? []
  );
}

/**
 * The vendor mark that best names a model or, failing that, its provider — so a
 * model list reads as brands rather than as a column of identical glyphs.
 */
export function iconKeyForModelOrProvider(providerId: string, modelId?: string): string {
  if (modelId && modelId.length > 0) {
    const m = modelId.toLowerCase();
    if (
      m.includes("gpt") ||
      m.includes("codex") ||
      m.includes("o1") ||
      m.includes("o3") ||
      m.includes("o4") ||
      m.includes("davinci")
    ) {
      return "codex";
    }
    if (
      m.includes("claude") ||
      m.includes("sonnet") ||
      m.includes("opus") ||
      m.includes("fable") ||
      m.includes("haiku")
    ) {
      return "claude";
    }
    if (m.includes("gemini")) return "gemini";
    if (m.includes("deepseek")) return "deepseek";
    if (m.includes("mistral") || m.includes("codestral")) return "mistral";
    if (m.includes("qwen")) return "qwen";
    if (m.includes("grok")) return "grok";
    if (m.includes("kimi") || m.includes("moonshot")) return "kimi";
  }
  if (providerId) {
    const p = providerId.toLowerCase();
    if (p.includes("codex") || p.includes("openai") || p.includes("chatgpt")) return "codex";
    if (p.includes("claude") || p.includes("anthropic")) return "claude";
    if (p.includes("gemini") || p.includes("google")) return "gemini";
    if (p.includes("opencode")) return "opencode";
    if (p.includes("cursor")) return "cursor";
    if (p.includes("grok")) return "grok";
    if (p.includes("kimi")) return "kimi";
    if (p.includes("droid") || p.includes("factory")) return "droid";
    if (p.includes("copilot")) return "copilot";
    if (p.includes("deepseek")) return "deepseek";
    if (p.includes("mistral")) return "mistral";
    if (p.includes("qwen")) return "qwen";
    return providerId;
  }
  return "claude";
}
