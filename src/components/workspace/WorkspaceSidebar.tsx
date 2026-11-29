import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ChevronIcon,
  FolderIcon,
  PlusIcon,
  RenameIcon,
  SwarmIcon,
  TrashIcon,
} from "../Icons";
import { Mark } from "../Mark";
import { ProductSidebar } from "../shell/ProductSidebar";
import {
  workspaceActivityLabel,
  type WorkspaceActivity,
} from "../../workspace/activity";
import { displayWorkspaceName } from "../../workspace/workspaceName";

import type {
  Plan,
  ProjectRecord,
  RuntimeDetection,
  WorkspaceConfiguration,
} from "../../types";

const IDLE: WorkspaceActivity = { terminals: 0, live: 0, runtimeNames: [] };

/** Where the tree's expand/collapse choices live between launches. */
const EXPANDED_KEY = "proofstack.sidebar.tree-expanded";

/** Prefix marking a directory node's key, so it can never collide with a workspace id. */
const DIR_KEY_PREFIX = "dir:";

function readExpanded(): Set<string> {
  try {
    const raw = window.localStorage.getItem(EXPANDED_KEY);
    if (raw === null) return new Set();
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return new Set();
    return new Set(
      parsed.filter((id): id is string => typeof id === "string"),
    );
  } catch {
    return new Set();
  }
}

function writeExpanded(ids: ReadonlySet<string>): void {
  window.localStorage.setItem(EXPANDED_KEY, JSON.stringify([...ids]));
}

/** One directory node: a project and the workspaces saved inside it. */
interface DirectoryGroup {
  /** The project id, used as the stable key for the node. */
  id: string;
  /** The folder name the user picked, e.g. "proofstack web". */
  name: string;
  workspaces: WorkspaceConfiguration[];
}

type WorkspaceSidebarProps = {
  /**
   * This product's saved workspaces only — ProofSpace's or ProofSwarm's,
   * never both. Each product's sidebar lists its own kind; the other kind
   * is one tab away, listed there.
   */
  configurations: WorkspaceConfiguration[];
  /** The recorded projects, used to name each directory node. */
  projects: ProjectRecord[];
  /** The id of the workspace currently open, if any. */
  currentId: string | null;
  /** True while the Settings surface owns the window. */
  settingsOpen: boolean;
  /**
   * What each workspace is doing right now, keyed by workspace id — including
   * the ones that are not on screen. Counted from real sessions.
   */
  activity: Record<string, WorkspaceActivity>;
  /** The word above the list: "Workspaces" or "Swarms". */
  heading: string;
  /** Names the thing the plus makes, for the tooltip and the screen reader. */
  newItemLabel: string;
  /** The empty state's words, in this product's own vocabulary. */
  emptyTitle: string;
  emptyText: string;
  emptyActionLabel: string;
  runtimes: RuntimeDetection[] | null;
  collapsed: boolean;
  hidden: boolean;
  /** Starts this product's setup flow. */
  onNewWorkspace: () => void;
  /** Routes by the entry's own `productMode`, so one row type opens both. */
  onOpenWorkspace: (configuration: WorkspaceConfiguration) => void;
  onDeleteWorkspace: (configuration: WorkspaceConfiguration) => void;
  onRenameWorkspace: (configuration: WorkspaceConfiguration, name: string) => void;
  onOpenSettings: () => void;
  /** Opens the account page: who is signed in, on what plan, sign out. */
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
  /** Routes to Routines, the scheduled verified runs. */
  onOpenRoutines: () => void;
  onOpenRemoteAccess: () => void;
  account: { name: string; plan: Plan | null };
};

type RowProps = {
  configuration: WorkspaceConfiguration;
  /** The name this row shows — the user's own, or one read off its agents. */
  displayName: string;
  state: WorkspaceActivity;
  selected: boolean;
  /** Marks a swarm row, which the rail shows with the swarm mark. */
  swarm: boolean;
  onOpen: () => void;
  onDelete: () => void;
  onRename: (name: string) => void;
};

/**
 * One saved workspace: what it is, what it is doing, and the two things that
 * can be done to it without opening it.
 *
 * Renaming happens in place rather than in a dialog. The name is the only
 * field, the row is where it is read, and a modal for one text input is a
 * modal for nothing.
 */
