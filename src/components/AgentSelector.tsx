import { useMemo, useState } from "react";
import { AgentIcon } from "./AgentIcon";
import { Button } from "./Button";
import {
  AGENT_STATE_LABELS,
  AGENT_STATE_TONES,
  READINESS_ANNOUNCEMENTS,
  agentLabel,
  agentState,
  byUsefulness,
  claimedCapabilities,
  launchCommand,
  launchable,
  remediation,
} from "../workspace/agents";
import type { RuntimeDetection } from "../types";

type AgentSelectorProps = {
  agents: RuntimeDetection[] | null;
  selected: string | null;
  onSelect: (runtimeId: string) => void;
  /** Present only where a launch really is possible from this screen. */
  onLaunch?: (runtimeId: string) => void;
  launchLabel?: string;
  /** Names what is stopping a launch, so a disabled button explains itself. */
  disabledReason?: string | null;
  busy?: boolean;
  /** Hide the ones that cannot be started. Off by default: absence is a fact. */
  compact?: boolean;
};

/**
 * Every agent FlagForge AI knows, what state it is in, what it can do, and — when
 * this screen can start one — a button that does.
 *
 * Three rules hold the list together:
 *
 * * Nothing is hidden. An agent that is not installed stays on the list saying
 *   so, because "Cursor is not here" is the answer to a question people ask.
 * * Nothing is overstated. The badge is one of exactly four states, the
 *   capabilities are the ones the manifest claims, and the command shown is
 *   the command that would run.
 * * An agent you can start reads as available, and an agent you cannot reads
 *   as unavailable, before a single word is read: rank first, then colour, then
 *   text. The colour is never the only cue — every row carries a label a
 *   screen reader announces.
 */
export function AgentSelector({
  agents,
  selected,
  onSelect,
  onLaunch,
  launchLabel = "Start session",
  disabledReason = null,
  busy = false,
  compact = false,
}: AgentSelectorProps) {
  const [showAll, setShowAll] = useState(!compact);

  const ordered = useMemo(
    () => [...(agents ?? [])].sort(byUsefulness),
    [agents],
  );
  const usable = ordered.filter(launchable);
  const rest = ordered.filter((entry) => !launchable(entry));
  const shown = showAll ? ordered : usable;

  if (agents === null) {
    return (
      <p className="muted" role="status">
        Checking which coding-agent CLIs are installed…
      </p>
    );
  }

  return (
    <div className="agents">
      <ul className="agents__list" role="radiogroup" aria-label="Coding agent">
        {shown.map((agent) => {
          const state = agentState(agent);
          const startable = launchable(agent);
          const capabilities = claimedCapabilities(agent);
          const command = launchCommand(agent);
          const advice = remediation(agent);
          const isSelected = agent.runtimeId === selected;

          return (
            <li
              key={agent.runtimeId}
              className="agent"
              data-state={state}
              data-selected={isSelected}
            >
              <label className="agent__pick">
                <input
                  type="radio"
                  name="agent"
                  className="agent__radio"
                  value={agent.runtimeId}
                  checked={isSelected}
                  disabled={!startable}
                  onChange={() => onSelect(agent.runtimeId)}
                />
                <span className="agent__mark" data-tone={AGENT_STATE_TONES[state]}>
                  <AgentIcon iconKey={agent.iconKey} size={17} colored />
                </span>

                <span className="agent__head">
                  <span className="agent__name">
                    {agentLabel(agent)}
                    {agent.configured ? (
                      <span className="agent__tag" title="You set this agent's command.">
                        edited
                      </span>
                    ) : null}
                  </span>
                  <span
                    className="agent__state"
                    data-tone={AGENT_STATE_TONES[state]}
                  >
                    {AGENT_STATE_LABELS[state]}
                    <span className="visually-hidden">
                      {` — ${READINESS_ANNOUNCEMENTS[agent.readiness]}`}
                    </span>
                  </span>
                </span>
              </label>

              <div className="agent__body">
                {command !== null ? (
                  <code className="agent__command" title={command}>
                    {command}
                  </code>
                ) : null}

                {capabilities.length > 0 ? (
                  <ul className="agent__caps">
                    {capabilities.map((capability) => (
                      <li key={capability} className="agent__cap">
                        {capability}
                      </li>
                    ))}
                  </ul>
                ) : null}

                {advice !== null ? (
                  <p className="agent__advice">{advice}</p>
                ) : null}
              </div>

              {onLaunch ? (
                <div className="agent__go">
                  <Button
                    variant={isSelected ? "primary" : "secondary"}
                    compact
                    loading={busy && isSelected}
                    disabled={!startable || disabledReason !== null}
                    title={disabledReason ?? undefined}
                    aria-label={`${launchLabel} with ${agent.displayName}`}
                    onClick={() => {
                      onSelect(agent.runtimeId);
                      onLaunch(agent.runtimeId);
                    }}
                  >
                    {launchLabel}
                  </Button>
                </div>
              ) : null}
            </li>
          );
        })}
      </ul>

      {/* The unavailable ones are a fact worth keeping, but they do not have to
          be in the way. Counted, never silently dropped. */}
      {compact && rest.length > 0 ? (
        <button
          type="button"
          className="agents__more"
          aria-expanded={showAll}
          onClick={() => setShowAll((current) => !current)}
        >
          {showAll
            ? "Hide agents that are not ready"
            : `Show ${rest.length} agent${rest.length === 1 ? "" : "s"} that ${rest.length === 1 ? "is" : "are"} not ready`}
        </button>
      ) : null}

      {shown.length === 0 ? (
        <p className="muted" role="status">
          No coding-agent CLI was detected. Install one, or set an executable in
          Settings, then refresh detection.
        </p>
      ) : null}

      {disabledReason !== null ? (
        <p className="agents__blocked" role="status">
          {disabledReason}
        </p>
      ) : null}
    </div>
  );
}
