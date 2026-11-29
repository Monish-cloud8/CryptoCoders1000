import { useCallback, useEffect, useState } from "react";
import type { ReactNode } from "react";
import { AgentIcon } from "../AgentIcon";
import { Button } from "../Button";
import { CheckIcon, ExternalIcon, PlusIcon, TrashIcon } from "../Icons";
import {
activateProviderAccount,
addProviderAccount,
cancelProviderAccountLogin,
errorMessage,
loginProviderAccount,
openDocumentation,
  providerAccounts,
  removeProviderAccount,
  useSystemDefaultAccount,
} from "../../lib/api";
import type {
ProviderAccountsView,
RuntimeDetection,
} from "../../types";
import { addedProviderAccount } from "../../workspace/providerAccounts";

export function ProviderAccounts({
  runtimes,
}: {
  runtimes: RuntimeDetection[] | null;
}) {
  const [view, setView] = useState<ProviderAccountsView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState<string | null>(null);
  const [label, setLabel] = useState("");
  const [signingIn, setSigningIn] = useState<string | null>(null);
  const [fresh, setFresh] = useState<string | null>(null);

  useEffect(() => {
    providerAccounts()
      .then(setView)
      .catch((cause: unknown) => setError(errorMessage(cause)));
  }, []);

  const run = useCallback((action: Promise<ProviderAccountsView>) => {
    setBusy(true);
    setError(null);
    action
      .then(setView)
      .catch((cause: unknown) => setError(errorMessage(cause)))
      .finally(() => setBusy(false));
  }, []);

  if (view === null) {
    return (
      <div className="pacct__loading">
        <p className="muted">{error ?? "Loading provider account profiles…"}</p>
      </div>
    );
  }

  const switchable = new Set(view.switchable);

  const signIn = async (accountId: string) => {
    setSigningIn(accountId);
    setFresh(null);
    setError(null);
    try {
      const next = await loginProviderAccount(accountId);
      setView(next);
      setFresh(accountId);
    } catch (cause: unknown) {
      const message = errorMessage(cause);
      if (message !== "Sign-in was cancelled.") setError(message);
    } finally {
      setSigningIn((current) => (current === accountId ? null : current));
    }
  };

  const createAccount = async (runtime: RuntimeDetection) => {
    setBusy(true);
    setError(null);
    try {
      const previous = view.accounts.map((account) => account.id);
      const next = await addProviderAccount(runtime.runtimeId, label.trim());
      const created = addedProviderAccount(
        previous,
        next.accounts,
        runtime.runtimeId,
      );
      setView(next);
      setAdding(null);
      setLabel("");
      if (created) void signIn(created.id);
    } catch (cause: unknown) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="paccts">
      {error !== null ? (
        <p className="alert alert--error" role="alert">
          {error}
        </p>
      ) : null}

      {(runtimes ?? []).length === 0 ? (
        <div className="pacct__empty pacct__empty--panel">
          <p className="pacct__empty-title">No agent CLIs detected</p>
          <p className="pacct__empty-sub">
            Install an agent CLI on this machine, then refresh runtime detection in the Agents tab.
          </p>
        </div>
      ) : null}

      {(runtimes ?? []).map((runtime) => {
        const accounts = view.accounts.filter(
          (entry) => entry.agentId === runtime.runtimeId,
        );
        const canSwitch = switchable.has(runtime.runtimeId);
        const systemDefault = accounts.every((entry) => !entry.active);

        return (
          <section className="pacct" key={runtime.runtimeId}>
            <header className="pacct__top">
              <span className="pacct__tile" aria-hidden="true">
                <AgentIcon iconKey={runtime.iconKey} size={18} colored />
              </span>
              <div className="pacct__id">
                <div className="pacct__name-row">
                  <h3 className="pacct__name">{runtime.displayName}</h3>
                  <span className="pacct__type-badge">
                    {canSwitch ? "Multi-Account Supported" : "Single Account"}
                  </span>
                </div>
                <p className="pacct__sub">
                  {canSwitch
                    ? "Manage multiple independent login profiles isolated per project pane."
                    : "CLI utilizes a single global system authentication path."}
                </p>
              </div>
              {runtime.documentationUrl ? (
                <button
                  type="button"
                  className="pacct__docs"
                  title={`${runtime.displayName} Website ↗`}
                  aria-label={`${runtime.displayName} website`}
                  onClick={() => void openDocumentation(runtime.documentationUrl)}
                >
                  <ExternalIcon size={14} />
                </button>
              ) : null}
            </header>

            {canSwitch ? (
              <div className="pacct__content">
                <div className="pacct__head">
                  <p className="pacct__hint">
                    Each profile stores a separate CLI sign-in on this device. Adding one starts {runtime.displayName}&apos;s official browser login. Switching affects new sessions; sessions already running keep their current account.
                  </p>
                  <button
                    type="button"
                    className="pacct__add"
                    disabled={busy || signingIn !== null}
                    onClick={() => {
                      setAdding(
                        adding === runtime.runtimeId ? null : runtime.runtimeId,
                      );
                      setLabel("");
                      setFresh(null);
                    }}
                  >
                    <PlusIcon size={13} />
                    <span>Add Profile</span>
                  </button>
                </div>

                {adding === runtime.runtimeId ? (
                  <form
                    className="pacct__new"
                    onSubmit={(event) => {
                      event.preventDefault();
                      if (label.trim() === "") return;
                      void createAccount(runtime);
                    }}
                  >
                    <input
                      className="task__input pacct__input"
                      value={label}
                      autoFocus
                      placeholder="Account name (e.g. Work, Personal, Client A)"
                      aria-label={`New ${runtime.displayName} account name`}
                      onChange={(event) => setLabel(event.target.value)}
                    />
                    <div className="pacct__new-actions">
                      <Button
                        compact
                        type="submit"
                        disabled={busy || label.trim() === ""}
                      >
                        Add &amp; Sign In
                      </Button>
                      <Button
                        variant="ghost"
                        compact
                        type="button"
                        onClick={() => setAdding(null)}
                      >
                        Cancel
                      </Button>
                    </div>
                  </form>
                ) : null}

                {fresh !== null && accounts.some((account) => account.id === fresh) ? (
                  <div className="pacct__fresh" role="status">
                    <p>
                      <strong>{accounts.find((account) => account.id === fresh)?.label}</strong> is signed in and ready. Activate it when you want new {runtime.displayName} sessions to use that account.
                    </p>
                  </div>
                ) : null}

                <div className="pacct__list">
                  <AccountRow
                    icon={<AgentIcon iconKey={runtime.iconKey} size={15} colored />}
                    name="System Default"
                    detail={`Default ${runtime.displayName} global system sign-in.`}
                    active={systemDefault}
                    busy={busy || signingIn !== null}
                    onActivate={
                      systemDefault
                        ? null
                        : () => run(useSystemDefaultAccount(runtime.runtimeId))
                    }
                    onRemove={null}
                  />

                  {accounts.map((account) => (
                    <AccountRow
                      key={account.id}
                      icon={<AgentIcon iconKey={runtime.iconKey} size={15} colored />}
                      name={account.label}
                      detail={
                        signingIn === account.id
                          ? "Waiting for the provider sign-in to finish in your browser…"
                          : "Dedicated isolated configuration profile."
                      }
                      active={account.active}
                      busy={busy || signingIn !== null}
                      signingIn={signingIn === account.id}
                      onSignIn={() => void signIn(account.id)}
                      onCancelSignIn={() => {
                        void cancelProviderAccountLogin(account.id).catch(
                          (cause: unknown) => setError(errorMessage(cause)),
                        );
                      }}
                      onActivate={
                        account.active
                          ? null
                          : () => run(activateProviderAccount(account.id))
                      }
                      onRemove={() => run(removeProviderAccount(account.id))}
                    />
                  ))}
                </div>
              </div>
            ) : (
              <div className="pacct__unsupported">
                <p className="pacct__unsupported-text">
                  {runtime.displayName} stores credentials at a fixed vendor location. FlagForge AI transparently utilizes your active system authentication.
                </p>
              </div>
            )}
          </section>
        );
      })}
    </div>
  );
}

