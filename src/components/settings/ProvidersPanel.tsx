import { useState } from "react";
import { AgentIcon } from "../AgentIcon";
import { Button } from "../Button";
import { CheckIcon, EyeIcon } from "../Icons";
import {
  errorMessage,
  removeProviderCredential,
  saveProviderCredential,
} from "../../lib/api";
import type {
  CredentialStatus,
  ModelCatalog,
  ProviderEntry,
} from "../../types";

function ProviderTile({ providerId }: { providerId: string }) {
  const iconKey =
    providerId === "anthropic"
      ? "claude"
      : providerId === "openai"
        ? "codex"
        : providerId === "google"
          ? "gemini"
          : providerId === "mock"
            ? "terminal"
            : providerId;
  return (
    <span className="prov__tile" aria-hidden="true">
      <AgentIcon iconKey={iconKey} size={20} colored />
    </span>
  );
}

function KeyState({
  provider,
  status,
}: {
  provider: ProviderEntry;
  status: CredentialStatus | undefined;
}) {
  if (!provider.requiresCredentials) {
    return (
      <span className="prov__state prov__state--free">
        No key required
      </span>
    );
  }
  const storeAvailable =
    status?.providerAvailability === "credentialStoreAvailable";
  if (!storeAvailable) {
    return (
      <span className="prov__state prov__state--warn">
        Secure store unavailable
      </span>
    );
  }
  return status?.configured ? (
    <span className="prov__state prov__state--saved">
      <CheckIcon size={11} />
      <span>Key saved</span>
      {status.lastFourCharacters ? (
        <code className="prov__state-key">····{status.lastFourCharacters}</code>
      ) : null}
    </span>
  ) : (
    <span className="prov__state prov__state--missing">
      Not configured
    </span>
  );
}

function ProviderBlock({
  provider,
  status,
  onSave,
  onRemove,
}: {
  provider: ProviderEntry;
  status: CredentialStatus | undefined;
  onSave: (providerId: string, status: CredentialStatus) => void;
  onRemove: (providerId: string, status: CredentialStatus) => void;
}) {
  const [secret, setSecret] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const storeAvailable =
    status?.providerAvailability === "credentialStoreAvailable";
  const canConfigure = provider.requiresCredentials && storeAvailable;
  const configured = status?.configured === true;

  const save = () => {
    setBusy(true);
    setError(null);
    saveProviderCredential(provider.providerId, secret)
      .then((next) => onSave(provider.providerId, next))
      .catch((cause: unknown) => setError(errorMessage(cause)))
      .finally(() => setBusy(false));
  };

  const remove = () => {
    setBusy(true);
    setError(null);
    removeProviderCredential(provider.providerId)
      .then((next) => onRemove(provider.providerId, next))
      .catch((cause: unknown) => setError(errorMessage(cause)))
      .finally(() => setBusy(false));
  };

  return (
    <article className="prov">
      <div className="prov__head">
        <ProviderTile providerId={provider.providerId} />
        <div className="prov__id">
          <div className="prov__title-row">
            <h3 className="prov__name">{provider.displayName}</h3>
            <span
              className={`prov__plan-badge prov__plan-badge--${
                provider.availableForPlanning ? "ready" : "offline"
              }`}
            >
              {provider.availableForPlanning ? "Planning ready" : "Planning offline"}
            </span>
          </div>
          <p className="prov__summary">{provider.summary}</p>
        </div>
        <div className="prov__meta">
          <KeyState provider={provider} status={status} />
        </div>
      </div>

      {canConfigure ? (
        <div className="prov__form">
          <div className="prov__field">
            <span className="prov__field-label">API Key</span>
            <div className="prov__input-wrap">
              <input
                type={showKey ? "text" : "password"}
                className="task__input prov__input"
                value={secret}
                placeholder={
                  configured ? "Enter new API key to replace existing" : "Paste your API key"
                }
                autoComplete="off"
                spellCheck={false}
                aria-label={`${provider.displayName} API key`}
                onChange={(event) => setSecret(event.currentTarget.value)}
              />
              <button
                type="button"
                className="prov__toggle-vis"
                onClick={() => setShowKey(!showKey)}
                aria-label={showKey ? "Hide API key" : "Show API key"}
                title={showKey ? "Hide API key" : "Show API key"}
              >
                <EyeIcon size={14} />
              </button>
            </div>
            <span className="prov__field-hint">
              Stored securely by your operating system. FlagForge AI never writes keys to disk or sends them to third parties.
            </span>
          </div>
          <div className="prov__actions">
            <Button
              compact
              disabled={busy || secret.trim().length === 0}
              loading={busy}
              onClick={() => {
                save();
                setSecret("");
              }}
            >
              {configured ? "Update Key" : "Save Key"}
            </Button>
            {configured ? (
              <Button
                variant="ghost"
                compact
                disabled={busy}
                onClick={remove}
              >
                Remove
              </Button>
            ) : null}
          </div>
        </div>
      ) : provider.requiresCredentials ? (
        <div className="prov__blocked">
          <p>
            Secure credential storage is unavailable on this system. FlagForge AI refuses to store secrets unencrypted.
          </p>
        </div>
      ) : null}

      {status?.errorSummary ? (
        <div className="prov__blocked" role="status">
          <p>{status.errorSummary}</p>
        </div>
      ) : null}
      {error ? (
        <p className="alert alert--error" role="alert">
          {error}
        </p>
      ) : null}
    </article>
  );
}

export function ProvidersPanel({
  catalog,
  statuses,
  onSave,
  onRemove,
}: {
  catalog: ModelCatalog | null;
  statuses: CredentialStatus[];
  onSave: (providerId: string, status: CredentialStatus) => void;
  onRemove: (providerId: string, status: CredentialStatus) => void;
}) {
  if (catalog === null) return null;

  const keyed = catalog.providers.filter(
    (provider) =>
      statuses.find(
        (status) =>
          status.providerId === provider.providerId && status.configured,
      ) !== undefined,
  );

  return (
    <div className="provs">
      <div className="provs__head">
        <div>
          <h2 className="provs__heading">Planning Model Providers</h2>
          <p className="provs__note">
            API credentials utilized for workspace planning, coordinator orchestration, and code review checks.
          </p>
        </div>
        <span className="provs__count-badge">
          {keyed.length} of {catalog.providers.length} configured
        </span>
      </div>

      <div className="provs__list">
        {catalog.providers.map((provider) => (
          <ProviderBlock
            key={provider.providerId}
            provider={provider}
            status={statuses.find(
              (status) => status.providerId === provider.providerId,
            )}
            onSave={onSave}
            onRemove={onRemove}
          />
        ))}
      </div>
    </div>
  );
}
