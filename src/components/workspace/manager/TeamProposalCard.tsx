import { useState } from "react";
import { AlertIcon, ChevronIcon, RouteIcon } from "../../Icons";
import type { ProposalCard } from "../../../workspace/conversation";

type TeamProposalCardProps = {
  card: ProposalCard;
  acknowledged: boolean;
  busy: boolean;
  blockers: string[];
  onAcknowledge: (value: boolean) => void;
  onApprove: () => void;
  onEditPlan: () => void;
  onFewerAgents: () => void;
  onChangeRuntime: () => void;
  onAsk: () => void;
  onCancel: () => void;
  planningOnly?: boolean;
};

/**
 * The plan, inline in the conversation.
 *
 * Compact by default: the team, why it is that size, and what it will cost.
 * The generated prompts are real work product and are long, so they live behind
 * a disclosure rather than burying the decision the user is actually making.
 */
export function TeamProposalCard({
  card,
  acknowledged,
  busy,
  blockers,
  onAcknowledge,
  onApprove,
  onEditPlan,
  onFewerAgents,
  onChangeRuntime,
  onAsk,
  onCancel,
  planningOnly = false,
}: TeamProposalCardProps) {
  const [openPrompt, setOpenPrompt] = useState<string | null>(null);
  const [openRow, setOpenRow] = useState<string | null>(
    card.agents.length === 1 ? card.agents[0].task.id : null,
  );

  return (
    <section className="mcv__proposal" aria-label="Proposed team">
      <header className="mcv__proposal-head">
        <div>
          <p className="mcv__proposal-eyebrow">Recommended team</p>
          <h3 className="mcv__proposal-count">
            {card.agentCount} agent{card.agentCount === 1 ? "" : "s"}
          </h3>
        </div>
        <span className="mcv__spacer" />
        {!planningOnly && card.unusedTerminals > 0 ? (
          <span className="mcv__chip mcv__chip--quiet">
            {card.unusedTerminals} terminal
            {card.unusedTerminals === 1 ? "" : "s"} left idle
          </span>
        ) : null}
      </header>

      {card.reasons.length > 0 ? (
        <ul className="mcv__reasons">
          {card.reasons.map((reason) => (
            <li key={reason}>{reason}</li>
          ))}
        </ul>
      ) : null}

      <ol className="mcv__agents">
        {card.agents.map((agent) => {
          const open = openRow === agent.task.id;
          return (
            <li key={agent.task.id} className="mcv__agent">
              <button
                type="button"
                className="mcv__agent-head"
                aria-expanded={open}
                onClick={() => setOpenRow(open ? null : agent.task.id)}
              >
                <ChevronIcon size={12} open={open} />
                <span className="mcv__agent-title">{agent.task.title}</span>
                <span className="mcv__spacer" />
                <span className="mcv__chip mcv__chip--role">{agent.roleLabel}</span>
              </button>

              <div className="mcv__agent-meta">
                <span className="mcv__chip">{agent.runtimeLabel}</span>
                <span className="mcv__chip">{agent.modelLabel}</span>
                {agent.effortLabel !== null ? (
                  <span className="mcv__chip">{agent.effortLabel}</span>
                ) : null}
                {!planningOnly ? (
                  <span className="mcv__chip mcv__chip--quiet">
                    {agent.terminalLabel}
                  </span>
                ) : null}
              </div>

              {open ? (
                <div className="mcv__agent-detail">
                  <p className="mcv__label">Task</p>
                  <p className="mcv__detail-text">{agent.task.objective}</p>

                  <p className="mcv__waits">
                    <RouteIcon size={12} />
                    {agent.dependsOn.length === 0
                      ? planningOnly
                        ? "Ready first after workspace preparation and launch."
                        : "Starts as soon as you approve."
                      : `${planningOnly ? "Planned after" : "Runs after"} ${agent.dependsOn.join(", ")}.`}
                  </p>

                  <p className="mcv__label">Acceptance criteria</p>
                  <ul className="mcv__list">
                    {agent.task.acceptanceCriteria.map((criterion) => (
                      <li key={criterion}>{criterion}</li>
                    ))}
                  </ul>

                  <button
                    type="button"
                    className="mcv__link"
                    aria-expanded={openPrompt === agent.task.id}
                    onClick={() =>
                      setOpenPrompt(
                        openPrompt === agent.task.id ? null : agent.task.id,
                      )
                    }
                  >
                    {openPrompt === agent.task.id ? "Hide prompt" : "View prompt"}
                  </button>

                  {openPrompt === agent.task.id ? (
                    <>
                      <pre className="mcv__code mcv__code--prompt">
                        <code>{agent.task.generatedPrompt}</code>
                      </pre>
                      <p className="mcv__quiet">
                        Prompt check: {agent.task.promptQuality.score} / 100.
                        {planningOnly
                          ? " Saved exactly; launch submits it only after workspace preparation."
                          : " FlagForge AI sends this for you — you never copy it."}
                      </p>
                    </>
                  ) : null}
                </div>
              ) : null}
            </li>
          );
        })}
      </ol>

      {/* Terminal creation is never a surprise: what approving does to the
          workspace is spelled out before the button is pressed. */}
      {card.willDo.length > 0 ? (
        <div className="mcv__will-do">
          <p className="mcv__label">This plan will</p>
          <ul className="mcv__list">
            {card.willDo.map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
        </div>
      ) : null}

      {card.capacityProblem !== null ? (
        <p className="mcv__warn">
          <AlertIcon size={12} />
          {card.capacityProblem}
        </p>
      ) : null}

      {card.verificationPlan.length > 0 ? (
        <details className="mcv__details">
          <summary>How this will be verified</summary>
          <ul className="mcv__list">
            {card.verificationPlan.map((entry) => (
              <li key={entry}>{entry}</li>
            ))}
          </ul>
        </details>
      ) : null}

      {card.sharedFolderNotes.map((note) => (
        <p key={note} className="mcv__warn">
          <AlertIcon size={12} />
          {note}
        </p>
      ))}

      <p className="mcv__quiet">{card.usageNote}</p>
      <p className="mcv__quiet">
        {planningOnly
          ? "Approval saves this exact version. Next, prepare isolated workspaces and launch visible agents; approval alone starts nothing."
          : "Each CLI asks you for its own permissions in its own terminal. FlagForge AI never answers one for you, and never calls work done because a process exited."}
      </p>

      {card.requiresAcknowledgement && !planningOnly ? (
        <label className="mcv__ack">
          <input
            type="checkbox"
            checked={acknowledged}
            onChange={(event) => onAcknowledge(event.currentTarget.checked)}
          />
          <span>
            I understand these agents share one project folder, that FlagForge AI
            does not isolate them, and that it will not merge their changes.
          </span>
        </label>
      ) : null}

      {blockers.length > 0 ? (
        <ul className="mcv__blockers">
          {blockers.map((blocker) => (
            <li key={blocker}>
              <AlertIcon size={12} />
              {blocker}
            </li>
          ))}
        </ul>
      ) : null}

      <div className="mcv__proposal-actions">
        <button
          type="button"
          className="mcv__primary"
          disabled={busy || blockers.length > 0 || card.capacityProblem !== null}
          onClick={onApprove}
        >
          {planningOnly ? "Approve plan" : "Approve and run"}
        </button>
        <button type="button" className="mcv__secondary" onClick={onEditPlan}>
          Edit plan
        </button>
        <button type="button" className="mcv__secondary" onClick={onFewerAgents}>
          Use fewer agents
        </button>
        <button type="button" className="mcv__secondary" onClick={onChangeRuntime}>
          Change runtime
        </button>
        <button type="button" className="mcv__secondary" onClick={onAsk}>
          Ask a question
        </button>
        <span className="mcv__spacer" />
        <button type="button" className="mcv__secondary" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </section>
  );
}
