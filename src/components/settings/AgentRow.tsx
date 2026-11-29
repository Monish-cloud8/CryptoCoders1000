import { useEffect, useState } from "react";
import { AgentIcon } from "../AgentIcon";
import { Badge } from "../Badge";
import { Button } from "../Button";
import { CheckIcon, ChevronIcon, ExternalIcon, TerminalIcon } from "../Icons";
import { AUTHENTICATION_LABELS } from "../../workspace/runtimes";
import {
  AGENT_STATE_LABELS,
  AGENT_STATE_TONES,
  agentState,
  claimedCapabilities,
  draftFrom,
  draftObjection,
  launchCommand,
  overrideFrom,
  remediation,
  type AgentDraft,
} from "../../workspace/agents";
import {
  AUTHENTICATION_METHOD_LABELS,
  CAPABILITY_HINTS,
  CAPABILITY_LABELS,
  type AgentOverride,
  type RuntimeCapability,
  type RuntimeDetection,
} from "../../types";

function stateTone(
  detection: RuntimeDetection,
): "neutral" | "accent" | "warning" {
  const tone = AGENT_STATE_TONES[agentState(detection)];
  if (tone === "good") return "accent";
  if (tone === "warn") return "warning";
  return "neutral";
}

type AgentRowProps = {
  detection: RuntimeDetection;
  onOpenDocumentation: (url: string) => void;
  onConfigure: (configuration: AgentOverride) => Promise<void>;
  onReset: (agentId: string) => Promise<void>;
  busy: boolean;
  onSetDefault?: () => void;
  isDefault?: boolean;
};

