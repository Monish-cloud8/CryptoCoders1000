import {
  CUSTOM_PRESET_ID,
  LAYOUT_CHOICES,
  MAX_GRID_COLUMNS,
  MAX_GRID_ROWS,
  MAX_TERMINALS,
  assignedTotal,
  customLayoutError,
  emptyAssignments,
  fillWith,
  gridLabel,
  setPaneRuntime,
  terminalCountLabel,
  uniformRuntime,
  withLayout,
  type WorkspaceSetupDraft,
} from "../../workspace/setup";
import { CheckIcon, ChevronIcon, FolderIcon, SearchIcon } from "../Icons";
import { AgentIcon } from "../AgentIcon";
import { launchable } from "../../workspace/agents";
import { READINESS_LABELS } from "../../workspace/runtimes";
import { runtimeChoices } from "../../workspace/squadWizard";
import { ENGINE_LINEUP } from "../proofswarm/SquadWizardRoster";
import type { ProjectRecord, RuntimeDetection } from "../../types";

type StepLayoutProps = {
  draft: WorkspaceSetupDraft;
  /** The folder chosen so far. Null until one is picked. */
  project: ProjectRecord | null;
  runtimes: RuntimeDetection[] | null;
  contextError: string | null;
  machineLimit: number | null;
  onPickFolder: () => void;
  onDraftChange: (
    change: (current: WorkspaceSetupDraft) => WorkspaceSetupDraft,
  ) => void;
};

/** A miniature of the grid: rows × columns cells, and nothing pretending to run. */
function GridTile({ rows, columns }: { rows: number; columns: number }) {
  return (
    <span
      className="tile__grid"
      aria-hidden="true"
      style={{
        gridTemplateColumns: `repeat(${columns}, 1fr)`,
        gridTemplateRows: `repeat(${rows}, 1fr)`,
      }}
    >
      {Array.from({ length: rows * columns }, (_unused, index) => (
        <span key={index} className="tile__cell" />
      ))}
    </span>
  );
}

/**
 * Single-page workspace setup: name, project folder, CLI engine and terminal layout.
 */
