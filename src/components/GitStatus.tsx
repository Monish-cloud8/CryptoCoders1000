import { Badge } from "./Badge";
import type { GitContext } from "../types";

type GitStatusProps = {
  git: GitContext;
  previewLimit: number;
};

/** Read-only view of `git status`. Nothing here can stage, commit or reset. */
export function GitStatus({ git, previewLimit }: GitStatusProps) {
  if (!git.isRepository) {
    return (
      <p className="muted">
        This project is not a Git repository, so changes cannot be reviewed as a
        diff.
      </p>
    );
  }

  const counts: Array<[string, number]> = [
    ["staged", git.stagedFileCount],
    ["modified", git.modifiedFileCount],
    ["untracked", git.untrackedFileCount],
    ["conflicted", git.conflictedFileCount],
  ];

  return (
    <div className="stack">
      <div className="badges">
        <Badge tone="accent">{git.currentBranch ?? "unknown branch"}</Badge>
        {git.headCommitShort ? <Badge>{git.headCommitShort}</Badge> : null}
        <Badge tone={git.hasUncommittedChanges ? "warning" : "neutral"}>
          {git.hasUncommittedChanges ? "Uncommitted changes" : "Clean"}
        </Badge>
        {counts
          .filter(([, count]) => count > 0)
          .map(([label, count]) => (
            <Badge
              key={label}
              tone={label === "conflicted" ? "warning" : "neutral"}
            >
              {count} {label}
            </Badge>
          ))}
      </div>

      {git.changedFilesPreview.length > 0 ? (
        <ul className="changed">
          {git.changedFilesPreview.map((file) => (
            <li key={`${file.status}:${file.path}`} className="changed__item">
              <span
                className={`changed__status changed__status--${file.status}`}
              >
                {file.status}
              </span>
              <code className="changed__path">{file.path}</code>
            </li>
          ))}
        </ul>
      ) : null}

      {git.repositoryWarnings.map((warning) => (
        <p key={warning} className="muted">
          {warning}
        </p>
      ))}

      {git.changedFilesPreview.length >= previewLimit ? (
        <p className="muted">Showing at most {previewLimit} changed files.</p>
      ) : null}
    </div>
  );
}
