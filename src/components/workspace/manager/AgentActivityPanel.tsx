import { useState } from "react";
import { CloseIcon, TerminalIcon } from "../../Icons";
import { ACTIVITY_LABELS, type ActivityRow } from "../../../workspace/conversation";

type AgentActivityPanelProps = {
  rows: ActivityRow[];
  /** Collapsed into a drawer at narrow widths; the same list either way. */
  drawer: boolean;
  onClose: () => void;
  onOpenTerminal: (terminalConfigurationId: string) => void;
  onStop: (row: ActivityRow) => void;
  /** Re-runs allocation, launch and submission for one assignment. */
  onRetry: (row: ActivityRow) => void;
  /** One person's judgement on one criterion FlagForge AI cannot check itself. */
  onConfirmCriterion: (
    criterionId: string,
    confirmed: boolean,
    note: string | null,
  ) => void;
};

/**
 * What is really happening, agent by agent.
 *
 * Every state here came from Rust. There is deliberately no bar and no
 * percentage: FlagForge AI knows which stage a session reached and does not know
 * how far through a model is, and a made-up number would be the most misleading
 * thing on the screen.
 */
export function AgentActivityPanel({
  rows,
  drawer,
  onClose,
  onOpenTerminal,
  onStop,
  onRetry,
  onConfirmCriterion,
}: AgentActivityPanelProps) {
  // Keyed by criterion id, so a note typed against one check can never be
  // attached to another.
  const [notes, setNotes] = useState<Record<string, string>>({});

  return (
    <aside
      className="mcv__activity"
      data-drawer={drawer}
      aria-label="Agent activity"
    >
      <header className="mcv__activity-head">
        <h2 className="mcv__activity-title">Agent activity</h2>
        <span className="mcv__spacer" />
        <button
          type="button"
          className="mcv__icon-btn"
          aria-label="Hide agent activity"
          onClick={onClose}
        >
          <CloseIcon size={13} />
        </button>
      </header>

      {rows.length === 0 ? (
        <p className="mcv__quiet mcv__activity-empty">
          Nothing is running. Agents appear here once you approve a plan.
        </p>
      ) : (
        <ul className="mcv__activity-list">
          {rows.map((row) => (
            <li key={row.id} className="mcv__activity-row" data-state={row.state}>
              <div className="mcv__activity-line">
                <span className="mcv__dot" aria-hidden="true" />
                <span className="mcv__activity-name">{row.title}</span>
                <span className="mcv__spacer" />
                <span className="mcv__activity-state">
                  {ACTIVITY_LABELS[row.state]}
                </span>
              </div>

              <p className="mcv__activity-task">{row.task}</p>

              <div className="mcv__activity-meta">
                <span className="mcv__chip mcv__chip--role">{row.roleLabel}</span>
                <span className="mcv__chip">{row.runtimeLabel}</span>
                <span className="mcv__chip">{row.modelLabel}</span>
                <span className="mcv__chip mcv__chip--quiet">
                  {row.terminalLabel}
                </span>
                {row.promptVersion > 0 ? (
                  <span className="mcv__chip mcv__chip--quiet">
                    Prompt v{row.promptVersion}
                  </span>
                ) : null}
              </div>

              <p className="mcv__activity-detail">{row.detail}</p>
              {row.allocationNote !== null ? (
                <p className="mcv__activity-detail">{row.allocationNote}</p>
              ) : null}
              {row.submitLabel !== null ? (
                <p className="mcv__activity-detail">{row.submitLabel}</p>
              ) : null}
              {/* The claim and the check, kept visibly apart. */}
              {row.reportLabel !== null ? (
                <p className="mcv__activity-detail">{row.reportLabel}</p>
              ) : null}
              {row.verificationLabel !== "" ? (
                <p className="mcv__activity-detail">{row.verificationLabel}</p>
              ) : null}
              {row.verificationLines.length > 0 ? (
                <ul className="mcv__list">
                  {row.verificationLines.map((line) => (
                    <li key={line}>{line}</li>
                  ))}
                </ul>
              ) : null}

              {/* A criterion nothing can run: it is decided by the person
                  looking at it, one criterion at a time. Confirming one never
                  touches any of the others. */}
              {row.awaitingConfirmation.map((check) => (
                <div key={check.id} className="mcv__confirm">
                  <p className="mcv__label">Needs your eyes</p>
                  <p className="mcv__detail-text">{check.command}</p>
                  <label className="mcv__confirm-note">
                    <span className="mcv__quiet">Note (optional)</span>
                    <input
                      type="text"
                      value={notes[check.criterionId] ?? ""}
                      onChange={(event) =>
                        setNotes((current) => ({
                          ...current,
                          [check.criterionId]: event.currentTarget.value,
                        }))
                      }
                    />
                  </label>
                  <div className="mcv__activity-actions">
                    <button
                      type="button"
                      className="mcv__primary mcv__primary--small"
                      onClick={() =>
                        onConfirmCriterion(
                          check.criterionId,
                          true,
                          notes[check.criterionId]?.trim() || null,
                        )
                      }
                    >
                      Confirm
                    </button>
                    <button
                      type="button"
                      className="mcv__secondary mcv__secondary--tiny"
                      onClick={() =>
                        onConfirmCriterion(
                          check.criterionId,
                          false,
                          notes[check.criterionId]?.trim() || null,
                        )
                      }
                    >
                      Reject
                    </button>
                  </div>
                </div>
              ))}

              {row.confirmationHistory.length > 0 ? (
                <details className="mcv__details">
                  <summary>
                    What you decided ({row.confirmationHistory.length})
                  </summary>
                  <ul className="mcv__list">
                    {row.confirmationHistory.map((check) => (
                      <li key={check.id}>
                        {check.status === "passed" ? "Confirmed" : "Rejected"} —{" "}
                        {check.command}
                        {check.note === null ? "" : ` · ${check.note}`}
                      </li>
                    ))}
                  </ul>
                </details>
              ) : null}

              <div className="mcv__activity-actions">
                {row.terminalConfigurationId !== null ? (
                  <button
                    type="button"
                    className="mcv__secondary mcv__secondary--tiny"
                    onClick={() =>
                      onOpenTerminal(row.terminalConfigurationId as string)
                    }
                  >
                    <TerminalIcon size={11} />
                    Open terminal
                  </button>
                ) : null}
                {/* Worker instructions are never hidden: the exact text that
                    was pasted into that terminal is one click away. */}
                {row.prompt !== null ? (
                  <details className="mcv__details">
                    <summary>View prompt (v{row.promptVersion})</summary>
                    <pre className="mcv__code mcv__code--prompt">
                      <code>{row.prompt}</code>
                    </pre>
                  </details>
                ) : null}
                {row.canRetry ? (
                  <button
                    type="button"
                    className="mcv__secondary mcv__secondary--tiny"
                    onClick={() => onRetry(row)}
                  >
                    Retry
                  </button>
                ) : null}
                {row.canStop ? (
                  <button
                    type="button"
                    className="mcv__secondary mcv__secondary--tiny"
                    onClick={() => onStop(row)}
                  >
                    Stop session
                  </button>
                ) : null}
              </div>
            </li>
          ))}
        </ul>
      )}
    </aside>
  );
}
