import { PlusIcon, TrashIcon } from "../Icons";
import { AgentAvatar } from "../AgentAvatar";
import { ProductSidebar } from "../shell/ProductSidebar";
import type { AgentRecord } from "../../workspace/agentChats";
import type { Plan } from "../../types";

type AgentSidebarProps = {
  /** Every created agent, oldest first. */
  agents: AgentRecord[];
  /** The agent ids with a chat running right now, so rows report life. */
  liveIds: ReadonlySet<string>;
  /** The agent whose workspace is open, if any. */
  activeId: string | null;
  onSelect: (id: string) => void;
  /** Opens the agent setup flow — the plus and the empty state's door. */
  onNew: () => void;
  onDelete: (agent: AgentRecord) => void;
  collapsed: boolean;
  hidden: boolean;
  settingsOpen: boolean;
  onOpenSettings: () => void;
  onOpenAccount: () => void;
  activeNav?:
    | "release"
    | "dashboard"
    | "updates"
    | "routines"
    | "remote"
    | "plugins"
    | "skills"
    | null;
  onOpenDashboard?: () => void;
  onOpenUpdates?: () => void;
  onOpenRelease?: () => void;
  onOpenSkills: () => void;
  onOpenPlugins: () => void;
  onOpenRoutines: () => void;
  onOpenRemoteAccess: () => void;
  account: { name: string; plan: Plan | null };
};

/**
 * The Agent product's sidebar: the agents you have created.
 *
 * An agent is made once, in the setup flow the plus opens, and from then on
 * it is a row here — the thing you return to, with its own chats inside.
 * With nothing created yet the sidebar says so plainly and offers the one
 * action that changes it.
 */
export function AgentSidebar({
  agents,
  liveIds,
  activeId,
  onSelect,
  onNew,
  onDelete,
  collapsed,
  hidden,
  settingsOpen,
  onOpenSettings,
  onOpenAccount,
  activeNav,
  onOpenDashboard,
  onOpenUpdates,
  onOpenRelease,
  onOpenSkills,
  onOpenPlugins,
  onOpenRoutines,
  onOpenRemoteAccess,
  account,
}: AgentSidebarProps) {
  return (
    <ProductSidebar
      heading="Agents"
      count={agents.length}
      newItemLabel="Create agent"
      onNew={onNew}
      collapsed={collapsed}
      hidden={hidden}
      settingsOpen={settingsOpen}
      onOpenSettings={onOpenSettings}
      onOpenAccount={onOpenAccount}
      activeNav={activeNav}
      onOpenDashboard={onOpenDashboard}
      onOpenUpdates={onOpenUpdates}
      onOpenRelease={onOpenRelease}
      onOpenSkills={onOpenSkills}
      onOpenPlugins={onOpenPlugins}
      onOpenRoutines={onOpenRoutines}
      onOpenRemoteAccess={onOpenRemoteAccess}
      account={account}
    >
      {agents.length === 0 ? (
        <div className="wside__empty">
          <p className="wside__empty-title">No agents yet</p>
          <p className="wside__empty-text">
            Create an agent to put a coding CLI to work.
          </p>
          <button type="button" className="wside__empty-btn" onClick={onNew}>
            <PlusIcon size={13} />
            Create Agent
          </button>
        </div>
      ) : (
        <ul className="wside__workspaces">
          {agents.map((agent) => {
            const live = liveIds.has(agent.id);
            return (
              <li key={agent.id} className="wside__workspace">
                <div className="wside__tree-row">
                  <span className="wside__chevron-placeholder" aria-hidden="true" />
                  <button
                    type="button"
                    className="wside__workspace-btn wside__workspace-btn--agent"
                    data-selected={agent.id === activeId}
                    data-live={live}
                    data-initial={agent.name.slice(0, 1).toUpperCase()}
                    aria-current={agent.id === activeId ? "page" : undefined}
                    aria-label={agent.name}
                    title={agent.name}
                    onClick={() => onSelect(agent.id)}
                  >
                    <span className="wside__workspace-name">
                      <span
                        className="wside__pulse"
                        data-state={live ? "running" : "idle"}
                        aria-hidden="true"
                      />
                      <span className="wside__workspace-mark" aria-hidden="true">
                        <AgentAvatar identity={agent.id} personaId={agent.personaId} size={28} />
                      </span>
                      <span className="wside__workspace-text">{agent.name}</span>
                    </span>
                  </button>
                  <span className="wside__workspace-tools">
                    <button
                      type="button"
                      className="wside__workspace-remove"
                      aria-label={`Delete the ${agent.name} agent`}
                      title="Delete this agent and its chats. Running sessions keep going until you stop them."
                      onClick={() => onDelete(agent)}
                    >
                      <TrashIcon size={12} />
                    </button>
                  </span>
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </ProductSidebar>
  );
}
