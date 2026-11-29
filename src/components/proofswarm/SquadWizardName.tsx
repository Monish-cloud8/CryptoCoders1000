import {
  MAX_SWARM_NAME_CHARS,
  memberSummary,
  presetById,
  presetSize,
  type SquadWizardDraft,
} from "../../workspace/squadWizard";
import { SparkIcon } from "../Icons";
import type { RuntimeDetection } from "../../types";

type SquadWizardNameProps = {
  draft: SquadWizardDraft;
  runtimes: RuntimeDetection[] | null;
  launchError: string | null;
  onDraftChange: (
    change: (current: SquadWizardDraft) => SquadWizardDraft,
  ) => void;
};

/**
 * Screen E: what the run is called, and the last word before the button.
 */
export function SquadWizardName({
  draft,
  runtimes,
  launchError,
  onDraftChange,
}: SquadWizardNameProps) {
  const preset = presetById(draft.presetId);

  return (
    <div className="sqname-layout">
      <section className="wstep" aria-labelledby="squad-name">
        <div className="wstep__head">
          <h2 className="wstep__title" id="squad-name">
            Name
          </h2>
          <span className="wstep__meta">
            <span className="wstep__count">
              {Array.from(draft.name).length} / {MAX_SWARM_NAME_CHARS}
            </span>
          </span>
        </div>

        <div className="sqname-input-wrap">
          <span className="sqname-input-icon" aria-hidden="true">
            <SparkIcon size={16} />
          </span>
          <input
            className="wfield__input sqname-input"
            type="text"
            value={draft.name}
            placeholder="content expert, release readiness, api-refactor…"
            autoFocus
            onChange={(event) =>
              onDraftChange((current) => ({
                ...current,
                name: Array.from(event.target.value)
                  .slice(0, MAX_SWARM_NAME_CHARS)
                  .join(""),
              }))
            }
          />
        </div>

        <p className="wfield__hint">
          Identifies this swarm in the sidebar, terminal headers, and execution boards.
        </p>
      </section>

      <section className="wstep" aria-labelledby="squad-summary">
        <h2 className="wstep__title" id="squad-summary">
          What Launch starts
        </h2>
        <dl className="wfacts">
          <div className="wfact">
            <dt>Agents</dt>
            <dd>
              {presetSize(preset)} · {memberSummary(draft.members, runtimes)}
            </dd>
          </div>
          <div className="wfact">
            <dt>Terminals</dt>
            <dd>{presetSize(preset)} panes, one per agent, in this folder</dd>
          </div>
          <div className="wfact">
            <dt>Supporting context</dt>
            <dd>
              {draft.contextItems.length === 0
                ? "None"
                : `${draft.contextItems.filter((item) => item.kind === "path").length} paths · ${draft.contextItems.filter((item) => item.kind === "url").length} links`}
            </dd>
          </div>
        </dl>

        {launchError !== null ? (
          <p className="wnote wnote--bad" role="alert">
            {launchError}
          </p>
        ) : null}
      </section>
    </div>
  );
}
