import { useCallback, useEffect, useMemo, useState } from "react";
import { StepLayout } from "./StepLayout";
import { AlertIcon, CloseIcon, TerminalIcon } from "../Icons";
import {
  errorMessage,
  prepareProjectContext,
} from "../../lib/api";
import {
  draftIssues,
  emptyDraft,
  startupPlan,
  toWorkspaceDraft,
  withProject,
  type SetupContext,
  type WorkspaceSetupDraft,
} from "../../workspace/setup";
import type {
  ProjectContext,
  ProjectRecord,
  RuntimeDetection,
  WorkspaceConfiguration,
  WorkspaceDraftInput,
} from "../../types";

type SetupWizardProps = {
  projects: ProjectRecord[];
  /** Saved workspaces, offered on the layout step as a starting point. */
  configurations: WorkspaceConfiguration[];
  runtimes: RuntimeDetection[] | null;
  /** Native machine capacity; null while the capacity query is loading. */
  machineLimit: number | null;
  /** True while the configuration is being saved. */
  busy: boolean;
  saveError: string | null;
  /** Opens the trusted folder picker and records the project. */
  onPickFolder: () => Promise<ProjectRecord | null>;
  onCancel: () => void;
  onCreate: (path: string, draft: WorkspaceDraftInput) => void;
};

/**
 * Single-page workspace setup: name, project folder, CLI engine and terminal layout.
 */
export function SetupWizard({
  runtimes,
  machineLimit,
  busy,
  saveError,
  onPickFolder,
  onCancel,
  onCreate,
}: SetupWizardProps) {
  const [draft, setDraft] = useState<WorkspaceSetupDraft>(emptyDraft);
  const [project, setProject] = useState<ProjectRecord | null>(null);
  const [context, setContext] = useState<ProjectContext | null>(null);

  const [contextError, setContextError] = useState<string | null>(null);
  const [showIssues, setShowIssues] = useState(false);

  const path = project?.canonicalPath ?? null;

  // Read-only project intelligence: languages, framework and Git state.
  useEffect(() => {
    if (path === null) {
      setContext(null);
      return;
    }
    let cancelled = false;
    setContextError(null);

    prepareProjectContext(path, "")
      .then((result) => {
        if (!cancelled) setContext(result);
      })
      .catch((cause: unknown) => {
        if (!cancelled) setContextError(errorMessage(cause));
      });

    return () => {
      cancelled = true;
    };
  }, [path]);

  const setupContext: SetupContext = useMemo(
    () => ({ project, runtimes, context, machineLimit: machineLimit ?? undefined }),
    [project, runtimes, context, machineLimit],
  );

  const issues = draftIssues(draft, setupContext);
  const canContinue = issues.length === 0;
  const plan = startupPlan(draft, runtimes, machineLimit ?? undefined);
  const startCount = draft.autoStartAssignedTerminals ? plan.total : 0;

  const selectProject = useCallback(
    (next: ProjectRecord) => {
      setProject((current) => {
        setDraft((currentDraft) =>
          withProject(currentDraft, next, current?.name),
        );
        return next;
      });
    },
    [],
  );

  const handlePickFolder = useCallback(async () => {
    const picked = await onPickFolder();
    if (picked !== null) selectProject(picked);
  }, [onPickFolder, selectProject]);

  const handleCreate = useCallback(() => {
    if (issues.length > 0 || path === null) {
      setShowIssues(true);
      return;
    }
    onCreate(path, toWorkspaceDraft(draft, machineLimit ?? undefined));
  }, [issues, path, draft, machineLimit, onCreate]);

  // Escape leaves setup. Nothing has been saved, so nothing is lost but the draft.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") onCancel();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onCancel]);

  return (
    <section className="wiz" aria-labelledby="wiz-title">
      <header className="wiz__top">
        <TerminalIcon size={18} />
        <div className="wiz__heading">
          <h1 className="wiz__heading-title" id="wiz-title">New Code Workspace</h1>
          <p className="wiz__heading-copy">Name it, choose a folder, and assign each terminal.</p>
        </div>

        <button
          type="button"
          className="wiz__close"
          aria-label="Cancel workspace setup"
          onClick={onCancel}
        >
          <CloseIcon size={15} />
        </button>
      </header>

      <div className="wiz__scroll">
        <div className="wiz__body">
          <StepLayout
            draft={draft}
            project={project}
            runtimes={runtimes}
            contextError={contextError}
            machineLimit={machineLimit}
            onPickFolder={() => void handlePickFolder()}
            onDraftChange={setDraft}
          />
        </div>
      </div>

      <footer className="wiz__foot">
        <button type="button" className="wiz__back" onClick={onCancel}>
          Cancel
        </button>

        <div className="wiz__foot-status" role="status" aria-live="polite">
          {showIssues && issues.length > 0 ? (
            <span className="wiz__issue">
              <AlertIcon size={14} />
              {issues[0].message}
            </span>
          ) : saveError !== null ? (
            <span className="wiz__issue">
              <AlertIcon size={14} />
              {saveError}
            </span>
          ) : null}
        </div>

        <button
          type="button"
          className="wiz__next"
          disabled={busy || (showIssues && !canContinue)}
          onClick={handleCreate}
        >
          {busy
            ? "Creating…"
            : startCount > 0
              ? `Create and start ${startCount} terminal${startCount === 1 ? "" : "s"}`
              : "Create workspace"}
        </button>
      </footer>
    </section>
  );
}
