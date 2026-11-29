import { READINESS_LABELS, runtimeLabel } from "../../workspace/runtimes";
import type { WorkspaceSetupDraft } from "../../workspace/setup";
import type { RuntimeDetection } from "../../types";

type StepStartProps = {
  draft: WorkspaceSetupDraft;
  runtimes: RuntimeDetection[] | null;
  onDraftChange: (
    change: (current: WorkspaceSetupDraft) => WorkspaceSetupDraft,
  ) => void;
};

/**
 * Step 1: what this workspace is called, and what could run in it.
 *
 * The folder moved to the layout step, next to the grid it sizes — the two
 * questions are asked together on one screen now, which is why choosing a
 * product on the launcher is enough to complete this step.
 */
export function StepStart({
  draft,
  runtimes,
  onDraftChange,
}: StepStartProps) {
  return (
    <>
      <section className="wstep" aria-labelledby="step-name">
        <h2 className="wstep__title" id="step-name">
          Workspace name
        </h2>
        <label className="wfield">
          <span className="wfield__label">Display name</span>
          <input
            className="wfield__input"
            type="text"
            value={draft.workspaceName}
            maxLength={80}
            placeholder="8 terminals"
            onChange={(event) =>
              onDraftChange((current) => ({
                ...current,
                workspaceName: event.target.value,
              }))
            }
          />
          <span className="wfield__hint">
            Shown in the sidebar. One project can have several workspaces.
          </span>
        </label>
      </section>

      <section className="wstep" aria-labelledby="step-runtimes">
        <h2 className="wstep__title" id="step-runtimes">
          Runtime availability
        </h2>
        {runtimes === null ? (
          <p className="wnote">Checking which coding-agent CLIs are installed…</p>
        ) : runtimes.length === 0 ? (
          <p className="wnote wnote--warn">
            No coding-agent CLI was detected. You can still create a workspace
            with unassigned panes and assign runtimes later.
          </p>
        ) : (
          <ul className="wruntimes">
            {runtimes.map((runtime) => (
              <li key={runtime.runtimeId} className="wruntime">
                <span className="wruntime__name">{runtimeLabel(runtime)}</span>
                <span
                  className={`wruntime__state wruntime__state--${runtime.readiness}`}
                >
                  {READINESS_LABELS[runtime.readiness]}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>
    </>
  );
}
