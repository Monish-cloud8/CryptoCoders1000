import { useCallback, useEffect, useMemo, useState } from "react";
import { SquadWizard } from "../components/proofswarm/SquadWizard";
import { SquadWorkspace } from "../components/proofswarm/SquadWorkspace";
import { clampDockWidth, type DockTab } from "../workspace/layout";
import { runHoldsWorkspace } from "../workspace/swarm";
import type { AgentAttentionKind } from "../workspace/swarm";
import { CodePanel } from "../components/workspace/CodePanel";
import { AgentDashboardPanel } from "../components/workspace/AgentDashboardPanel";
import { WorkspaceDock } from "../components/workspace/WorkspaceDock";
import { useProjectFiles } from "../workspace/useProjectFiles";
import type { RuntimeSessionsApi } from "../workspace/useRuntimeSessions";
import { errorMessage, getSwarmDashboard } from "../lib/api";
import type {
  ProjectRecord,
  RuntimeDetection,
  SquadLaunchSpec,
  SwarmDashboard,
  SwarmAgentRecord,
  RuntimeSessionRecord,
  WorkspaceConfiguration,
} from "../types";

type ProofSwarmProps = {
  projects: ProjectRecord[];
  workspaceConfigurations: WorkspaceConfiguration[];
  project: ProjectRecord | null;
  configuration: WorkspaceConfiguration | null;
  onOpenAgentSession: (session: RuntimeSessionRecord) => void | Promise<void>;
  runtimes: RuntimeDetection[] | null;
  runtime: RuntimeSessionsApi;
  dockOpen: boolean;
  dockTab: DockTab;
  onDockOpenChange: (open: boolean) => void;
  onDockTabChange: (tab: DockTab) => void;
  focusTerminalId: string | null;
  onFocusConsumed: () => void;
  onAgentAttention: (agent: SwarmAgentRecord, kind: AgentAttentionKind) => void;
  /** Every dashboard this view sees, for the shell's notification arming. */
  onDashboard: (workspaceId: string, dashboard: SwarmDashboard) => void;
  /** Which swarm the mounted workspace is advancing itself, or null. */
  onAdvancingChange: (workspaceId: string | null) => void;
  /**
   * Opens the OS picker and records the folder, without opening anything. The
   * wizard uses it to choose the folder the squad will start in, which must not
   * navigate away from a wizard the operator is halfway through.
   */
  onPickFolder: () => Promise<ProjectRecord | null>;
  /** Binds the swarm to its project if it is not bound yet, then starts it. */
  onLaunch: (
    projectId: string,
    spec: SquadLaunchSpec,
  ) => Promise<SwarmDashboard>;
  /** Refreshes the app-level saved copy after launch creates five panes. */
  onWorkspaceChanged: () => void;
  /**
   * Leaves ProofSwarm the way the operator came in — back to whatever was on
   * screen before the tab, the plus, or the sidebar row opened this surface.
   * There is no launcher to return to any more.
   */
  onExit: () => void;
  /** A mission handed in by ProofCheck's "Fix with ProofSwarm", if any. */
  initialMission?: string | null;
};

/**
 * ProofSwarm: a wizard that ends in a running squad, and the squad at work.
 *
 * There are exactly two surfaces, and which one shows is decided by one fact —
 * whether this workspace has a run. A squad is approved by launching it, so
 * nothing sits between the wizard's last screen and five live terminals.
 *
 * Entering ProofSwarm opens the wizard itself. There is no project picker in
 * front of it: the wizard's Directory screen is the picker, and it lists the
 * same recorded projects with the same OS picker beside them. A gate that asked
 * for the folder, then handed over to a wizard that asks for the folder again,
 * was one screen for a question already being asked.
 */