function WorkspaceRow({
  configuration,
  displayName,
  state,
  selected,
  swarm,
  onOpen,
  onDelete,
  onRename,
}: RowProps) {
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(configuration.name);
  const input = useRef<HTMLInputElement>(null);
  const running = workspaceActivityLabel(state);
  useEffect(() => {
    if (editing) input.current?.select();
  }, [editing]);

  const commit = () => {
    setEditing(false);
    const wanted = name.trim();
    // An empty name or an unchanged one is a cancel, not a rename: Rust would
    // refuse the first and the second would be a write that changes nothing.
    if (wanted.length === 0 || wanted === configuration.name) {
      setName(configuration.name);
      return;
    }
    onRename(wanted);
  };

  if (editing) {
    return (
      <li className="wside__workspace">
        <input
          ref={input}
          className="wside__rename"
          value={name}
          aria-label={`Rename ${displayName}`}
          onChange={(event) => setName(event.currentTarget.value)}
          onBlur={commit}
          onKeyDown={(event) => {
            if (event.key === "Enter") commit();
            if (event.key === "Escape") {
              setName(configuration.name);
              setEditing(false);
            }
          }}
        />
      </li>
    );
  }

  return (
    <li className="wside__workspace">
      <div className="wside__tree-row">
        <span className="wside__chevron-placeholder" aria-hidden="true" />
        <button
          type="button"
          className="wside__workspace-btn"
          data-selected={selected}
          data-live={state.live > 0}
          data-swarm={swarm}
          // What the icon rail shows in place of the name.
          data-initial={displayName.slice(0, 1).toUpperCase()}
          aria-current={selected ? "page" : undefined}
          title={displayName}
          onClick={onOpen}
          onDoubleClick={() => setEditing(true)}
        >
          <span className="wside__workspace-name">
            {/* The dot leads the row, so a glance down the list reads every
                live workspace at the same offset. It is always drawn and only
                *shown* when something runs, keeping idle names aligned. */}
            <span
              className="wside__pulse"
              data-state={state.live > 0 ? "running" : "idle"}
              aria-hidden="true"
            />
            {/* A folder for a ProofSpace row, the swarm mark for a swarm: the
                folder is the one glyph that already reads as "a place with
                things in it" in this shell. */}
            {swarm ? (
              <span className="wside__workspace-mark" aria-hidden="true">
                <SwarmIcon size={11} />
              </span>
            ) : (
              <span className="wside__workspace-folder" aria-hidden="true">
                <FolderIcon size={11} />
              </span>
            )}
            <span className="wside__workspace-text">{displayName}</span>
            {/* One number, flush right: how many terminals are running. The
                full story stays in the tooltip. */}
            {state.live > 0 ? (
              <span className="wside__count" title={running ?? undefined}>
                {state.live}
              </span>
            ) : null}
          </span>
        </button>
        <span className="wside__workspace-tools">
          <button
            type="button"
            className="wside__workspace-remove"
            aria-label={`Rename the ${displayName} workspace`}
            title="Rename"
            onClick={() => setEditing(true)}
          >
            <RenameIcon size={12} />
          </button>
          <button
            type="button"
            className="wside__workspace-remove"
            aria-label={`Delete the ${displayName} workspace`}
            title="Delete this saved workspace. The project folder is not touched."
            onClick={onDelete}
          >
            <TrashIcon size={12} />
          </button>
        </span>
      </div>
    </li>
  );
}

/**
 * The ProofSpace and ProofSwarm sidebars: the same tree, each product's own
 * records under its own word.
 *
 * Just the workspaces that exist, filed under the directory they belong to,
 * and a way to create another. Nothing here blocks navigation: a workspace
 * with live sessions can be left, and it keeps running while you are
 * elsewhere — the rows say so rather than hiding it.
 *
 * The tree is directory → workspace. Terminals stay inside the workspace
 * surface, where their controls and output belong.
 */
