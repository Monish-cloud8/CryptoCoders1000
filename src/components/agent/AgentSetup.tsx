import { useEffect, useState } from "react";
import { AgentIcon } from "../AgentIcon";
import { AgentAvatar } from "../AgentAvatar";
import { AGENT_PERSONAS, agentPersona, type AgentPersonaId } from "../../workspace/agentPersonas";
import { BotIcon, CheckIcon, CloseIcon } from "../Icons";
import { STRUCTURED_RUNTIME } from "../workspace/ChatPane";
import { agentProvider, launchable } from "../../workspace/agents";
import type { RuntimeDetection } from "../../types";

export type AgentSetupDraft = {
  name: string;
  personaId?: AgentPersonaId;
  providerId: string;
  modelId: string;
  effort: string;
  brief: string;
};

type AgentSetupProps = {
  runtimes: RuntimeDetection[] | null;
  onCancel: () => void;
  onCreate: (draft: AgentSetupDraft) => void;
};

interface EngineItem {
  id: string;
  name: string;
  vendor: string;
  iconKey: string;
  runtimeId: string;
}

const ENGINE_LINEUP: ReadonlyArray<EngineItem> = [
  { id: "claude", name: "Claude Code", vendor: "Anthropic", iconKey: "claude", runtimeId: "claude-code" },
  { id: "codex", name: "Codex", vendor: "OpenAI", iconKey: "codex", runtimeId: "codex-cli" },
  { id: "cursor", name: "Cursor Agent", vendor: "Cursor", iconKey: "cursor", runtimeId: "cursor-cli" },
  { id: "gemini", name: "Gemini CLI", vendor: "Google", iconKey: "gemini", runtimeId: "gemini-cli" },
  { id: "droid", name: "Droid", vendor: "Factory", iconKey: "droid", runtimeId: "factory-droid" },
  { id: "opencode", name: "OpenCode", vendor: "OpenCode", iconKey: "opencode", runtimeId: "opencode" },
  { id: "deepseek", name: "DeepSeek Harness", vendor: "DeepSeek", iconKey: "deepseek", runtimeId: "deepseek" },
  { id: "grok", name: "Grok Build", vendor: "xAI", iconKey: "grok", runtimeId: "grok-build" },
  { id: "antigravity", name: "Antigravity", vendor: "Google", iconKey: "antigravity", runtimeId: "antigravity" },
  { id: "copilot", name: "GitHub Copilot", vendor: "GitHub", iconKey: "copilot", runtimeId: "copilot-cli" },
  { id: "amp", name: "Amp", vendor: "Ampcode", iconKey: "amp", runtimeId: "amp" },
  { id: "aider", name: "Aider", vendor: "Aider", iconKey: "aider", runtimeId: "aider" },
];

/**
 * The agent setup: single agent creation with BridgeMind aesthetics.
 */
