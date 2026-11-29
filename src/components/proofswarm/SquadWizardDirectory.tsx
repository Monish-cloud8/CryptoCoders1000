import { FolderIcon, GitBranchIcon } from "../Icons";
import {
  presetById,
  presetSize,
  type SquadWizardDraft,
} from "../../workspace/squadWizard";
import type { ProjectRecord } from "../../types";

const RECENT_LIMIT = 5;

type SquadWizardDirectoryProps = {
  draft: SquadWizardDraft;
  /** Everything FlagForge AI has already validated, for the recents list. */
  projects: ProjectRecord[];
  /** The chosen folder's record, or null if it is no longer among them. */
  chosen: ProjectRecord | null;
  pickError: string | null;
  onPickFolder: () => void;
  onSelectProject: (project: ProjectRecord) => void;
};

/**
 * Screen C: the one folder the whole squad runs in.
 *
 * The folder arrives through the OS picker or a project FlagForge AI already
 * validated — the same rule as the workspace wizard, and the reason there is no
 * field to type a path into. A typed path would reach Rust without ever having
 * been resolved, and every agent here is started in it.
 */
export function SquadWizardDirectory({
  draft,
  projects,
  chosen,
  pickError,
  onPickFolder,
  onSelectProject,
}: SquadWizardDirectoryProps) {
  const recent = projects
    .filter((entry) => entry.canonicalPath !== draft.cwd)
    .slice(0, RECENT_LIMIT);
  const preset = presetById(draft.presetId);

  return (
    <section className="wstep" aria-labelledby="squad-folder">
      <h2 className="wstep__title visually-hidden" id="squad-folder">
        Working folder
      </h2>

      <div className="wpick">
        <button type="button" className="wpick__browse" onClick={onPickFolder}>
          <FolderIcon size={15} />
          {draft.cwd === "" ? "Choose a folder…" : "Choose another folder…"}
        </button>

        {draft.cwd === "" ? (
          <p className="wpick__empty">
            No folder chosen yet. Every agent in the squad starts in this one
            folder, so it is also where their boards and their work appear.
          </p>
        ) : (
          <div className="wpick__chosen">
            <div className="wdir__cwd">
              <p className="wpick__name">{chosen?.name ?? draft.cwd}</p>
              {/* The canonical path Rust resolved, not what was clicked. */}
              <p className="wpick__path" title={draft.cwd}>
                {draft.cwd}
              </p>
            </div>

            <dl className="wfacts">
              <div className="wfact">
                <dt>Languages</dt>
                <dd>
                  {chosen === null || chosen.languages.length === 0
                    ? "None detected"
                    : chosen.languages.join(", ")}
                </dd>
              </div>
              <div className="wfact">
                <dt>Git</dt>
                <dd>
                  {chosen === null
                    ? "Unknown"
                    : chosen.isGitRepository
                      ? "Git repository"
                      : "Not a Git repository"}
                </dd>
              </div>
              <div className="wfact">
                <dt>Boards</dt>
                <dd>.proofstack/swarm/…/boards</dd>
              </div>
            </dl>

            {chosen !== null && !chosen.folderAccessible ? (
              <p className="wnote wnote--bad" role="alert">
                This folder cannot be read right now. Choose another before
                launching.
              </p>
            ) : null}

            {/* The squad shares one checkout by design — that is how the
                agents see each other's work — so the cost of it is stated
                rather than left to be discovered. */}
            <p className="wnote wnote--warn">
              <GitBranchIcon size={12} /> All {presetSize(preset)} agents work
              in this folder at once and can edit the same file. Commit or
              stash anything you want to be able to come back to.
            </p>
          </div>
        )}

        {pickError !== null ? (
          <p className="wnote wnote--bad" role="alert">
            {pickError}
          </p>
        ) : null}
      </div>

      {recent.length > 0 ? (
        <>
          <h3 className="wstep__subtitle">Recent projects</h3>
          <ul className="wrecent">
            {recent.map((entry) => (
              <li key={entry.canonicalPath}>
                <button
                  type="button"
                  className="wrecent__item"
                  onClick={() => onSelectProject(entry)}
                >
                  <span className="wrecent__name">{entry.name}</span>
                  <span className="wrecent__path" title={entry.canonicalPath}>
                    {entry.canonicalPath}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </>
      ) : null}
    </section>
  );
}