export function ProofSwarm({
  projects,
  workspaceConfigurations,
  project,
  configuration,
  onOpenAgentSession,
  runtimes,
  runtime,
  dockOpen,
  dockTab,
  onDockOpenChange,
  onDockTabChange,
  focusTerminalId,
  onFocusConsumed,
  onAgentAttention,
  onDashboard,
  onAdvancingChange,
  onPickFolder,
  onLaunch,
  onWorkspaceChanged,
  onExit,
  initialMission = null,
}: ProofSwarmProps) {
  const [running, setRunning] = useState<boolean | null>(null);
  const [dashboardError, setDashboardError] = useState<string | null>(null);
  const [dashboardAttempt, setDashboardAttempt] = useState(0);
  const [dockWidth, setDockWidth] = useState(0.42);
  const [dockMaximized, setDockMaximized] = useState(false);
  const files = useProjectFiles(project?.id ?? null);

  const closeDock = useCallback(() => {
    setDockMaximized(false);
    onDockOpenChange(false);
  }, [onDockOpenChange]);

  useEffect(() => {
    setDockMaximized(false);
  }, [configuration?.id]);

  useEffect(() => {
    if (!dockOpen) setDockMaximized(false);
  }, [dockOpen]);

  useEffect(() => {
    if (configuration === null) {
      setRunning(null);
      return;
    }
    let active = true;
    setRunning(null);
    setDashboardError(null);
    void getSwarmDashboard(configuration.id)
      .then((dashboard) => {
        if (active) setRunning(runHoldsWorkspace(dashboard.run));
      })
      .catch((cause: unknown) => {
        if (!active) return;
        // A dashboard that cannot be read is not evidence that no run exists.
        // Keep the launch wizard closed until the persisted state is known, or
        // a transient IPC failure invites a duplicate launch into this config.
        setDashboardError(errorMessage(cause));
      });
    return () => {
      active = false;
    };
  }, [configuration?.id, dashboardAttempt]);

  const { open: openFile } = files;
  const handleOpenFile = useCallback(
    (path: string) => {
      onDockTabChange("code");
      onDockOpenChange(true);
      void openFile(path);
    },
    [onDockOpenChange, onDockTabChange, openFile],
  );

  /**
   * A launch is the one moment the surface changes without a reload, so it
   * switches on the dashboard the command returned rather than on a poll that
   * has not come back yet.
   */
  const handleLaunched = useCallback((dashboard: SwarmDashboard) => {
    if (dashboard.run !== null) {
      setRunning(true);
      onWorkspaceChanged();
    }
  }, [onWorkspaceChanged]);

  const handleDashboard = useCallback(
    (dashboard: SwarmDashboard) => {
      setRunning(runHoldsWorkspace(dashboard.run));
      // Up to the shell as well: notifications live above the routes and need
      // Rust's confirmed preamble-dispatch time from this very dashboard.
      if (configuration !== null) onDashboard(configuration.id, dashboard);
    },
    [configuration, onDashboard],
  );

  const dockTabs = useMemo<ReadonlyArray<DockTab>>(
    () => running === true ? ["dashboard", "code", "browser"] : ["code"],
    [running],
  );
  const activeDockTab = dockTabs.includes(dockTab) ? dockTab : dockTabs[0];
  const dock = (
    <WorkspaceDock
      open={dockOpen}
      tabs={dockTabs}
      tab={activeDockTab}
      width={dockWidth}
      maximized={dockMaximized}
      onTabChange={onDockTabChange}
      onClose={closeDock}
      onResize={(width) => setDockWidth(clampDockWidth(width))}
      onToggleMaximize={() => setDockMaximized((current) => !current)}
    >
      {activeDockTab === "code" ? (
        project === null ? (
          <div className="code__empty">
            <strong>No project selected</strong>
            <p className="code__emptyhint">Choose a folder to browse its files.</p>
          </div>
        ) : (
          <CodePanel files={files} projectName={project.name} />
        )
      ) : null}
      {activeDockTab === "dashboard" ? (
        <AgentDashboardPanel
          projects={projects}
          configurations={workspaceConfigurations}
          runtimes={runtimes}
          visible={dockOpen}
          onOpenSession={onOpenAgentSession}
        />
      ) : null}
    </WorkspaceDock>
  );

  // Nothing is bound yet, so this is a fresh swarm: the wizard opens on its
  // first screen and the workspace is created when Launch is pressed.
  if (project === null || configuration === null) {
    return (
      <div
        className="squad-shell"
        data-dock={dockOpen}
        data-dock-maximized={dockOpen && dockMaximized}
      >
        <div className="squad-shell__surface">
          <SquadWizard
            project={null}
            projects={projects}
            runtimes={runtimes}
            capacity={runtime.capacity}
            onPickFolder={onPickFolder}
            onCancel={onExit}
            onLaunch={onLaunch}
            onLaunched={handleLaunched}
            initialMission={initialMission}
          />
        </div>
        {dock}
      </div>
    );
  }

  if (running === null) {
    return (
      <div
        className="squad-shell"
        data-dock={dockOpen}
        data-dock-maximized={dockOpen && dockMaximized}
      >
        <div className="squad-shell__surface">
          <section className="swarm-workspace">
            <div
              className="squad-loading"
              role={dashboardError === null ? "status" : "alert"}
            >
              {dashboardError === null ? (
                <>
                  <span className="squad-loading__pulse" aria-hidden="true" />
                  Restoring ProofSwarm…
                </>
              ) : (
                <>
                  <p>{dashboardError}</p>
                  <button
                    type="button"
                    onClick={() => setDashboardAttempt((current) => current + 1)}
                  >
                    Retry restoring ProofSwarm
                  </button>
                </>
              )}
            </div>
          </section>
        </div>
        {dock}
      </div>
    );
  }

  // Saved, but never launched: this one is already bound to a project, so its
  // Directory screen may only narrow to a folder inside it.
  if (!running) {
    return (
      <div
        className="squad-shell"
        data-dock={dockOpen}
        data-dock-maximized={dockOpen && dockMaximized}
      >
        <div className="squad-shell__surface">
          <SquadWizard
            // The draft is seeded from the project once, so a project swap under
            // a mounted wizard would otherwise keep the folder it started with.
            key={configuration.id}
            project={project}
            projects={projects}
            runtimes={runtimes}
            capacity={runtime.capacity}
            onPickFolder={onPickFolder}
            onCancel={onExit}
            onLaunch={onLaunch}
            onLaunched={handleLaunched}
            initialMission={initialMission}
          />
        </div>
        {dock}
      </div>
    );
  }

  return (
      <div
        className="squad-shell"
        data-dock={dockOpen}
        data-dock-maximized={dockOpen && dockMaximized}
      >
        <SquadWorkspace
          project={project}
          configuration={configuration}
          runtime={runtime}
          focusTerminalId={focusTerminalId}
          onFocusConsumed={onFocusConsumed}
          onAgentAttention={onAgentAttention}
          onOpenFile={handleOpenFile}
          onExit={onExit}
          onDashboard={handleDashboard}
          onAdvancingChange={onAdvancingChange}
        />
        {dock}
      </div>
    );
}
