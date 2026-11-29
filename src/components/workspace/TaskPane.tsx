import { useEffect, useRef } from "react";
import { ClipboardIcon } from "../Icons";
import {
  PaneButton,
  PaneEmptyState,
  PaneFact,
  PaneFacts,
  WorkspacePane,
} from "./WorkspacePane";
import {
  MAX_PROMPT_CHARS,
  MIN_PROMPT_CHARS,
  TIER_LABELS,
  type PlanResult,
  type ProjectContext,
} from "../../types";

/** Client-side mirror of the Rust validation, so errors show as you type. */
export function validationError(prompt: string): string | null {
  const length = prompt.trim().length;
  if (length === 0) return null;
  if (length < MIN_PROMPT_CHARS) {
    return `Describe what you want to build in at least ${MIN_PROMPT_CHARS} characters.`;
  }
  if (length > MAX_PROMPT_CHARS) {
    return `Your request is ${length} characters. The limit is ${MAX_PROMPT_CHARS}.`;
  }
  return null;
}

export function canCreatePlan(prompt: string): boolean {
  const length = prompt.trim().length;
  return (
    validationError(prompt) === null &&
    length >= MIN_PROMPT_CHARS &&
    length <= MAX_PROMPT_CHARS
  );
}

type TaskPaneProps = {
  draft: string;
  draftError: string | null;
  /** The saved plan for this task, or null when none has been generated. */
  result: PlanResult | null;
  context: ProjectContext | null;
  planning: boolean;
  planError: string | null;
  editing: boolean;
  collapsed: boolean;
  focused: boolean;
  onEditingChange: (editing: boolean) => void;
  onDraftChange: (value: string) => void;
  onCreatePlan: () => void;
  onViewPlan: () => void;
  onToggleCollapse: () => void;
  onFocus: () => void;
};

/**
 * The task the workspace is working on. Deliberately called "Task Overview"
 * rather than a manager agent: no manager runs, so none is claimed.
 */
export function TaskPane({
  draft,
  draftError,
  result,
  context,
  planning,
  planError,
  editing,
  collapsed,
  focused,
  onEditingChange,
  onDraftChange,
  onCreatePlan,
  onViewPlan,
  onToggleCollapse,
  onFocus,
}: TaskPaneProps) {
  const input = useRef<HTMLTextAreaElement>(null);
  const invalid = validationError(draft);
  const trimmed = draft.trim();
  const hasPlan = result !== null;
  const planned = hasPlan && result.taskRequest.prompt === trimmed;

  useEffect(() => {
    if (editing) input.current?.focus();
  }, [editing]);

  const status =
    trimmed.length === 0
      ? "No active task"
      : planned
        ? "Planned"
        : hasPlan
          ? "Edited since last plan"
          : "Draft";

  return (
    <WorkspacePane
      paneId="task"
      title="Task Overview"
      icon={<ClipboardIcon size={13} />}
      statusLabel={status}
      tone={planned ? "good" : trimmed.length === 0 ? "idle" : "warn"}
      collapsed={collapsed}
      focused={focused}
      onToggleCollapse={onToggleCollapse}
      onFocus={onFocus}
      actions={
        <>
          <PaneButton
            label={editing ? "Done" : "Edit"}
            hint={editing ? "Finish editing the request" : "Edit request"}
            onClick={() => onEditingChange(!editing)}
          />
          <PaneButton
            label={planning ? "Planning…" : hasPlan ? "Re-plan" : "Create plan"}
            emphasis
            disabled={planning || !canCreatePlan(draft)}
            hint={
              canCreatePlan(draft)
                ? null
                : `Describe the change in ${MIN_PROMPT_CHARS} characters or more.`
            }
            onClick={onCreatePlan}
          />
        </>
      }
    >
      <div className="pane-section">
        <p className="pane-section__title">Request</p>
        {editing ? (
          <>
            <textarea
              ref={input}
              id="task-input"
              className="task-input"
              rows={5}
              value={draft}
              maxLength={MAX_PROMPT_CHARS + 200}
              aria-invalid={invalid !== null}
              aria-label="What do you want to build?"
              aria-describedby="task-counter"
              placeholder="Describe the change you want, e.g. “Add a settings screen with a dark mode toggle.”"
              onChange={(event) => onDraftChange(event.currentTarget.value)}
            />
            <p
              id="task-counter"
              className={invalid ? "pane-error" : "pane-hint"}
              role={invalid ? "alert" : undefined}
            >
              {invalid ?? `${trimmed.length} / ${MAX_PROMPT_CHARS} characters`}
            </p>
          </>
        ) : trimmed.length === 0 ? (
          <PaneEmptyState
            title="No active task"
            description="Describe the change you want and FlagForge AI will plan it — read-only, without touching your files."
          />
        ) : (
          <blockquote className="task-quote">{draft}</blockquote>
        )}
        {draftError ? (
          <p className="pane-error" role="alert">
            Draft not saved: {draftError}
          </p>
        ) : null}
        {planError ? (
          <p className="pane-alert" role="alert">
            {planError}
          </p>
        ) : null}
      </div>

      <div className="pane-section">
        <p className="pane-section__title">Classification and routing</p>
        {result === null ? (
          <PaneEmptyState
            title="Not classified yet"
            description="No plan has been created, so the task has no complexity, tier or model. Create a plan to fill this in — planning is read-only and never touches your files."
          />
        ) : (
          <PaneFacts>
            <PaneFact label="Status" value={result.taskRequest.status} />
            <PaneFact
              label="Complexity"
              value={result.classification.complexity}
            />
            <PaneFact
              label="Confidence"
              value={`${Math.round(result.classification.confidence * 100)}%`}
            />
            <PaneFact
              label="Tier"
              value={TIER_LABELS[result.decision.selectedTier]}
            />
            <PaneFact
              label="Provider"
              value={result.decision.selectedProviderId}
              mono
            />
            <PaneFact
              label="Model"
              value={result.decision.selectedModelId}
              mono
            />
            <PaneFact
              label="Acceptance criteria"
              value={result.plan.acceptanceCriteria.length}
            />
            <PaneFact label="Risks" value={result.plan.risks.length} />
          </PaneFacts>
        )}
      </div>

      {context?.contextLimitReached ? (
        <p className="pane-alert" role="status">
          Context limits were reached —{" "}
          {context.totalContextChars.toLocaleString()} of at most{" "}
          {context.limits.maxTotalContextChars.toLocaleString()} characters were
          included. Narrow the request for a sharper excerpt.
        </p>
      ) : null}

      {hasPlan ? (
        <div className="pane-section">
          <PaneButton label="Open detailed plan" onClick={onViewPlan} />
        </div>
      ) : null}
    </WorkspacePane>
  );
}
