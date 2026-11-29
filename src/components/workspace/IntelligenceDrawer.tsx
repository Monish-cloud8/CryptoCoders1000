import { useEffect } from "react";
import { FileTree } from "../FileTree";
import { GitStatus } from "../GitStatus";
import { CloseIcon } from "../Icons";
import { RelevantFiles } from "../RelevantFiles";
import { PaneFact, PaneFacts } from "./WorkspacePane";
import type { ProjectContext } from "../../types";

type IntelligenceDrawerProps = {
  open: boolean;
  context: ProjectContext | null;
  loading: boolean;
  error: string | null;
  onClose: () => void;
};

/**
 * Everything FlagForge AI read about the project, out of the way until asked for.
 * Read-only: the same context the planner was given, nothing more.
 */
export function IntelligenceDrawer({
  open,
  context,
  loading,
  error,
  onClose,
}: IntelligenceDrawerProps) {
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  if (!open) return null;

  const withContent =
    context?.relevantFiles.filter((file) => file.contentPreview !== null)
      .length ?? 0;

  return (
    <>
      <div className="drawer__scrim" onClick={onClose} aria-hidden="true" />
      <aside
        className="drawer"
        role="dialog"
        aria-modal="false"
        aria-label="Project intelligence"
      >
        <header className="drawer__head">
          <h2 className="drawer__title">Project intelligence</h2>
          <button
            type="button"
            className="drawer__close"
            aria-label="Close project intelligence"
            onClick={onClose}
          >
            <CloseIcon size={15} />
          </button>
        </header>

        <div className="drawer__body">
          {loading ? (
            <p className="pane-note">Preparing read-only project context…</p>
          ) : error ? (
            <p className="pane-alert" role="alert">
              {error}
            </p>
          ) : context === null ? (
            <p className="pane-note">No project context is available yet.</p>
          ) : (
            <>
              <PaneFacts>
                <PaneFact
                  label="Languages"
                  value={
                    context.languages.length > 0
                      ? context.languages.join(", ")
                      : "None detected"
                  }
                />
                <PaneFact
                  label="Frameworks"
                  value={
                    context.frameworks.length > 0
                      ? context.frameworks.join(", ")
                      : "Not identified"
                  }
                />
                <PaneFact
                  label="Contents"
                  value={`${context.totalEntriesScanned.toLocaleString()} entries scanned`}
                />
                <PaneFact
                  label="Source excerpts used"
                  value={`${context.totalContextChars.toLocaleString()} / ${context.limits.maxTotalContextChars.toLocaleString()} characters from ${withContent} of at most ${context.limits.maxFilesWithContent} files`}
                />
                <PaneFact
                  label="Likely build commands"
                  value={
                    context.likelyBuildCommands.length > 0
                      ? context.likelyBuildCommands.join(" · ")
                      : "None detected"
                  }
                  mono
                />
                <PaneFact
                  label="Likely test commands"
                  value={
                    context.likelyTestCommands.length > 0
                      ? context.likelyTestCommands.join(" · ")
                      : "None detected"
                  }
                  mono
                />
              </PaneFacts>
              <p className="pane-hint">
                FlagForge AI has not run any of these commands. They are detected
                from the project's own configuration.
              </p>

              {context.contextLimitReached ? (
                <p className="pane-alert" role="status">
                  Context limits were reached — FlagForge AI included{" "}
                  {context.totalContextChars.toLocaleString()} of at most{" "}
                  {context.limits.maxTotalContextChars.toLocaleString()}{" "}
                  characters.
                </p>
              ) : null}

              <div className="drawer__section">
                <p className="pane-section__title">Git status</p>
                <GitStatus
                  git={context.git}
                  previewLimit={context.limits.maxChangedFilesPreview}
                />
              </div>

              <div className="drawer__section">
                <p className="pane-section__title">Relevant files</p>
                <RelevantFiles
                  files={context.relevantFiles}
                  confidenceLow={context.relevanceConfidenceLow}
                />
              </div>

              <div className="drawer__section">
                <p className="pane-section__title">File tree</p>
                <FileTree
                  entries={context.limitedFileTree}
                  truncated={context.treeTruncated}
                  totalScanned={context.totalEntriesScanned}
                  collapsedByDefault={context.isLargeProject}
                />
              </div>

              {context.contextWarnings.length > 0 ? (
                <div className="drawer__section">
                  <p className="pane-section__title">Context limits</p>
                  <ul className="pane-list">
                    {context.contextWarnings.map((warning) => (
                      <li key={warning}>{warning}</li>
                    ))}
                  </ul>
                </div>
              ) : null}
            </>
          )}
        </div>
      </aside>
    </>
  );
}