export function WorkspaceSidebar({
  configurations,
  projects,
  currentId,
  activity,
  settingsOpen,
  heading,
  newItemLabel,
  emptyTitle,
  emptyText,
  emptyActionLabel,
  runtimes,
  collapsed,
  hidden,
  onNewWorkspace,
  onOpenWorkspace,
  onDeleteWorkspace,
  onRenameWorkspace,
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
}: WorkspaceSidebarProps) {
  // Which directories have their workspaces showing. Persisted per launch, so
  // an expanded tree is not a surprise waiting on the user every time the app
  // opens.
  const [expanded, setExpanded] = useState<Set<string>>(readExpanded);
  useEffect(() => {
    writeExpanded(expanded);
  }, [expanded]);

  const toggleExpanded = useCallback((key: string) => {
    setExpanded((current) => {
      const next = new Set(current);
      if (next.has(key)) {
        next.delete(key);
      } else {
        next.add(key);
      }
      return next;
    });
  }, []);

  // The name each workspace shows, resolved once. A user's own name is kept;
  // a suggested one is read off the workspace's agent mix.
  const displayNames = useMemo(() => {
    const map = new Map<string, string>();
    for (const configuration of configurations) {
      map.set(
        configuration.id,
        displayWorkspaceName(configuration, runtimes),
      );
    }
    return map;
  }, [configurations, runtimes]);

  // Directories, in name order, each holding the workspaces that belong to it.
  const groups = useMemo<DirectoryGroup[]>(() => {
    const byProject = new Map<string, WorkspaceConfiguration[]>();
    for (const configuration of configurations) {
      const list = byProject.get(configuration.projectId) ?? [];
      list.push(configuration);
      byProject.set(configuration.projectId, list);
    }
    const projectName = new Map(
      projects.map((project) => [project.id, project.name]),
    );
    return [...byProject.entries()]
      .map(([id, workspaces]) => ({
        id,
        name: projectName.get(id) ?? "Unknown folder",
        workspaces,
      }))
      .sort((a, b) => a.name.localeCompare(b.name));
  }, [configurations, projects]);

  // The directory that owns the current workspace is opened for you.
  useEffect(() => {
    if (currentId === null) return;
    setExpanded((current) => {
      const owner = configurations.find(
        (configuration) => configuration.id === currentId,
      );
      if (owner === undefined) return current;
      const key = `${DIR_KEY_PREFIX}${owner.projectId}`;
      return current.has(key) ? current : new Set(current).add(key);
    });
  }, [currentId, configurations]);

  return (
    <ProductSidebar
      heading={heading}
      count={configurations.length}
      newItemLabel={newItemLabel}
      onNew={onNewWorkspace}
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
      {configurations.length > 0 ? (
        collapsed ? (
          <ul className="wside__workspaces">
            {configurations.map((configuration) => (
              <WorkspaceRow
                key={configuration.id}
                configuration={configuration}
                displayName={displayNames.get(configuration.id) ?? configuration.name}
                state={activity[configuration.id] ?? IDLE}
                selected={configuration.id === currentId}
                swarm={configuration.productMode === "proofswarm"}
                onOpen={() => onOpenWorkspace(configuration)}
                onDelete={() => onDeleteWorkspace(configuration)}
                onRename={(name) => onRenameWorkspace(configuration, name)}
              />
            ))}
          </ul>
        ) : (
          <ul className="wside__workspaces">
            {groups.map((group) => {
              const key = `${DIR_KEY_PREFIX}${group.id}`;
              const open = expanded.has(key);
              const active = group.workspaces.some(
                (configuration) => configuration.id === currentId,
              );
              // The directory speaks for everything under it: one number,
              // every terminal its workspaces are running right now.
              const liveInGroup = group.workspaces.reduce(
                (total, configuration) =>
                  total + (activity[configuration.id]?.live ?? 0),
                0,
              );
              return (
                <li key={key} className="wside__dir">
                  <div className="wside__tree-row wside__project-row">
                    <button
                      type="button"
                      className="wside__chevron"
                      aria-expanded={open}
                      aria-label={open ? `Collapse ${group.name}` : `Expand ${group.name}`}
                      title={open ? `Collapse ${group.name}` : `Show ${group.name}'s workspaces`}
                      onClick={() => toggleExpanded(key)}
                    >
                      <ChevronIcon size={11} open={open} />
                    </button>
                    <button
                      type="button"
                      className="wside__project-btn"
                      data-active={active}
                      aria-expanded={open}
                      title={
                        liveInGroup > 0
                          ? `${liveInGroup} running in ${group.name}`
                          : group.name
                      }
                      onClick={() => toggleExpanded(key)}
                    >
                      <span className="wside__project-folder" aria-hidden="true">
                        <FolderIcon size={11} />
                      </span>
                      <span className="wside__project-name">{group.name}</span>
                      {liveInGroup > 0 ? (
                        <span className="wside__count">{liveInGroup}</span>
                      ) : null}
                    </button>
                  </div>
                  {open ? (
                    <ul className="wside__dir-workspaces">
                      {group.workspaces.map((configuration) => (
                        <WorkspaceRow
                          key={configuration.id}
                          configuration={configuration}
                          displayName={displayNames.get(configuration.id) ?? configuration.name}
                          state={activity[configuration.id] ?? IDLE}
                          selected={configuration.id === currentId}
                          swarm={configuration.productMode === "proofswarm"}
                          onOpen={() => onOpenWorkspace(configuration)}
                          onDelete={() => onDeleteWorkspace(configuration)}
                          onRename={(name) => onRenameWorkspace(configuration, name)}
                        />
                      ))}
                    </ul>
                  ) : null}
                </li>
              );
            })}
          </ul>
        )
      ) : (
        /* The only place the named button survives: with nothing to list,
           the empty space is the affordance and a bare plus would not say
           what it makes. */
        <div className="wside__empty">
          {/* The glyph at 20%, large, as the illustration. */}
          <Mark size={40} className="wside__empty-mark" />
          <p className="wside__empty-title">{emptyTitle}</p>
          <p className="wside__empty-text">{emptyText}</p>
          <button
            type="button"
            className="wside__empty-btn"
            onClick={onNewWorkspace}
          >
            <PlusIcon size={13} />
            {emptyActionLabel}
          </button>
        </div>
      )}
    </ProductSidebar>
  );
}
