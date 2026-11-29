import { useEffect, useState } from "react";
import { AgentSelector } from "../AgentSelector";
import { CloseIcon } from "../Icons";
import { PaneFact, PaneFacts } from "./WorkspacePane";
import { AUTHENTICATION_METHOD_LABELS } from "../../types";
import { launchCommand } from "../../workspace/agents";
import type { ProjectRecord, RuntimeDetection } from "../../types";

type StartSessionDialogProps = {
  open: boolean;
  project: ProjectRecord;
  /** Already filtered to runtimes the detector reports Ready. */
  runtimes: RuntimeDetection[];
  starting: boolean;
  /** When present, explains why confirmation is temporarily unavailable. */
  disabledReason?: string | null;
  /** Names what the session is for, e.g. a workspace pane rather than Builder. */
  title?: string;
  roleLabel?: string;
  onCancel: () => void;
  onConfirm: (runtimeId: string) => void;
};

/**
 * Choose a runtime and confirm exactly what will be launched. Nothing starts
 * until the user presses Start session — this dialog is the confirmation.
 */
export function StartSessionDialog({
  open,
  project,
  runtimes,
  starting,
  disabledReason = null,
  title = "Start a Builder session",
  roleLabel = "Builder",
  onCancel,
  onConfirm,
}: StartSessionDialogProps) {
  const [selected, setSelected] = useState<string | null>(null);

  useEffect(() => {
    if (open) setSelected(runtimes[0]?.runtimeId ?? null);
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

  return (
    <>
      <div className="drawer__scrim" onClick={onCancel} aria-hidden="true" />
      <div
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="start-session-title"
      >
        <header className="dialog__head">
          <h2 className="dialog__title" id="start-session-title">
            {title}
          </h2>
          <button
            type="button"
            className="drawer__close"
            aria-label="Cancel starting a session"
            onClick={onCancel}
          >
            <CloseIcon size={15} />
          </button>
        </header>

        <div className="dialog__body">
          <AgentSelector
            agents={runtimes}
            selected={selected}
            onSelect={setSelected}
            compact
          />

          {runtime ? (
            <PaneFacts>
              <PaneFact label="Agent role" value={roleLabel} />
              <PaneFact label="Runtime" value={runtime.displayName} />
              <PaneFact
                label="Version"
                value={runtime.version ?? "Not reported"}
              />
              <PaneFact
                label="Command"
                value={launchCommand(runtime) ?? "Not found"}
                mono
              />
              <PaneFact
                label="Working directory"
                value={project.canonicalPath}
                mono
              />
              <PaneFact
                label="Authentication"
                value={
                  AUTHENTICATION_METHOD_LABELS[runtime.authenticationMethod]
                }
              />
            </PaneFacts>
          ) : null}

          <div className="dialog__notice">
            {/* A custom agent is the one case where FlagForge AI does pass
                something through, because naming the variables it needs is the
                only way to run somebody's own program. Saying "no key is ever
                forwarded" on that screen would be a lie, so it is not said. */}
            {runtime !== null && runtime.forwardedEnvironmentNames.length > 0 ? (
              <p className="pane-note">
                {runtime.displayName} runs with this project folder as its
                working directory. FlagForge AI forwards the variables you named —{" "}
                <code>{runtime.forwardedEnvironmentNames.join(", ")}</code> — by
                reading them from your own shell as it starts. It stores no
                value, logs no value and shows no value.
              </p>
            ) : (
              <p className="pane-note">
                {runtime?.displayName ?? "The agent"} runs with this project
                folder as its working directory and signs in the way it always
                does. FlagForge AI forwards no API key or token — not its own, and
                not one from your shell — and never reads the CLI&apos;s
                credentials.
              </p>
            )}
            <p className="pane-note">
              It may ask permission to read files, edit files or run commands.
              Those prompts appear in the terminal below and are yours to answer
              — <strong>FlagForge AI never approves them for you</strong> and adds
              no flag that would skip them.
            </p>
            <p className="pane-hint">
              No task is sent automatically. Type your first message yourself.
            </p>
          </div>
        </div>

        {disabledReason !== null ? (
          <p className="term-outcome" role="status">{disabledReason}</p>
        ) : null}

        <footer className="dialog__foot">
          <button type="button" className="wbar__btn" onClick={onCancel}>
            Cancel
          </button>
          <button
            type="button"
            className="pane-btn pane-btn--accent"
            disabled={runtime === null || starting || disabledReason !== null}
            title={disabledReason ?? undefined}
            onClick={() => runtime && onConfirm(runtime.runtimeId)}
          >
            {starting ? "Starting…" : "Start session"}
          </button>
        </footer>
      </div>
    </>
  );
}
