import { PlusIcon, ShieldCheckIcon, TrashIcon } from "../Icons";
import { ProductSidebar } from "../shell/ProductSidebar";
import { relativeAge } from "../../workspace/evidence";
import { isRunningWorkspace, reportableLaunchScore } from "../../workspace/proofcheck2";
import type { Plan, ProofCheckWorkspace } from "../../types";

type CheckSidebarProps = {
  /** `null` while the first load is still answering. */
  workspaces: ProofCheckWorkspace[] | null;
  /** The workspace whose detail is on screen, if any. */
  selectedId: string | null;
  onSelect: (id: string) => void;
  /** Starts the Check setup: name plus project directory. */
  onNew: () => void;
  onDelete?: (workspace: ProofCheckWorkspace) => void;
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
 * The most recent fully completed scan's launch score, for a one-figure glance
 * in the rail. An incomplete scan cannot replace a supported score.
 */
function lastCompletedScore(workspace: ProofCheckWorkspace): number | null {
  let best: ProofCheckWorkspace["scans"][number] | null = null;
  for (const scan of workspace.scans) {
    if (reportableLaunchScore(scan) === null) continue;
    if (best === null || scan.startedAt > best.startedAt) best = scan;
  }
  return best === null ? null : reportableLaunchScore(best);
}

/**
 * ProofCheck's sidebar: the workspaces it remembers, under its own word.
 *
 * A check workspace is a folder plus every scan run against it, so the row
 * carries the one fact worth seeing from outside — whether a scan is running,
 * and what the last one scored. The directory it points at is the second
 * line, because two folders checked side by side are told apart by path
 * before name.
 */
export function CheckSidebar({
  workspaces,
  selectedId,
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
}: CheckSidebarProps) {
  const list = workspaces ?? [];
  return (
    <ProductSidebar
      heading="Workspaces"
      count={list.length}
      newItemLabel="New ProofCheck workspace"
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
      {workspaces !== null && list.length === 0 ? (
        <div className="wside__empty wside__empty--check">
          <div className="wside__empty-badge" aria-hidden="true">
            <ShieldCheckIcon size={20} />
          </div>
          <p className="wside__empty-title">No workspaces</p>
          <p className="wside__empty-text">
            Select a project folder to run pre-launch verification.
          </p>
          <button
            type="button"
            className="wside__empty-btn wside__empty-btn--purple"
            onClick={onNew}
          >
            <PlusIcon size={13} />
            New Workspace
          </button>
        </div>
      ) : (
        <ul className="wside__workspaces">
          {list.map((workspace) => {
            const running = isRunningWorkspace(workspace);
            const score = lastCompletedScore(workspace);
            return (
              <li key={workspace.id} className="wside__workspace">
                <div className="wside__tree-row">
                  <span className="wside__chevron-placeholder" aria-hidden="true" />
                  <button
                    type="button"
                    className="wside__workspace-btn wside__workspace-btn--check"
                    data-selected={workspace.id === selectedId}
                    data-live={running}
                    data-initial={workspace.name.slice(0, 1).toUpperCase()}
                    aria-current={workspace.id === selectedId ? "page" : undefined}
                    title={`${workspace.name}\n${workspace.projectDir}`}
                    onClick={() => onSelect(workspace.id)}
                  >
                    <span className="wside__workspace-body">
                      <span className="wside__workspace-name">
                        <span
                          className="wside__pulse"
                          data-state={running ? "running" : "idle"}
                          aria-hidden="true"
                        />
                        <span className="wside__workspace-mark" aria-hidden="true">
                          <ShieldCheckIcon size={12} />
                        </span>
                        <span className="wside__workspace-text">{workspace.name}</span>
                        {score !== null ? (
                          <span
                            className="wside__count"
                            title={`Launch score ${score}/100`}
                          >
                            {score}
                          </span>
                        ) : null}
                      </span>
                      {!collapsed ? (
                        <span className="wside__workspace-sub">
                          <span
                            className="wside__workspace-dir"
                            title={workspace.projectDir}
                          >
                            {workspace.projectDir}
                          </span>
                          {workspace.lastScanAt !== null ? (
                            <span className="wside__workspace-time">
                              · {relativeAge(Date.now(), Math.floor(workspace.lastScanAt / 1000))}
                            </span>
                          ) : null}
                        </span>
                      ) : null}
                    </span>
                  </button>
                  {onDelete ? (
                    <span className="wside__workspace-tools">
                      <button
                        type="button"
                        className="wside__workspace-remove"
                        aria-label={`Delete the ${workspace.name} workspace`}
                        title="Delete this ProofCheck workspace. The project directory is not touched."
                        onClick={(event) => {
                          event.stopPropagation();
                          onDelete(workspace);
                        }}
                      >
                        <TrashIcon size={12} />
                      </button>
                    </span>
                  ) : null}
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </ProductSidebar>
  );
}