export function StepLayout({
  draft,
  project,
  runtimes,
  contextError,
  machineLimit,
  onPickFolder,
  onDraftChange,
}: StepLayoutProps) {
  const custom = draft.selectedPreset === CUSTOM_PRESET_ID;
  const effectiveMachineLimit = machineLimit ?? MAX_TERMINALS;
  const customError = customLayoutError(
    draft.rows,
    draft.columns,
    effectiveMachineLimit,
  );

  const choices = runtimeChoices(runtimes);
  const detectedList = runtimes ?? [];
  const discoveredChoices = choices.filter((choice) => choice.discovered);
  const readyChoices = choices.filter((choice) => choice.ready && !choice.discovered);
  const everyPaneUses = uniformRuntime(draft.terminalAssignments);

  const applyChoice = (
    presetId: string,
    rows: number,
    columns: number,
    terminalCount: number,
  ) =>
    onDraftChange((current) => {
      const currentUniform = uniformRuntime(current.terminalAssignments);
      const next = withLayout(current, { presetId, rows, columns, terminalCount });
      if (currentUniform !== null) {
        return {
          ...next,
          terminalAssignments: fillWith(terminalCount, currentUniform),
        };
      }
      return next;
    });

  /** A typed value the grid can actually be. `Number("")` is 0 and
      `Number("-2")` is -2; both rendered as a pane count. */
  const inRange = (value: number, most: number) =>
    Number.isFinite(value) ? Math.min(Math.max(Math.trunc(value), 1), most) : 1;

  const applyCustom = (rows: number, columns: number) =>
    onDraftChange((current) => {
      const currentUniform = uniformRuntime(current.terminalAssignments);
      const newCount = Math.min(rows * columns, effectiveMachineLimit);
      const next = withLayout(current, {
        presetId: CUSTOM_PRESET_ID,
        rows,
        columns,
        // A custom grid fills every cell it has, up to the workspace limit.
        terminalCount: newCount,
      });
      if (currentUniform !== null) {
        return {
          ...next,
          terminalAssignments: fillWith(newCount, currentUniform),
        };
      }
      return next;
    });

  return (
    <>
      <section className="wstep" aria-labelledby="step-name">
        <label className="wfield">
          <span className="wfield__label" id="step-name">Name</span>
          <input
            className="wfield__input"
            type="text"
            value={draft.workspaceName}
            maxLength={80}
            placeholder="Code workspace"
            onChange={(event) =>
              onDraftChange((current) => ({
                ...current,
                workspaceName: event.target.value,
              }))
            }
          />
        </label>
      </section>

      <section className="wfolder" aria-labelledby="step-folder">
        <p className="wfolder__head">
          <span className="wfolder__title" id="step-folder">
            Folder
          </span>
        </p>

        {/* The chosen folder is a row, not a card: it is one fact, and the
            control that changes it belongs on the same line as the fact. */}
        <button type="button" className="wfolder__row" onClick={onPickFolder}>
          <FolderIcon size={15} />
          {/* A path truncates from the left, because its last segment is the
              part that identifies it. The placeholder is a sentence, so it
              does not. */}
          <span className="wfolder__path" data-path={project !== null}>
            {project === null ? "Choose a folder…" : project.canonicalPath}
          </span>
          <span className="wfolder__browse" aria-hidden="true">
            <SearchIcon size={14} />
          </span>
          <span className="visually-hidden">
            {project === null ? "Choose a project folder" : "Choose another folder"}
          </span>
        </button>

        {project !== null && !project.folderAccessible ? (
          <p className="wnote wnote--bad" role="alert">
            This folder cannot be read right now. Choose another before
            continuing.
          </p>
        ) : null}

        {contextError !== null ? (
          <p className="wnote wnote--bad" role="alert">
            {contextError}
          </p>
        ) : null}
      </section>

      {/* Powered by CLI: 12-Engine Grid */}
      <section className="wstep" aria-labelledby="step-powered-by">
        <div className="wstep__head">
          <h2 className="wstep__title" id="step-powered-by">
            Powered by
          </h2>
          <p className="wstep__meta" role="status" aria-live="polite">
            <span className="wstep__count">
              {assignedTotal(draft.terminalAssignments)} / {draft.terminalCount} assigned
            </span>
          </p>
        </div>

        <div className="sqengine-grid" role="radiogroup" aria-label="Powered by engine">
          {ENGINE_LINEUP.map((engine) => {
            const detected = detectedList.find(
              (r) =>
                r.runtimeId === engine.runtimeId ||
                r.iconKey === engine.iconKey ||
                r.displayName.toLowerCase().includes(engine.id),
            );

            const isLaunch = detected !== undefined && launchable(detected);
            const isSelected = everyPaneUses === (detected?.runtimeId ?? engine.runtimeId);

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
                  onDraftChange((current) => {
                    const currentUniform = uniformRuntime(current.terminalAssignments);
                    if (currentUniform === targetRuntimeId) {
                      return {
                        ...current,
                        terminalAssignments: emptyAssignments(current.terminalCount),
                      };
                    }
                    return {
                      ...current,
                      terminalAssignments: fillWith(current.terminalCount, targetRuntimeId),
                    };
                  });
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
          The engine that powers the terminal sessions.
        </p>

        {/* Discovered or other installed CLIs on the machine */}
        {discoveredChoices.length > 0 ? (
          <details className="sqdiscovered">
            <summary>
              {discoveredChoices.length} other{" "}
              {discoveredChoices.length === 1 ? "CLI" : "CLIs"} found on this machine
              <ChevronIcon size={12} />
            </summary>
            <p className="sqdiscovered__hint">
              FlagForge AI detected these on your PATH. Pick one to run the workspace through it.
            </p>
            <div
              className="sqdiscovered__list"
              role="group"
              aria-label="Discovered CLIs for workspace"
            >
              {discoveredChoices.map((choice) => (
                <button
                  key={choice.runtimeId}
                  type="button"
                  className="sqdiscovered__option"
                  data-active={everyPaneUses === choice.runtimeId}
                  data-disabled={!choice.ready}
                  aria-pressed={everyPaneUses === choice.runtimeId}
                  disabled={!choice.ready}
                  title={!choice.ready ? `${choice.displayName}: ${choice.note}` : undefined}
                  onClick={() => {
                    if (!choice.ready) return;
                    onDraftChange((current) => ({
                      ...current,
                      terminalAssignments: fillWith(
                        current.terminalCount,
                        choice.runtimeId,
                      ),
                    }));
                  }}
                >
                  {choice.displayName}
                </button>
              ))}
            </div>
          </details>
        ) : null}

        {/* Per-terminal Customization Accordion */}
        {draft.terminalCount > 1 ? (
          <details className="sqroster-fold">
            <summary className="sqroster-fold__summary">
              <span>Customize per-terminal engine ({draft.terminalCount} terminals)</span>
              <ChevronIcon size={13} />
            </summary>

            <ul className="sqroster">
              {draft.terminalAssignments.map((assignment, index) => {
                const detected = detectedList.find(
                  (r) => r.runtimeId === assignment.runtimeId,
                );
                const engineInfo = ENGINE_LINEUP.find(
                  (e) => e.runtimeId === assignment.runtimeId,
                );
                const iconKey = detected?.iconKey ?? engineInfo?.iconKey ?? "terminal";
                const displayName =
                  detected?.displayName ??
                  engineInfo?.name ??
                  (assignment.runtimeId === null ? "Unassigned (plain shell)" : assignment.runtimeId);

                return (
                  <li key={index}>
                    <details className="sqagent" name="sqagent">
                      <summary className="sqagent__head">
                        <span className="sqagent__index" aria-hidden="true">
                          {index + 1}
                        </span>
                        <span className="sqagent__glyph" aria-hidden="true">
                          {assignment.runtimeId !== null ? (
                            <AgentIcon iconKey={iconKey} size={13} colored />
                          ) : (
                            <span style={{ fontSize: "11px", fontFamily: "var(--mono)" }}>›_</span>
                          )}
                        </span>
                        <span className="sqagent__about">
                          <span className="sqagent__role">
                            Terminal {index + 1}
                          </span>
                        </span>
                        <span className="sqagent__value">
                          <span className="sqagent__value-name">
                            {displayName}
                          </span>
                          <ChevronIcon size={13} />
                        </span>
                      </summary>

                      <div className="sqagent__body">
                        <div
                          className="sqagent__options"
                          role="group"
                          aria-label={`CLI for Terminal ${index + 1}`}
                        >
                          <button
                            type="button"
                            className="sqagent__option"
                            role="radio"
                            aria-checked={assignment.runtimeId === null}
                            data-active={assignment.runtimeId === null}
                            onClick={() =>
                              onDraftChange((current) => ({
                                ...current,
                                terminalAssignments: setPaneRuntime(
                                  current.terminalAssignments,
                                  index,
                                  null,
                                ),
                              }))
                            }
                          >
                            <span className="sqagent__option-dot" aria-hidden="true" />
                            <span className="sqagent__option-name">
                              Unassigned (plain shell)
                            </span>
                          </button>
                          {readyChoices.map((choice) => (
                            <button
                              key={choice.runtimeId}
                              type="button"
                              className="sqagent__option"
                              role="radio"
                              aria-checked={assignment.runtimeId === choice.runtimeId}
                              data-active={assignment.runtimeId === choice.runtimeId}
                              onClick={() =>
                                onDraftChange((current) => ({
                                  ...current,
                                  terminalAssignments: setPaneRuntime(
                                    current.terminalAssignments,
                                    index,
                                    choice.runtimeId,
                                  ),
                                }))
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
                      </div>
                    </details>
                  </li>
                );
              })}
            </ul>
          </details>
        ) : null}
      </section>

      <section className="wstep" aria-labelledby="step-count">
        <div className="wstep__head">
          <h2 className="wstep__title" id="step-count">
            Terminals
          </h2>
          <p className="wstep__meta" role="status" aria-live="polite">
            <span className="wstep__count">
              {terminalCountLabel(draft.terminalCount)}
            </span>
            <span className="wstep__dims">
              {gridLabel(draft.rows, draft.columns)}
            </span>
          </p>
        </div>

        <div className="tiles" role="group" aria-label="Terminal layout">
          {LAYOUT_CHOICES.map((choice) => {
            const selected =
              !custom &&
              draft.terminalCount === choice.terminalCount &&
              draft.rows === choice.rows &&
              draft.columns === choice.columns;
            return (
              <button
                key={choice.id}
                type="button"
                className="tile"
                aria-pressed={selected}
                aria-label={`${terminalCountLabel(choice.terminalCount)}, ${gridLabel(choice.rows, choice.columns)}`}
                onClick={() =>
                  applyChoice(
                    choice.id,
                    choice.rows,
                    choice.columns,
                    choice.terminalCount,
                  )
                }
              >
                <GridTile rows={choice.rows} columns={choice.columns} />
                <span className="tile__count">{choice.terminalCount}</span>
                <span className="tile__label">
                  {gridLabel(choice.rows, choice.columns)}
                </span>
              </button>
            );
          })}

          <button
            type="button"
            className="tile tile--custom"
            aria-pressed={custom}
            aria-label={`Custom grid, up to ${effectiveMachineLimit} panes`}
            onClick={() => applyCustom(draft.rows, draft.columns)}
          >
            <GridTile rows={draft.rows} columns={draft.columns} />
            <span className="tile__count">Custom</span>
            {/* The pane ceiling, not the row and column ceilings: 3 × 4 is
                12 panes and is always refused. */}
            <span className="tile__label">Up to {effectiveMachineLimit} panes</span>
          </button>
        </div>

        {custom ? (
          <div className="wcustom">
            <label className="wfield wfield--inline">
              <span className="wfield__label">Rows</span>
              <input
                className="wfield__input wfield__input--number"
                type="number"
                min={1}
                max={MAX_GRID_ROWS}
                value={draft.rows}
                onChange={(event) =>
                  applyCustom(
                    inRange(Number(event.target.value), MAX_GRID_ROWS),
                    draft.columns,
                  )
                }
              />
            </label>
            <label className="wfield wfield--inline">
              <span className="wfield__label">Columns</span>
              <input
                className="wfield__input wfield__input--number"
                type="number"
                min={1}
                max={MAX_GRID_COLUMNS}
                value={draft.columns}
                onChange={(event) =>
                  applyCustom(
                    draft.rows,
                    inRange(Number(event.target.value), MAX_GRID_COLUMNS),
                  )
                }
              />
            </label>
            {customError !== null ? (
              <p className="wnote wnote--bad" role="alert">
                {customError}
              </p>
            ) : null}
          </div>
        ) : null}

        <div className="wmini-preview-wrap">
          <span className="wmini-preview__label">Preview</span>
          <div
            className="wmini-preview"
            role="img"
            aria-label={`${terminalCountLabel(draft.terminalCount)} in a ${gridLabel(draft.rows, draft.columns)} grid`}
            style={{
              gridTemplateColumns: `repeat(${draft.columns}, 1fr)`,
              gridTemplateRows: `repeat(${draft.rows}, 1fr)`,
            }}
          >
            {draft.terminalAssignments.map((assignment, index) => {
              const detected = detectedList.find(
                (r) => r.runtimeId === assignment.runtimeId,
              );
              const engineInfo = ENGINE_LINEUP.find(
                (e) => e.runtimeId === assignment.runtimeId,
              );
              const iconKey = detected?.iconKey ?? engineInfo?.iconKey;
              return (
                <span key={index} className="wmini-preview__pane">
                  {assignment.runtimeId === null || iconKey === undefined ? (
                    <span className="wmini-preview__prompt">›_</span>
                  ) : (
                    <AgentIcon iconKey={iconKey} size={14} colored />
                  )}
                  <span className="wmini-preview__index">{index + 1}</span>
                </span>
              );
            })}
          </div>
        </div>

      </section>
    </>
  );
}
