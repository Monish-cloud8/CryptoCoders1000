import { AgentIcon } from "../components/AgentIcon";

type ProofAgentProps = {
  /** True while the agent setup flow is open. */
  composing: boolean;
  onComposingChange: (composing: boolean) => void;
};

/**
 * ProofAgent — the fourth product, still being built.
 *
 * The shell around it is finished: the Agent tab routes here, the sidebar
 * says Agents, and the plus opens this product's own setup surface. What the
 * setup collects, and what a running agent looks like, is the part under
 * construction — the placeholder says so plainly rather than pretending.
 * When the real setup lands it replaces the placeholder's body; the wiring
 * (route, sidebar, plus, state) is already done.
 */
export function ProofAgent({ composing, onComposingChange }: ProofAgentProps) {
  if (composing) {
    return (
      <section className="agent" aria-label="Set up an agent">
        <div className="empty agent__panel">
          <span className="empty__icon">
            <AgentIcon iconKey="custom" size={20} />
          </span>
          <p className="empty__title">Set up your agent</p>
          <p className="empty__description">
            The agent setup is still being built. When it ships, this flow
            walks you through naming an agent, choosing what it can use, and
            putting it to work.
          </p>
          <button
            type="button"
            className="pane-btn"
            onClick={() => onComposingChange(false)}
          >
            Back to agents
          </button>
        </div>
      </section>
    );
  }

  return (
    <section className="agent" aria-label="Agents">
      <div className="empty agent__panel">
        <span className="empty__icon">
          <AgentIcon iconKey="custom" size={20} />
        </span>
        <p className="empty__title">Agents are on the way</p>
        <p className="empty__description">
          One agent, your plugins, your tools. The Agent product is in
          development — check back soon.
        </p>
        <button
          type="button"
          className="pane-btn pane-btn--accent"
          onClick={() => onComposingChange(true)}
        >
          New agent
        </button>
      </div>
    </section>
  );
}
