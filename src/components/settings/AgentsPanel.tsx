import { useEffect, useState } from "react";
import { AgentIcon } from "../AgentIcon";
import { Badge } from "../Badge";
import { Button } from "../Button";
import { CheckIcon, RefreshIcon, ShieldIcon, TerminalIcon } from "../Icons";
import { AgentRow } from "./AgentRow";
import {
  byUsefulness,
  defaultChoiceAgents,
  isInstalled,
  isShell,
} from "../../workspace/agents";
import {
  readChoices,
  writeChoices,
  type OnboardingChoices,
} from "../../workspace/onboarding";
import {
  agentGateways,
  autoPermissions,
  configureAgentGateway,
  errorMessage,
  removeAgentGateway,
  saveProviderCredential,
  setAutoPermissions,
} from "../../lib/api";
import type {
  AgentGatewayView,
  AgentOverride,
  RuntimeDetection,
} from "../../types";

/**
 * One supported agent's gateway card: where its CLI points and whether the
 * key that unlocks it is saved.
 */
function GatewayCard({
  gateway,
  busy,
  onSave,
  onRemove,
  error,
}: {
  gateway: AgentGatewayView;
  busy: boolean;
  onSave: (
    agentId: string,
    credentialId: string,
    baseUrl: string,
    model: string,
    secret: string,
  ) => void;
  onRemove: (agentId: string) => void;
  error: string | null;
}) {
  const [baseUrl, setBaseUrl] = useState(gateway.baseUrl || "");
  const [model, setModel] = useState(gateway.model ?? "");
  const [secret, setSecret] = useState("");
  const storeAvailable =
    gateway.key.providerAvailability === "credentialStoreAvailable";
  const keyConfigured = gateway.key.configured;
  const needsSecret = !keyConfigured;
  const saveable =
    baseUrl.trim().length > 0 && (!needsSecret || secret.trim().length > 0);

  return (
    <div className="gateway-card">
      <div className="gateway-card__head">
        <div className="gateway-card__title-wrap">
          <h3 className="gateway-card__title">{gateway.displayName} Gateway</h3>
          <p className="gateway-card__sub">
            Route {gateway.displayName} through a custom Anthropic-compatible gateway.
          </p>
        </div>
        <Badge tone={gateway.configured ? "accent" : "neutral"}>
          {gateway.configured ? "Configured" : "Not set"}
        </Badge>
      </div>

      <div className="gateway-card__facts">
        <div className="gateway-card__fact-row">
          <span className="gateway-card__fact-label">API Key Storage</span>
          <span className="gateway-card__fact-value">
            {!storeAvailable
              ? "Secure store unavailable"
              : keyConfigured
                ? `Saved securely${gateway.key.lastFourCharacters ? ` (…${gateway.key.lastFourCharacters})` : ""}`
                : gateway.configured
                  ? "Missing — required to launch"
                  : "Not saved"}
          </span>
        </div>
      </div>

      {storeAvailable ? (
        <div className="gateway-card__fields">
          <div className="gateway-card__field">
            <span className="gateway-card__field-label">Base URL</span>
            <input
              type="text"
              className="task__input gateway-card__input"
              value={baseUrl}
              placeholder="https://agentrouter.org"
              aria-label={`${gateway.displayName} gateway base URL`}
              onChange={(event) => setBaseUrl(event.currentTarget.value)}
            />
          </div>
          <div className="gateway-card__field">
            <span className="gateway-card__field-label">Model override (optional)</span>
            <input
              type="text"
              className="task__input gateway-card__input"
              value={model}
              placeholder="claude-3-7-sonnet"
              aria-label={`${gateway.displayName} gateway model`}
              onChange={(event) => setModel(event.currentTarget.value)}
            />
          </div>
          <div className="gateway-card__field">
            <span className="gateway-card__field-label">
              {keyConfigured ? "Replace API Key" : "Gateway API Key"}
            </span>
            <input
              type="password"
              className="task__input gateway-card__input"
              value={secret}
              placeholder={
                keyConfigured
                  ? "Paste new key to replace (optional)"
                  : "sk-ant-..."
              }
              aria-label={`${gateway.displayName} gateway API key`}
              onChange={(event) => setSecret(event.currentTarget.value)}
            />
          </div>
          <div className="gateway-card__actions">
            <Button
              compact
              disabled={busy || !saveable}
              onClick={() =>
                onSave(
                  gateway.agentId,
                  gateway.credentialId,
                  baseUrl.trim(),
                  model.trim(),
                  secret.trim(),
                )
              }
            >
              {gateway.configured ? "Update Gateway" : "Save Gateway"}
            </Button>
            {gateway.configured ? (
              <Button
                variant="ghost"
                compact
                disabled={busy}
                onClick={() => onRemove(gateway.agentId)}
              >
                Remove
              </Button>
            ) : null}
          </div>
        </div>
      ) : (
        <p className="muted">
          A gateway needs its API key in the OS secure credential store, which is currently unavailable.
        </p>
      )}

      {error ? (
        <p className="alert" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}

type AgentsPanelProps = {
  runtimes: RuntimeDetection[] | null;
  loading: boolean;
  error: string | null;
  busy: boolean;
  onRefresh: () => void;
  onConfigure: (configuration: AgentOverride) => Promise<void>;
  onReset: (agentId: string) => Promise<void>;
  onOpenDocumentation: (url: string) => void;
};

export function AgentsPanel({
  runtimes,
  loading,
  error,
  busy,
  onRefresh,
  onConfigure,
  onReset,
  onOpenDocumentation,
}: AgentsPanelProps) {
  const [choices, setChoices] = useState<OnboardingChoices>(readChoices);
  const [autoPermitted, setAutoPermitted] = useState(true);
  const [autoAgents, setAutoAgents] = useState<string[]>([]);
  const [gateways, setGateways] = useState<AgentGatewayView[] | null>(null);
  const [gatewayBusy, setGatewayBusy] = useState(false);
  const [gatewayError, setGatewayError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    autoPermissions()
      .then((view) => {
        if (!live) return;
        setAutoPermitted(view.enabled);
        setAutoAgents(view.supportedAgentIds);
      })
      .catch(() => {});
    agentGateways()
      .then((views) => {
        if (!live) return;
        setGateways(views);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);

  const saveGateway = (
    agentId: string,
    credentialId: string,
    baseUrl: string,
    model: string,
    secret: string,
  ) => {
    setGatewayBusy(true);
    setGatewayError(null);
    const savedKey =
      secret.length > 0
        ? saveProviderCredential(credentialId, secret)
        : Promise.resolve();
    savedKey
      .then(() => configureAgentGateway(agentId, baseUrl, model || null))
      .then(setGateways)
      .catch((cause: unknown) => setGatewayError(errorMessage(cause)))
      .finally(() => setGatewayBusy(false));
  };

  const removeGateway = (agentId: string) => {
    setGatewayBusy(true);
    setGatewayError(null);
    removeAgentGateway(agentId)
      .then(setGateways)
      .catch((cause: unknown) => setGatewayError(errorMessage(cause)))
      .finally(() => setGatewayBusy(false));
  };

  const chooseAuto = (enabled: boolean) => {
    setAutoPermitted(enabled);
    setAutoPermissions(enabled)
      .then((view) => setAutoPermitted(view.enabled))
      .catch(() => setAutoPermitted(false));
  };

  const update = (patch: Partial<OnboardingChoices>) => {
    const next = { ...choices, ...patch };
    setChoices(next);
    writeChoices(next);
  };

  const all = runtimes ?? [];
  const installed = all.filter(isInstalled).sort(byUsefulness);
  const missing = all.filter((detection) => !isInstalled(detection));
  const choosable = defaultChoiceAgents(runtimes, choices.defaultAgentId);
  const autoAgentNames = autoAgents
    .map(
      (id) =>
        all.find((detection) => detection.runtimeId === id)?.displayName ?? id,
    )
    .join(", ");

  const rowProps = {
    busy,
    onConfigure,
    onReset,
    onOpenDocumentation,
  };

  return (
    <div className="agents">
      {/* Default Agent Section */}
      <section className="agents__block">
        <div className="agents__block-head">
          <div>
            <h2 className="agents__heading">Default Coding Agent</h2>
            <p className="agents__note">
              Select which CLI runtime FlagForge AI suggests first when spawning new panes and missions.
            </p>
          </div>
        </div>

        <div className="agents__grid" role="radiogroup" aria-label="Default agent">
          <button
            type="button"
            role="radio"
            aria-checked={choices.defaultAgentId === null}
            className="agents__card"
            data-selected={choices.defaultAgentId === null}
            onClick={() => update({ defaultAgentId: null })}
          >
            <div className="agents__card-top">
              <span className="agents__card-icon agents__card-icon--auto">
                <TerminalIcon size={16} />
              </span>
              <span className="agents__card-name">Auto Select</span>
              {choices.defaultAgentId === null ? (
                <span className="agents__card-check">
                  <CheckIcon size={12} />
                </span>
              ) : null}
            </div>
            <p className="agents__card-desc">
              Picks the highest-capability runtime detected on this machine.
            </p>
          </button>

          {choosable.map((detection) => {
            const selected = choices.defaultAgentId === detection.runtimeId;
            const isInst = isInstalled(detection);
            return (
              <button
                key={detection.runtimeId}
                type="button"
                role="radio"
                aria-checked={selected}
                className="agents__card"
                data-selected={selected}
                data-installed={isInst}
                onClick={() => update({ defaultAgentId: detection.runtimeId })}
              >
                <div className="agents__card-top">
                  <span className="agents__card-icon">
                    <AgentIcon iconKey={detection.iconKey} size={16} colored />
                  </span>
                  <span className="agents__card-name">{detection.displayName}</span>
                  {selected ? (
                    <span className="agents__card-check">
                      <CheckIcon size={12} />
                    </span>
                  ) : null}
                </div>
                <p className="agents__card-desc">
                  {isInst ? "Detected & ready" : "Not found on PATH"}
                </p>
              </button>
            );
          })}
        </div>
      </section>

      {/* Permissions Section */}
      <section className="agents__block">
        <div className="agents__block-head">
          <div>
            <h2 className="agents__heading">Execution Permissions</h2>
            <p className="agents__note">
              Controls whether CLI commands run automatically or prompt for confirmation on tool invocations.
            </p>
          </div>
          <div className="segmented">
            <button
              type="button"
              className="segmented__option"
              aria-pressed={autoPermitted}
              onClick={() => chooseAuto(true)}
            >
              Auto mode
            </button>
            <button
              type="button"
              className="segmented__option"
              aria-pressed={!autoPermitted}
              onClick={() => chooseAuto(false)}
            >
              Ask every action
            </button>
          </div>
        </div>

        <div className="agents__perm-info">
          <div className="agents__perm-icon" aria-hidden="true">
            <ShieldIcon size={16} />
          </div>
          <div className="agents__perm-text">
            <p className="agents__perm-title">
              {autoPermitted ? "Auto Mode Active" : "Interactive Confirmation Active"}
            </p>
            <p className="agents__perm-desc">
              {autoPermitted
                ? autoAgents.length > 0
                  ? `New sessions launch fully autonomous with no permission prompts (${autoAgentNames}).`
                  : "Sessions launch using documented CLI defaults."
                : "Prompts you to approve shell commands and edits individually in the terminal pane."}
            </p>
          </div>
        </div>
      </section>

      {/* Gateways Section */}
      {gateways && gateways.length > 0 ? (
        <section className="agents__block">
          <div className="agents__block-head">
            <div>
              <h2 className="agents__heading">Third-party Gateway Mappings</h2>
              <p className="agents__note">
                Connect your CLIs through custom endpoint gateways (AgentRouter, LiteLLM) using unified credentials.
              </p>
            </div>
          </div>
          <div className="gateway-list">
            {gateways.map((gateway) => (
              <GatewayCard
                key={gateway.agentId}
                gateway={gateway}
                busy={gatewayBusy}
                error={gatewayError}
                onSave={saveGateway}
                onRemove={removeGateway}
              />
            ))}
          </div>
        </section>
      ) : null}

      {/* Installed Agents Section */}
      <section className="agents__block">
        <div className="agents__block-head">
          <div>
            <h2 className="agents__heading">
              Installed Agent CLIs
              <span className="agents__count">
                {runtimes === null ? "checking" : `${installed.length} detected`}
              </span>
            </h2>
            <p className="agents__note">
              CLIs discovered on your system PATH. FlagForge AI launches them directly with isolated project context.
            </p>
          </div>
          <Button
            variant="ghost"
            compact
            icon={<RefreshIcon size={14} />}
            disabled={loading}
            onClick={onRefresh}
          >
            {loading ? "Checking…" : "Refresh"}
          </Button>
        </div>

        {error !== null ? (
          <p className="alert" role="alert">
            {error}
          </p>
        ) : null}

        {runtimes === null ? (
          <p className="muted">
            {loading
              ? "Scanning PATH for agent executables…"
              : "Runtime detection has not run yet."}
          </p>
        ) : installed.length === 0 ? (
          <div className="agents__empty">
            <p className="agents__empty-title">No coding agents found on PATH</p>
            <p className="agents__empty-sub">
              Install a supported CLI (such as Claude Code, OpenCode, Codex, or Gemini CLI) and click Refresh.
            </p>
          </div>
        ) : (
          <div className="agents__list">
            {installed.map((detection) => (
              <AgentRow
                key={detection.runtimeId}
                detection={detection}
                isDefault={choices.defaultAgentId === detection.runtimeId}
                onSetDefault={
                  isShell(detection)
                    ? undefined
                    : () => update({ defaultAgentId: detection.runtimeId })
                }
                {...rowProps}
              />
            ))}
          </div>
        )}
      </section>

      {/* Missing / Available Section */}
      {missing.length > 0 ? (
        <section className="agents__block">
          <div className="agents__block-head">
            <div>
              <h2 className="agents__heading">
                Available to Install
                <span className="agents__count">{missing.length} available</span>
              </h2>
              <p className="agents__note">
                Supported agents not currently found on this machine. Click any row for documentation or to configure a custom path.
              </p>
            </div>
          </div>
          <div className="agents__list">
            {missing.map((detection) => (
              <AgentRow
                key={detection.runtimeId}
                detection={detection}
                {...rowProps}
              />
            ))}
          </div>
        </section>
      ) : null}
    </div>
  );
}
