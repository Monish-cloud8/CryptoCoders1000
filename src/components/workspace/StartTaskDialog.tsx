import { useEffect, useState } from "react";
import { CloseIcon } from "../Icons";
import { PaneFact, PaneFacts } from "./WorkspacePane";
import { AUTHENTICATION_LABELS } from "../../workspace/runtimes";
import type { ProjectRecord, RuntimeDetection } from "../../types";

const PROMPT_LIMIT = 4000;

type StartTaskDialogProps = {
  open: boolean;
  project: ProjectRecord;
  paneName: string;
  /** Already filtered to runtimes the detector reports Ready. */
  runtimes: RuntimeDetection[];
  /** Other empty, startable panes this prompt could race across. */
  racePanes: Array<{ id: string; name: string }>;
  starting: boolean;
  /** When present, explains why confirmation is temporarily unavailable. */
  disabledReason?: string | null;
  onCancel: () => void;
  onConfirm: (
    runtimeId: string,
    prompt: string,
    raceWith: Array<{ terminalConfigurationId: string; runtimeId: string }>,
  ) => void;
};

/**
 * Start a task: one prompt, one agent, one isolated worktree. The dialog is
 * the confirmation — nothing is created until Start task is pressed.
 */
export function StartTaskDialog({
  open,
  project,
  paneName,
  runtimes,
  racePanes,
  starting,
  disabledReason = null,
  onCancel,
  onConfirm,
}: StartTaskDialogProps) {
  const [selected, setSelected] = useState<string | null>(null);
  const [prompt, setPrompt] = useState("");
  /** Pane id → its agent, for panes racing this prompt. Absent = not racing. */
  const [raceWith, setRaceWith] = useState<Record<string, string>>({});

  useEffect(() => {
    if (open) {
      setSelected(runtimes[0]?.runtimeId ?? null);
      setPrompt("");
      setRaceWith({});
    }
  }, [open, runtimes]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") onCancel();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onCancel]);

  if (!open) return null;

  const runtime =
    runtimes.find((entry) => entry.runtimeId === selected) ?? null;
  const trimmed = prompt.trim();
  const ready =
    runtime !== null &&
    trimmed.length >= 5 &&
    trimmed.length <= PROMPT_LIMIT &&
    !starting &&
    disabledReason === null;
  const racing = Object.keys(raceWith).length;

  return (
    <>
      <div className="drawer__scrim" onClick={onCancel} aria-hidden="true" />
      <div
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="start-task-title"
      >
        <header className="dialog__head">
          <h2 className="dialog__title" id="start-task-title">
            Start a task in {paneName}
          </h2>
          <button
            type="button"
            className="drawer__close"
            aria-label="Cancel starting a task"
            onClick={onCancel}
          >
            <CloseIcon size={15} />
          </button>
        </header>

        <div className="dialog__body">
          <label className="task-prompt">
            <span className="pane-section__title">What should the agent do</span>
            <textarea
              className="task-prompt__input"
              value={prompt}
              maxLength={PROMPT_LIMIT}
              onChange={(event) => setPrompt(event.currentTarget.value)}
              placeholder="Describe the change. The agent works on a branch of its own; nothing touches your checkout until you accept."
              autoFocus
              rows={5}
            />
          </label>

          <fieldset className="runtime-choice">
            <legend className="pane-section__title">Agent</legend>
            {runtimes.map((entry) => (
              <label key={entry.runtimeId} className="runtime-choice__option">
                <input
                  type="radio"
                  name="task-runtime"
                  value={entry.runtimeId}
                  checked={entry.runtimeId === selected}
                  onChange={() => setSelected(entry.runtimeId)}
                />
                <span className="runtime-choice__name">
                  {entry.displayName}
                  {entry.version ? ` ${entry.version}` : ""}
                </span>
                <span className="runtime-choice__auth">
                  {AUTHENTICATION_LABELS[entry.authenticationStatus]}
                </span>
              </label>
            ))}
            {runtimes.length === 0 ? (
              <p className="pane-note">
                No agent CLI is ready. Check Settings for what is installed and
                signed in.
              </p>
            ) : null}
          </fieldset>

          {racePanes.length > 0 && runtimes.length > 0 ? (
            <fieldset className="runtime-choice">
              <legend className="pane-section__title">
                Race the same prompt in
              </legend>
              {racePanes.map((pane) => {
                const chosen = raceWith[pane.id];
                return (
                  <label key={pane.id} className="runtime-choice__option">
                    <input
                      type="checkbox"
                      checked={chosen !== undefined}
                      onChange={(event) =>
                        setRaceWith((current) => {
                          const next = { ...current };
                          if (event.currentTarget.checked) {
                            next[pane.id] =
                              selected ?? runtimes[0]?.runtimeId ?? "";
                          } else {
                            delete next[pane.id];
                          }
                          return next;
                        })
                      }
                    />
                    <span className="runtime-choice__name">{pane.name}</span>
                    {chosen !== undefined ? (
                      <select
                        className="race-agent"
                        value={chosen}
                        aria-label={`Agent for ${pane.name}`}
                        onChange={(event) =>
                          setRaceWith((current) => ({
                            ...current,
                            [pane.id]: event.currentTarget.value,
                          }))
                        }
                      >
                        {runtimes.map((entry) => (
                          <option key={entry.runtimeId} value={entry.runtimeId}>
                            {entry.displayName}
                          </option>
                        ))}
                      </select>
                    ) : null}
                  </label>
                );
              })}
              {racing > 0 ? (
                <p className="pane-hint">
                  {racing + 1} candidates, each in its own worktree on its own
                  branch and port. Pick one at the end; the rest are discarded.
                </p>
              ) : null}
            </fieldset>
          ) : null}

          <PaneFacts>
            <PaneFact label="Project" value={project.name} />
            <PaneFact
              label="Works in"
              value={`.proofstack/wt/ inside ${project.name}`}
              mono
            />
            <PaneFact label="Branch" value="agent/<task-id>" mono />
          </PaneFacts>

          <div className="dialog__notice">
            <p className="pane-note">
              The task gets its own Git worktree and branch, prepared from
              proofstack.toml — copied env files, linked dependencies, and the
              setup command if one is configured. A linked folder is shared
              with your checkout; two agents installing packages at once can
              collide.
            </p>
            <p className="pane-note">
              The prompt is saved with the task. Send it from the pane once the
              agent is ready — CLIs often ask a trust question first, and that
              answer is yours to give.
            </p>
          </div>
        </div>

        {disabledReason !== null ? (
          <p className="term-outcome" role="status">
            {disabledReason}
          </p>
        ) : null}

        <footer className="dialog__foot">
          <button type="button" className="wbar__btn" onClick={onCancel}>
            Cancel
          </button>
          <button
            type="button"
            className="pane-btn pane-btn--accent"
            disabled={!ready}
            title={disabledReason ?? undefined}
            onClick={() =>
              runtime &&
              onConfirm(
                runtime.runtimeId,
                trimmed,
                Object.entries(raceWith).map(
                  ([terminalConfigurationId, runtimeId]) => ({
                    terminalConfigurationId,
                    runtimeId,
                  }),
                ),
              )
            }
          >
            {starting
              ? "Preparing…"
              : racing > 0
                ? `Start race (${racing + 1})`
                : "Start task"}
          </button>
        </footer>
      </div>
    </>
  );
}
