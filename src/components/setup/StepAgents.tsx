import {
  allocationFor,
  assignableRuntimes,
  assignedTotal,
  resizeAssignments,
  setAllocation,
  unassignedTotal,
  type TerminalAssignment,
  type WorkspaceSetupDraft,
} from "../../workspace/setup";
import type { RuntimeDetection } from "../../types";
import { AgentIcon } from "../AgentIcon";

type StepAgentsProps = {
  draft: WorkspaceSetupDraft;
  runtimes: RuntimeDetection[] | null;
  onDraftChange: (
    change: (current: WorkspaceSetupDraft) => WorkspaceSetupDraft,
  ) => void;
};

/**
 * Step 3: which runtime is available in each pane.
 *
 * Plus and minus move an allocation and nothing else — no session is started
 * from this screen, and a runtime the detector cannot currently launch cannot
 * be allocated at all.
 */
export function StepAgents({
  draft,
  runtimes,
  onDraftChange,
}: StepAgentsProps) {
  const assignments = draft.terminalAssignments;
  const ready = assignableRuntimes(runtimes);
  const readyIds = ready.map((runtime) => runtime.runtimeId);
  const full = assignedTotal(assignments) >= draft.terminalCount;

  const setAssignments = (
    next: (current: TerminalAssignment[]) => TerminalAssignment[],
  ) =>
    onDraftChange((current) => ({
      ...current,
      terminalAssignments: resizeAssignments(
        next(current.terminalAssignments),
        current.terminalCount,
      ),
    }));

  return (
    <section className="wstep" aria-labelledby="step-providers">
      <div className="wstep__head">
        <h2 className="wstep__title" id="step-providers">
          Powered by
        </h2>
        <p className="wstep__meta" role="status" aria-live="polite">
          <span className="wstep__count">
            {assignedTotal(assignments)} / {draft.terminalCount}
          </span>
        </p>
      </div>

      {runtimes === null ? (
        <div className="wproviders wproviders--loading" aria-busy="true" />
      ) : runtimes.length === 0 ? (
        <p className="wnote">No providers found.</p>
      ) : (
        <ul className="wproviders" aria-label="Coding providers">
          {(runtimes ?? []).map((runtime) => {
            const count = allocationFor(assignments, runtime.runtimeId);
            const assignable = readyIds.includes(runtime.runtimeId);
            return (
              <li
                key={runtime.runtimeId}
                className="wprovider"
                data-selected={count > 0}
              >
                <button
                  type="button"
                  className="wprovider__pick"
                  aria-pressed={count > 0}
                  disabled={!assignable || (full && count === 0)}
                  title={!assignable ? `${runtime.displayName} is not available` : undefined}
                  onClick={() =>
                    setAssignments((current) =>
                      setAllocation(
                        current,
                        runtime.runtimeId,
                        count > 0 ? count : Math.max(1, unassignedTotal(current)),
                      ),
                    )
                  }
                >
                  <span className="wprovider__mark">
                    <AgentIcon iconKey={runtime.iconKey} size={19} colored />
                  </span>
                  <span className="wprovider__body">
                    <span className="wprovider__name">{runtime.displayName}</span>
                    <span className="wprovider__vendor">
                      {providerVendor(runtime.runtimeId)}
                    </span>
                  </span>
                  {count > 0 ? <span className="wprovider__check">✓</span> : null}
                </button>

                {count > 0 ? (
                  <div className="wprovider__stepper">
                    <button
                      type="button"
                      className="wprovider__count-btn"
                      aria-label={`Remove one ${runtime.displayName} terminal`}
                      onClick={() =>
                        setAssignments((current) =>
                          setAllocation(current, runtime.runtimeId, count - 1),
                        )
                      }
                    >
                      −
                    </button>
                    <span
                      className="wprovider__count"
                      aria-label={`${count} ${runtime.displayName} terminals assigned`}
                    >
                      {count}
                    </span>
                    <button
                      type="button"
                      className="wprovider__count-btn"
                      aria-label={`Add one ${runtime.displayName} terminal`}
                      disabled={full}
                      title={
                        full ? "Every terminal pane already has a runtime." : undefined
                      }
                      onClick={() =>
                        setAssignments((current) =>
                          setAllocation(current, runtime.runtimeId, count + 1),
                        )
                      }
                    >
                      +
                    </button>
                  </div>
                ) : null}
              </li>
            );
          })}
        </ul>
      )}

      <div className="wmini-preview-wrap">
        <span className="wmini-preview__label">Preview</span>
        <div
          className="wmini-preview wmini-preview--providers"
          role="img"
          aria-label={`Provider preview for ${draft.terminalCount} terminals`}
          style={{
            gridTemplateColumns: `repeat(${draft.columns}, 1fr)`,
            gridTemplateRows: `repeat(${draft.rows}, 1fr)`,
          }}
        >
          {assignments.map((assignment, index) => {
            const runtime = runtimes?.find(
              (entry) => entry.runtimeId === assignment.runtimeId,
            );
            return (
              <span key={index} className="wmini-preview__pane">
                {runtime === undefined ? (
                  <span className="wmini-preview__prompt">›_</span>
                ) : (
                  <AgentIcon iconKey={runtime.iconKey} size={14} colored />
                )}
                <span className="wmini-preview__index">{index + 1}</span>
              </span>
            );
          })}
        </div>
      </div>
    </section>
  );
}

function providerVendor(runtimeId: string): string {
  if (runtimeId === "claude-code") return "Anthropic";
  if (runtimeId === "codex-cli") return "OpenAI";
  if (runtimeId === "gemini-cli" || runtimeId === "antigravity") return "Google";
  if (runtimeId === "cursor-cli") return "Cursor";
  if (runtimeId === "factory-droid") return "Factory";
  if (runtimeId === "opencode") return "OpenCode";
  if (runtimeId === "grok-build") return "xAI";
  if (runtimeId === "copilot-cli") return "GitHub";
  if (runtimeId === "kimi-cli") return "Moonshot AI";
  if (runtimeId === "qwen-code") return "Alibaba";
  if (runtimeId === "windsurf") return "Codeium";
  if (runtimeId === "amazon-q") return "AWS";
  if (runtimeId === "aider") return "Aider";
  if (runtimeId === "crush") return "Charm";
  if (runtimeId === "amp") return "Ampcode";
  if (runtimeId === "goose") return "Block";
  if (runtimeId === "deepseek") return "DeepSeek";
  if (runtimeId === "mistralai" || runtimeId === "mistral") return "Mistral AI";
  return "CLI";
}