function AccountRow({
  icon,
  name,
  detail,
  active,
  busy,
  signingIn = false,
  onSignIn = null,
  onCancelSignIn = null,
  onActivate,
  onRemove,
}: {
  icon: ReactNode;
  name: string;
  detail: string;
  active: boolean;
  busy: boolean;
  signingIn?: boolean;
  onSignIn?: (() => void) | null;
  onCancelSignIn?: (() => void) | null;
  onActivate: (() => void) | null;
  onRemove: (() => void) | null;
}) {
  return (
    <div className="pacct__row" data-active={active}>
      <span className="pacct__row-icon" aria-hidden="true">
        {icon}
      </span>
      <div className="pacct__row-text">
        <div className="pacct__row-name-row">
          <span className="pacct__row-name">{name}</span>
          {active ? (
            <span className="pacct__badge">
              <CheckIcon size={11} />
              <span>Active</span>
            </span>
          ) : null}
        </div>
        <p className="pacct__row-detail" aria-live="polite">
          {detail}
        </p>
      </div>
      <div className="pacct__row-actions">
        {signingIn && onCancelSignIn !== null ? (
          <Button
            variant="ghost"
            compact
            className="pacct__use"
            onClick={onCancelSignIn}
          >
            Cancel sign-in
          </Button>
        ) : onSignIn !== null ? (
          <Button
            variant="ghost"
            compact
            className="pacct__use"
            disabled={busy || signingIn}
            onClick={onSignIn}
          >
            Sign in
          </Button>
        ) : null}
        {onActivate !== null ? (
          <Button
            variant="ghost"
            compact
            className="pacct__use"
            disabled={busy || signingIn}
            onClick={onActivate}
          >
            Activate
          </Button>
        ) : null}
        {onRemove !== null ? (
          <button
            type="button"
            className="pacct__remove"
            disabled={busy || signingIn}
            title={`Remove ${name}`}
            aria-label={`Remove ${name}`}
            onClick={onRemove}
          >
            <TrashIcon size={14} />
          </button>
        ) : null}
      </div>
    </div>
  );
}