export function AgentRow({
  detection,
  onOpenDocumentation,
  onConfigure,
  onReset,
  busy,
  onSetDefault,
  isDefault = false,
}: AgentRowProps) {
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState<AgentDraft>(() => draftFrom(detection));
  const [failure, setFailure] = useState<string | null>(null);

  useEffect(() => {
    setDraft(draftFrom(detection));
  }, [detection]);

  const state = agentState(detection);
  const capabilities = claimedCapabilities(detection);
  const command = launchCommand(detection);
  const advice = remediation(detection);
  const objection = draftObjection(detection, draft);
  const isCustom = detection.kind === "custom";
  const field = (key: keyof AgentDraft) => (value: string) =>
    setDraft((current) => ({ ...current, [key]: value }));

  const save = () => {
    setFailure(null);
    onConfigure(overrideFrom(detection.runtimeId, draft))
      .then(() => setEditing(false))
      .catch((cause: unknown) =>
        setFailure(cause instanceof Error ? cause.message : String(cause)),
      );
  };

  return (
    <div className="arow" data-open={open}>
      <div className="arow__head">
        <button
          type="button"
          className="arow__summary"
          aria-expanded={open}
          onClick={() => setOpen((current) => !current)}
        >
          <span className="arow__icon" aria-hidden="true">
            <AgentIcon iconKey={detection.iconKey} size={18} colored />
          </span>
          <span className="arow__text">
            <span className="arow__name-row">
              <span className="arow__name">{detection.displayName}</span>
              {detection.version ? (
                <span className="arow__version">v{detection.version}</span>
              ) : null}
            </span>
            <span className="arow__cmd">{command ?? "No command found"}</span>
          </span>
        </button>

        <div className="arow__badges">
          <Badge tone={stateTone(detection)}>{AGENT_STATE_LABELS[state]}</Badge>

          {onSetDefault !== undefined ? (
            isDefault ? (
              <span className="arow__default-badge" title="Default coding agent">
                <CheckIcon size={12} />
                <span>Default</span>
              </span>
            ) : (
              <Button
                variant="ghost"
                compact
                className="arow__default-btn"
                onClick={onSetDefault}
              >
                Set default
              </Button>
            )
          ) : null}
        </div>

        <div className="arow__actions">
          {detection.documentationUrl ? (
            <button
              type="button"
              className="arow__act"
              aria-label={`${detection.displayName} documentation`}
              title="Documentation ↗"
              onClick={() => onOpenDocumentation(detection.documentationUrl)}
            >
              <ExternalIcon size={14} />
            </button>
          ) : null}
          <button
            type="button"
            className="arow__act arow__act--chevron"
            aria-expanded={open}
            aria-label={`Details for ${detection.displayName}`}
            onClick={() => setOpen((current) => !current)}
          >
            <ChevronIcon size={14} open={open} />
          </button>
        </div>
      </div>

      {open ? (
        <div className="arow__body">
          <div className="arow__facts-grid">
            <div className="arow__fact-item">
              <span className="arow__fact-label">Version</span>
              <span className="arow__fact-value">{detection.version ?? "Not reported"}</span>
            </div>
            <div className="arow__fact-item">
              <span className="arow__fact-label">Authentication</span>
              <span className="arow__fact-value">
                {AUTHENTICATION_METHOD_LABELS[detection.authenticationMethod]}
                {detection.authenticationMethodSummary
                  ? ` · ${detection.authenticationMethodSummary}`
                  : detection.authenticationStatus === "unsupported"
                    ? ""
                    : ` · ${AUTHENTICATION_LABELS[detection.authenticationStatus]}`}
              </span>
            </div>
            <div className="arow__fact-item">
              <span className="arow__fact-label">Checked</span>
              <span className="arow__fact-value">
                {new Date(Number(detection.checkedAt)).toLocaleTimeString()}
              </span>
            </div>
            {detection.forwardedEnvironmentNames.length > 0 ? (
              <div className="arow__fact-item arow__fact-item--full">
                <span className="arow__fact-label">Variables Forwarded</span>
                <span className="arow__fact-value">
                  <code className="arow__env-code">
                    {detection.forwardedEnvironmentNames.join(", ")}
                  </code>
                </span>
              </div>
            ) : null}
          </div>

          <div className="arow__section">
            <p className="arow__section-title">Supported Capabilities</p>
            {capabilities.length === 0 ? (
              <p className="arow__hint">
                FlagForge AI could not confirm specific capabilities for this CLI.
              </p>
            ) : (
              <div className="arow__capabilities">
                {(Object.keys(CAPABILITY_LABELS) as Array<keyof RuntimeCapability>)
                  .filter((name) => detection.capabilities[name])
                  .map((name) => (
                    <span
                      key={name}
                      className="arow__cap-pill"
                      title={CAPABILITY_HINTS[name]}
                    >
                      {CAPABILITY_LABELS[name]}
                    </span>
                  ))}
              </div>
            )}
          </div>

          {detection.note !== null ? (
            <p className="arow__note">{detection.note}</p>
          ) : null}

          {detection.warnings.length > 0 ? (
            <div className="arow__warnings">
              {detection.warnings.map((warning) => (
                <p key={warning} className="arow__warning-line">
                  {warning}
                </p>
              ))}
            </div>
          ) : null}

          {advice !== null ? (
            <div className="arow__advice">
              <p className="arow__advice-text">{advice}</p>
              {state === "authenticationRequired" &&
              detection.loginCommand !== "" ? (
                <div className="arow__command-box">
                  <TerminalIcon size={14} />
                  <code>{detection.loginCommand}</code>
                </div>
              ) : null}
            </div>
          ) : null}

          {editing ? (
            <div className="agentedit">
              <div className="agentedit__fields">
                <label className="agentedit__field">
                  <span className="agentedit__label">Executable Path</span>
                  <input
                    type="text"
                    className="task__input agentedit__input"
                    spellCheck={false}
                    placeholder={
                      detection.executablePath ?? "/usr/local/bin/your-agent"
                    }
                    value={draft.executablePath}
                    onChange={(event) =>
                      field("executablePath")(event.currentTarget.value)
                    }
                  />
                  <span className="agentedit__hint">
                    Absolute path to binary. Leave empty to auto-resolve from PATH.
                  </span>
                </label>

                <label className="agentedit__field">
                  <span className="agentedit__label">Launch Arguments</span>
                  <textarea
                    className="task__input agentedit__area"
                    spellCheck={false}
                    rows={2}
                    placeholder="--one-argument&#10;--another-arg"
                    value={draft.argumentsText}
                    onChange={(event) =>
                      field("argumentsText")(event.currentTarget.value)
                    }
                  />
                  <span className="agentedit__hint">
                    One argument per line, appended to the launch command.
                  </span>
                </label>

                {isCustom ? (
                  <>
                    <label className="agentedit__field">
                      <span className="agentedit__label">Display Name</span>
                      <input
                        type="text"
                        className="task__input agentedit__input"
                        placeholder="Custom CLI"
                        value={draft.displayName}
                        onChange={(event) =>
                          field("displayName")(event.currentTarget.value)
                        }
                      />
                    </label>

                    <label className="agentedit__field">
                      <span className="agentedit__label">Icon Symbol</span>
                      <select
                        className="task__input agentedit__input"
                        value={draft.iconKey}
                        onChange={(event) =>
                          field("iconKey")(event.currentTarget.value)
                        }
                      >
                        {["custom", "terminal", "opencode", "droid", "grok"].map(
                          (key) => (
                            <option key={key} value={key}>
                              {key}
                            </option>
                          ),
                        )}
                      </select>
                    </label>

                    <label className="agentedit__field">
                      <span className="agentedit__label">Forwarded Environment Variables</span>
                      <textarea
                        className="task__input agentedit__area"
                        spellCheck={false}
                        rows={2}
                        placeholder="API_KEY, CUSTOM_HOST"
                        value={draft.environmentText}
                        onChange={(event) =>
                          field("environmentText")(event.currentTarget.value)
                        }
                      />
                      <span className="agentedit__hint">
                        Variable names only. Values are inherited from your current shell environment at launch.
                      </span>
                    </label>

                    <label className="agentedit__field">
                      <span className="agentedit__label">Working Directory</span>
                      <input
                        type="text"
                        className="task__input agentedit__input"
                        spellCheck={false}
                        placeholder="Project root"
                        value={draft.workingDirectory}
                        onChange={(event) =>
                          field("workingDirectory")(event.currentTarget.value)
                        }
                      />
                    </label>
                  </>
                ) : null}
              </div>

              {objection !== null ? (
                <p className="agentedit__objection" role="status">
                  {objection}
                </p>
              ) : null}
              {failure !== null ? (
                <p className="alert alert--error" role="alert">
                  {failure}
                </p>
              ) : null}

              <div className="agentedit__actions">
                <Button
                  compact
                  disabled={busy || objection !== null}
                  loading={busy}
                  onClick={save}
                >
                  Save Configuration
                </Button>
                <Button
                  variant="ghost"
                  compact
                  disabled={busy}
                  onClick={() => {
                    setDraft(draftFrom(detection));
                    setFailure(null);
                    setEditing(false);
                  }}
                >
                  Cancel
                </Button>
                {detection.configured ? (
                  <Button
                    variant="ghost"
                    compact
                    disabled={busy}
                    onClick={() => {
                      setFailure(null);
                      onReset(detection.runtimeId)
                        .then(() => setEditing(false))
                        .catch((cause: unknown) =>
                          setFailure(
                            cause instanceof Error
                              ? cause.message
                              : String(cause),
                          ),
                        );
                    }}
                  >
                    Reset Defaults
                  </Button>
                ) : null}
              </div>
            </div>
          ) : (
            <div className="arow__footer-actions">
              <Button
                variant="secondary"
                compact
                onClick={() => setEditing(true)}
              >
                {detection.configured ? "Edit Command" : "Configure Command"}
              </Button>
              {detection.documentationUrl ? (
                <Button
                  variant="ghost"
                  compact
                  icon={<ExternalIcon size={14} />}
                  onClick={() => onOpenDocumentation(detection.documentationUrl)}
                >
                  Docs
                </Button>
              ) : null}
            </div>
          )}
        </div>
      ) : null}
    </div>
  );
}
