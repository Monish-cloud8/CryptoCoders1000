import { useState } from "react";
import {
  SQUAD_PRESETS,
  SQUAD_ROLE_DUTIES,
  SQUAD_ROLE_LABELS,
  memberRuntimeProblem,
  presetById,
  presetComposition,
  presetSize,
  runtimeChoices,
  setEveryModel,
  setEveryRuntime,
  setMemberModel,
  setMemberRuntime,
  uniformModel,
  uniformRuntime,
  withPreset,
  type SquadWizardDraft,
} from "../../workspace/squadWizard";
import {
  supportsSquadModelSelection,
} from "../../workspace/useSquadModelOptions";
import { RoleGlyph } from "./RoleGlyph";
import { AgentIcon } from "../AgentIcon";
import { CheckIcon, ChevronIcon } from "../Icons";
import { SquadModelPicker } from "./SquadModelPicker";
import { launchable } from "../../workspace/agents";
import { READINESS_LABELS } from "../../workspace/runtimes";
import type { RuntimeDetection } from "../../types";

export interface EngineLineupItem {
  id: string;
  name: string;
  vendor: string;
  iconKey: string;
  runtimeId: string;
}

export const ENGINE_LINEUP: ReadonlyArray<EngineLineupItem> = [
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

type SquadWizardRosterProps = {
  draft: SquadWizardDraft;
  runtimes: RuntimeDetection[] | null;
  /** The operator's configured default agent, kept selected on a preset swap. */
  configuredDefaultId: string | null;
  onDraftChange: (
    change: (current: SquadWizardDraft) => SquadWizardDraft,
  ) => void;
};

/**
 * Screen A & Engine Lineup: Powered by engine cards, squad preset sizing, and per-agent customization.
 */
export function SquadWizardRoster({
  draft,
  runtimes,
  configuredDefaultId,
  onDraftChange,
}: SquadWizardRosterProps) {
  const [showAllEngines, setShowAllEngines] = useState(false);
  const preset = presetById(draft.presetId);
  const choices = runtimeChoices(runtimes);
  const detectedList = runtimes ?? [];

  const discoveredChoices = choices.filter((choice) => choice.discovered);
  const ready = choices.filter((choice) => choice.ready && !choice.discovered);
  const everyMemberUses = uniformRuntime(draft.members);
  const selectedModel = uniformModel(draft.members);
  const hasUnassignedEngine = draft.members.some((member) => member.runtimeId === "");

  const installedEngines = ENGINE_LINEUP.filter((engine) => detectedList.some((runtime) =>
    (runtime.runtimeId === engine.runtimeId || runtime.iconKey === engine.iconKey || runtime.displayName.toLowerCase().includes(engine.id))
      && runtime.installationStatus === "installed",
  ));
  const visibleEngines = showAllEngines ? ENGINE_LINEUP : installedEngines.length > 0 ? installedEngines : ENGINE_LINEUP.slice(0, 3);

  return (
    <div className="sqroster-layout">
      {/* Powered By: 12-Engine Grid */}
      <section className="wstep" aria-labelledby="squad-engines">
        <div className="wstep__head">
          <h2 className="wstep__title" id="squad-engines">
            Engine
          </h2>
          {everyMemberUses === null ? (
            <span className="wstep__count">Mixed engines</span>
          ) : null}
        </div>

        <div className="sqengine-grid" role="radiogroup" aria-label="Agent engine">
          {visibleEngines.map((engine) => {
            const detected = detectedList.find(
              (r) =>
                r.runtimeId === engine.runtimeId ||
                r.iconKey === engine.iconKey ||
                r.displayName.toLowerCase().includes(engine.id),
            );

            const isLaunch = detected !== undefined && launchable(detected);
            const isSelected = everyMemberUses === (detected?.runtimeId ?? engine.runtimeId);

            const statusSubtitle =
              runtimes === null
                ? "Checking…"
                : detected === undefined
                  ? "Not installed"
                  : isLaunch
                    ? engine.vendor
                    : READINESS_LABELS[detected.readiness];

            const targetRuntimeId = detected?.runtimeId ?? engine.runtimeId;

            return (
              <button
                key={engine.id}
                type="button"
                className="sqengine-card"
                role="radio"
                aria-checked={isSelected}
                data-active={isSelected}
                data-disabled={!isLaunch}
                disabled={!isLaunch}
                title={!isLaunch ? `${engine.name}: ${statusSubtitle}` : undefined}
                onClick={() => {
                  if (!isLaunch) return;
                  onDraftChange((current) =>
                    setEveryRuntime(current, targetRuntimeId),
                  );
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

        <p className="wfield__hint sqengine-hint">
          {runtimes === null
            ? "Checking available engines…"
            : installedEngines.length === 0
              ? "Install and sign in to an agent engine to launch a swarm."
              : everyMemberUses === null
                ? "Mixed engines: each agent keeps its own, set below."
                : "Applied to every agent. Customize individual agents below."}
        </p>

        <button type="button" className="swarm-engine-toggle" aria-expanded={showAllEngines} onClick={() => setShowAllEngines((current) => !current)}>
          {showAllEngines ? "Show installed engines" : "View all supported engines"}<ChevronIcon size={12} />
        </button>

        {/* Discovered or other installed CLIs on the machine */}
        {discoveredChoices.length > 0 ? (
          <details className="sqdiscovered">
            <summary>
              {discoveredChoices.length} other{" "}
              {discoveredChoices.length === 1 ? "CLI" : "CLIs"} found on this machine
              <ChevronIcon size={12} />
            </summary>
            <p className="sqdiscovered__hint">
              FlagForge AI detected these on your PATH. Pick one to run the squad through it.
            </p>
            <div
              className="sqdiscovered__list"
              role="group"
              aria-label="Discovered CLIs for every agent"
            >
              {discoveredChoices.map((choice) => (
                <button
                  key={choice.runtimeId}
                  type="button"
                  className="sqdiscovered__option"
                  data-active={everyMemberUses === choice.runtimeId}
                  data-disabled={!choice.ready}
                  aria-pressed={everyMemberUses === choice.runtimeId}
                  disabled={!choice.ready}
                  title={!choice.ready ? `${choice.displayName}: ${choice.note}` : undefined}
                  onClick={() => {
                    if (!choice.ready) return;
                    onDraftChange((current) =>
                      setEveryRuntime(current, choice.runtimeId),
                    );
                  }}
                >
                  {choice.displayName}
                </button>
              ))}
            </div>
          </details>
        ) : null}
      </section>

      <section className="wstep" aria-labelledby="squad-model">
        <div className="wstep__head">
          <h2 className="wstep__title" id="squad-model">
            Model
          </h2>
        </div>
        {everyMemberUses !== null && supportsSquadModelSelection(everyMemberUses) ? (
          <SquadModelPicker
            id="squad-model-all"
            runtimeId={everyMemberUses}
            iconKey={
              ENGINE_LINEUP.find((engine) => engine.runtimeId === everyMemberUses)?.iconKey ??
              everyMemberUses
            }
            displayName={
              choices.find((choice) => choice.runtimeId === everyMemberUses)
                ?.displayName ?? everyMemberUses
            }
            scope={`All ${draft.members.length} agents`}
            modelId={selectedModel ?? null}
            mixed={selectedModel === undefined}
            onChange={(modelId) =>
              onDraftChange((current) => setEveryModel(current, modelId))
            }
          />
        ) : everyMemberUses === null ? (
          <p className="sqmodel-hint">
            {hasUnassignedEngine
              ? "Choose an engine first. Mixed-engine rosters can choose a model for each agent under Customize agents."
              : "This roster uses mixed engines. Choose a model for each agent under Customize agents."}
          </p>
        ) : (
          <p className="sqmodel-hint">
            {choices.find((choice) => choice.runtimeId === everyMemberUses)
              ?.displayName ?? everyMemberUses} uses its configured model by default.
          </p>
        )}
      </section>

      {/* Squad Size Preset Selection */}
      <section className="wstep" aria-labelledby="squad-size">
        <div className="wstep__head">
          <h2 className="wstep__title" id="squad-size">
            Size
          </h2>
        </div>

        <div className="sqsizes" role="group" aria-label="Squad size">
          {SQUAD_PRESETS.map((entry) => (
            <button
              key={entry.id}
              type="button"
              className="sqsize"
              data-active={entry.id === draft.presetId}
              aria-pressed={entry.id === draft.presetId}
              title={`${presetComposition(entry)} · ${entry.detail}`}
              onClick={() =>
                onDraftChange((current) =>
                  withPreset(current, entry, runtimes, configuredDefaultId),
                )
              }
            >
              <span className="sqsize__top">
                <span className="sqsize__count">{presetSize(entry)}</span>
                <span className="sqsize__name">{entry.name}</span>
              </span>
              <span className="sqsize__shape" aria-hidden="true">
                {entry.shape.map(({ role, count }) => (
                  <span key={role} className="sqsize__slot">
                    <RoleGlyph role={role} size={9} />
                    {count}
                  </span>
                ))}
              </span>
            </button>
          ))}
        </div>

        <p className="sqsizes__note">{presetComposition(preset)}</p>
      </section>

      {/* Per-agent Customization Accordion */}
      <section className="wstep" aria-labelledby="squad-custom-roster">
        <details className="sqroster-fold">
          <summary className="sqroster-fold__summary">
            <span>Customize agents ({draft.members.length})</span>
            <ChevronIcon size={13} />
          </summary>

          <ul className="sqroster">
            {draft.members.map((member, index) => {
              const problem = memberRuntimeProblem(member, runtimes);
              const chosen = choices.find(
                (choice) => choice.runtimeId === member.runtimeId,
              );
              return (
                <li key={member.handle}>
                  <details className="sqagent" name="sqagent">
                    <summary className="sqagent__head" data-problem={problem !== null}>
                      <span className="sqagent__index" aria-hidden="true">
                        {index + 1}
                      </span>
                      <span className="sqagent__glyph" aria-hidden="true">
                        <RoleGlyph role={member.role} size={13} />
                      </span>
                      <span className="sqagent__about">
                        <span className="sqagent__role">
                          {SQUAD_ROLE_LABELS[member.role]}
                          <span className="sqagent__handle">{member.handle}</span>
                        </span>
                        <span className="sqagent__duty">
                          {SQUAD_ROLE_DUTIES[member.role]}
                        </span>
                      </span>
                      <span className="sqagent__value">
                        <span className="sqagent__value-name">
                          {member.runtimeId === ""
                            ? "Choose a CLI"
                            : (chosen?.displayName ?? member.runtimeId)}
                        </span>
                        <ChevronIcon size={13} />
                      </span>
                    </summary>

                    <div className="sqagent__body">
                      <div
                        className="sqagent__options"
                        role="group"
                        aria-label={`CLI for ${member.handle}`}
                      >
                        {ready.map((choice) => (
                          <button
                            key={choice.runtimeId}
                            type="button"
                            className="sqagent__option"
                            role="radio"
                            aria-checked={member.runtimeId === choice.runtimeId}
                            data-active={member.runtimeId === choice.runtimeId}
                            onClick={() =>
                              onDraftChange((current) =>
                                setMemberRuntime(
                                  current,
                                  member.handle,
                                  choice.runtimeId,
                                ),
                              )
                            }
                          >
                            <span
                              className="sqagent__option-dot"
                              aria-hidden="true"
                            />
                            <span className="sqagent__option-name">
                              {choice.displayName}
                            </span>
                            <span className="sqagent__option-note">
                              {choice.note}
                            </span>
                          </button>
                        ))}
                      </div>

                      {problem !== null ? (
                        <p className="sqagent__problem">{problem}</p>
                      ) : null}
                      {everyMemberUses === null &&
                      supportsSquadModelSelection(member.runtimeId) ? (
                        <div className="sqagent__model">
                          <SquadModelPicker
                            id={`squad-model-${member.handle}`}
                            runtimeId={member.runtimeId}
                            iconKey={
                              ENGINE_LINEUP.find((engine) => engine.runtimeId === member.runtimeId)
                                ?.iconKey ?? member.runtimeId
                            }
                            displayName={chosen?.displayName ?? member.runtimeId}
                            scope={member.handle}
                            modelId={member.modelId}
                            onChange={(modelId) =>
                              onDraftChange((current) =>
                                setMemberModel(current, member.handle, modelId),
                              )
                            }
                          />
                        </div>
                      ) : null}
                    </div>
                  </details>
                </li>
              );
            })}
          </ul>
        </details>
      </section>
    </div>
  );
}