export function AgentSetup({ runtimes, onCancel, onCreate }: AgentSetupProps) {
  const [showIssues, setShowIssues] = useState(false);
  const [draft, setDraft] = useState<AgentSetupDraft>(() => ({
    name: "",
    providerId: preferredProvider(runtimes),
    modelId: "",
    effort: "",
    brief: "",
  }));

  useEffect(() => {
    setDraft((current) =>
      current.providerId.length === 0
        ? { ...current, providerId: preferredProvider(runtimes) }
        : current,
    );
  }, [runtimes]);

  const detectedList = runtimes ?? [];

  const selectedPersona = agentPersona(draft.personaId);
  const nameReady = draft.name.trim().length > 0;
  const providerReady = draft.providerId.length > 0;
  const canLeaveIdentity = nameReady && providerReady && selectedPersona !== undefined;

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") onCancel();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onCancel]);

  const issue =
    !nameReady
      ? "Give the agent a name."
      : !providerReady
        ? "Choose the CLI this agent talks through."
        : null;

  return (
    <section className="wiz wiz--squad" aria-labelledby="agent-setup-title">
      <header className="wiz__top sqwiz__header">
        <div className="sqwiz__identity">
          <div className="sqwiz__title-wrap">
            <h1 className="sqwiz__title" id="agent-setup-title">
              New Agent
            </h1>
            <p className="sqwiz__subtitle">
              Pick a face and a personality, then choose the engine that powers your agent.
            </p>
          </div>
        </div>

        <button
          type="button"
          className="wiz__close"
          aria-label="Cancel agent setup"
          onClick={onCancel}
        >
          <CloseIcon size={14} />
        </button>
      </header>

      <div className="wiz__scroll">
        <div className="wiz__body sqwiz__body">
          <>
              <section className="wstep sqsection" aria-labelledby="agent-persona-title">
                <div className="wstep__head">
                  <h2 className="wstep__title sqsection__title" id="agent-persona-title">Which one do you want to use?</h2>
                </div>
                <div className="agent-personas" role="group" aria-label="Choose your agent">
                  {AGENT_PERSONAS.map((persona) => (
                    <button
                      key={persona.id}
                      type="button"
                      className="agent-personas__choice"
                      aria-pressed={draft.personaId === persona.id}
                      onClick={() => setDraft((current) => {
                        const previous = agentPersona(current.personaId);
                        return {
                          ...current,
                          personaId: persona.id,
                          name: !current.name.trim() || current.name === previous?.name ? persona.name : current.name,
                          brief: persona.brief,
                        };
                      })}
                    >
                      <AgentAvatar personaId={persona.id} size={58} />
                      <span>{persona.name}</span>
                    </button>
                  ))}
                </div>
                <div className="agent-personas__description" aria-live="polite" aria-atomic="true">
                  {selectedPersona ? <><strong>{selectedPersona.name}</strong><p>{selectedPersona.description}</p></> : <p>Choose a character to meet your agent. You can give them your own name below.</p>}
                </div>
              </section>

              {/* Name */}
              <section className="wstep sqsection" aria-labelledby="agent-setup-name">
                <div className="wstep__head">
                  <h2 className="wstep__title sqsection__title" id="agent-setup-name">
                    Name
                  </h2>
                </div>
                <div className="sqname-input-wrap">
                  <span className="sqname-input-icon" aria-hidden="true">
                    <BotIcon size={16} />
                  </span>
                  <input
                    className="wfield__input sqname-input"
                    type="text"
                    value={draft.name}
                    maxLength={60}
                    placeholder="Your agent’s name"
                    aria-labelledby="agent-setup-name"
                    onChange={(event) =>
                      setDraft((current) => ({
                        ...current,
                        name: event.target.value,
                      }))
                    }
                  />
                </div>
              </section>

              {/* Powered By Engine Grid */}
              <section className="wstep sqsection" aria-labelledby="agent-setup-provider">
                <div className="wstep__head">
                  <h2 className="wstep__title sqsection__title" id="agent-setup-provider">
                    Powered by
                  </h2>
                </div>

                <div className="sqengine-grid" role="radiogroup" aria-label="Powered by engine">
                  {ENGINE_LINEUP.map((engine) => {
                    const detected = detectedList.find(
                      (r) =>
                        r.runtimeId === engine.runtimeId ||
                        r.iconKey === engine.iconKey ||
                        r.displayName.toLowerCase().includes(engine.id),
                    );

                    const isLaunch = detected ? launchable(detected) : false;
                    const needsAuth = detected?.readiness === "authenticationRequired";
                    const isInstalled = detected?.installationStatus === "installed";
                    const isSelected = draft.providerId === (detected?.runtimeId ?? engine.runtimeId);

                    let statusSubtitle = engine.vendor;
                    if (detected) {
                      if (isLaunch) {
                        statusSubtitle = engine.vendor === "Not installed" ? "Ready" : engine.vendor;
                      } else if (needsAuth) {
                        statusSubtitle = "Sign-in required";
                      } else if (!isInstalled) {
                        statusSubtitle = "Not installed";
                      }
                    }

                    const targetRuntimeId = detected?.runtimeId ?? engine.runtimeId;

                    return (
                      <button
                        key={engine.id}
                        type="button"
                        className="sqengine-card"
                        role="radio"
                        aria-checked={isSelected}
                        data-active={isSelected}
                        data-disabled={!isLaunch && detected !== undefined}
                        onClick={() => {
                          setDraft((current) => ({
                            ...current,
                            providerId: targetRuntimeId,
                          }));
                        }}
                      >
                        <span className="sqengine-card__mark" aria-hidden="true">
                          <AgentIcon iconKey={engine.iconKey} size={18} colored />
                        </span>
                        <span className="sqengine-card__body">
                          <span className="sqengine-card__name">{engine.name}</span>
                          <span className="sqengine-card__vendor">{statusSubtitle}</span>
                        </span>
                        {isSelected ? (
                          <span className="sqengine-card__check" aria-hidden="true">
                            <CheckIcon size={12} />
                          </span>
                        ) : null}
                      </button>
                    );
                  })}
                </div>

                <p className="wfield__hint sqsection__hint">
                  The engine that does the work. It decides how well tasks get executed, not what this agent is for.
                </p>
              </section>

          </>
        </div>
      </div>

      <footer className="wiz__foot sqwiz__foot">
        <div className="sqwiz__foot-note" aria-live="polite">
          {showIssues && issue !== null ? (
            <span className="wiz__issue">{issue}</span>
          ) : (
            <span className="sqwiz__foot-hint">
              Pick the model and effort for each message from the chat composer.
            </span>
          )}
        </div>

        <div className="sqwiz__foot-actions">
          <button type="button" className="wiz__back sqwiz__cancel-btn" onClick={onCancel}>
            Cancel
          </button>

          <button
            type="button"
            className="wiz__next sqwiz__launch-btn"
            disabled={!canLeaveIdentity}
            onClick={() => {
              if (!canLeaveIdentity) {
                setShowIssues(true);
                return;
              }
              setShowIssues(false);
              onCreate({
                name: draft.name.trim(),
                personaId: draft.personaId,
                providerId: draft.providerId,
                modelId: draft.modelId,
                effort: draft.effort,
                brief: draft.brief.trim(),
              });
            }}
          >
            Create agent
          </button>
        </div>
      </footer>
    </section>
  );
}

function eligibleProviders(
  runtimes: RuntimeDetection[] | null,
): RuntimeDetection[] {
  const detected = runtimes ?? [];
  return detected.filter(agentProvider);
}

function preferredProvider(runtimes: RuntimeDetection[] | null): string {
  const providers = eligibleProviders(runtimes);
  const structured = providers.find(
    (entry) => entry.runtimeId === STRUCTURED_RUNTIME,
  );
  if (structured !== undefined && launchable(structured)) return structured.runtimeId;
  return providers.find(launchable)?.runtimeId ?? "";
}
