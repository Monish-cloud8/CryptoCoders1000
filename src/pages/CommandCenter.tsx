import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { OrchestrationRail } from "../components/workspace/OrchestrationRail";
import { EvidenceView } from "../components/workspace/EvidenceView";
import { QueueView } from "../components/workspace/QueueView";
import { RaceView } from "../components/workspace/RaceView";
import { TerminalGrid } from "../components/workspace/TerminalGrid";
import { CodePanel } from "../components/workspace/CodePanel";
import { SimulatorPanel } from "../components/workspace/SimulatorPanel";
import { AgentDashboardPanel } from "../components/workspace/AgentDashboardPanel";
import { WorkspaceDock } from "../components/workspace/WorkspaceDock";
import { useProjectFiles } from "../workspace/useProjectFiles";
import { TerminalLinksContext } from "../components/workspace/EmbeddedTerminal";
import { projectRelativePath } from "../workspace/terminalLinks";
import type { DockTab } from "../workspace/layout";
import {
  attachProjectFile,
  pickAttachment,
} from "../lib/api";
import { isSessionLive } from "../workspace/session";
import {
  activeRaces,
  queueableTasks,
} from "../workspace/stackTasks";
import { useStackTasks } from "../workspace/useStackTasks";
import type { RuntimeSessionsApi } from "../workspace/useRuntimeSessions";
import type { WorkspaceLayoutApi } from "../workspace/useWorkspaceLayout";
import type { PaneArrangement } from "../workspace/paneArrangement";
import type {
  ProjectRecord,
  RuntimeDetection,
  RuntimeSessionRecord,
  TerminalConfiguration,
  WorkspaceConfiguration,
} from "../types";

type CommandCenterProps = {
  project: ProjectRecord;
  projects: ProjectRecord[];
  workspaceConfigurations: WorkspaceConfiguration[];
  layout: WorkspaceLayoutApi;
  /** Null until the first detection finishes. */
  runtimes: RuntimeDetection[] | null;
  runtime: RuntimeSessionsApi;
  /**
   * The saved terminal grid, when the project was opened as an Agent Workspace.
   */
  configuration: WorkspaceConfiguration;
  onOpenAgentSession: (session: RuntimeSessionRecord) => void | Promise<void>;
  /**
   * True only for a workspace this session just created with auto-start
   * confirmed. Reopening a saved workspace never sets it: a stored preference
   * is not consent to spend account usage at app launch.
   */
  autoStartRequested: boolean;
  /** A pane a notification asked to show. Consumed once, then cleared. */
  focusTerminalId: string | null;
  onFocusConsumed: () => void;
  /**
   * Opens the folder picker for one pane's own starting folder, then saves it.
   * Returns an error message when Rust refuses the folder, null when saved.
   */
  onPickPaneDir: (
    terminalConfigurationId: string,
    currentDir: string,
  ) => Promise<string | null>;
  /** Returns one pane to the project root. */
  onResetPaneDir: (terminalConfigurationId: string) => Promise<string | null>;
  /** Removes one saved terminal after the app confirms the action. */
  onDeleteTerminal: (terminal: TerminalConfiguration) => Promise<string | null>;
  paneArrangement: {
    arrangement: PaneArrangement;
    columns: number;
    saveArrangement: (next: PaneArrangement) => void;
  };
};

/**
 * The multi-agent command centre. Panes are composed here, but none of the
 * workspace state lives here: project data comes from `useProjectWorkspace`
 * and pane geometry from `useWorkspaceLayout`.
 */
export function CommandCenter({
  project,
  projects,
  workspaceConfigurations,
  layout: layoutApi,
  runtimes,
  runtime,
  configuration,
  onOpenAgentSession,
  autoStartRequested,
  focusTerminalId,
  onFocusConsumed,
  onPickPaneDir,
  onResetPaneDir,
  onDeleteTerminal,
  paneArrangement,
}: CommandCenterProps) {
  // Which pane has the whole area to itself. Not persisted, for the same
  // reason that a restart must not open into a dead terminal.
  const [maximizedTerminalId, setMaximizedTerminalId] = useState<string | null>(
    null,
  );
  // Like terminal focus, dock focus is a view mode rather than a saved
  // workspace preference. The width underneath it remains persisted so
  // restoring the dock returns to the user's previous split.
  const [dockMaximized, setDockMaximized] = useState(false);
  const { layout } = layoutApi;
  const files = useProjectFiles(project.id);
  // The project's stack tasks, and the leftovers reconcile found on open.
  const stack = useStackTasks(project.id);
  const [leftoversDismissed, setLeftoversDismissed] = useState(false);
  const leftoverCount =
    stack.orphanWorktrees.length + stack.orphanBranches.length;
  // The evidence surface: which attempt is being read. The record itself is
  // looked up live so status changes flow through while it is open.
  const [reviewTaskId, setReviewTaskId] = useState<string | null>(null);
  const reviewTask =
    reviewTaskId === null
      ? null
      : (stack.tasks.find((task) => task.id === reviewTaskId) ?? null);
  // Best-of-N: races derive from the records; only which one is on screen is
  // local state.
  const races = useMemo(() => activeRaces(stack.tasks), [stack.tasks]);
  const [openRaceId, setOpenRaceId] = useState<string | null>(null);
  const openRace =
    openRaceId === null
      ? null
      : (races.find((race) => race.raceId === openRaceId) ?? null);
  // The merge queue: offered once several attempts are ready to land, because
  // that is exactly when landing them one by one starts breaking main.
  const queueable = useMemo(() => queueableTasks(stack.tasks), [stack.tasks]);
  const [queueOpen, setQueueOpen] = useState(false);

  // The surfaces this build can show. Listing them here rather than in the
  // dock is what keeps a tab from existing before the thing behind it does.
  const dockTabs = useMemo<ReadonlyArray<DockTab>>(
    () => ["dashboard", "code", "browser", "simulator"],
    [],
  );
  const dockTab = dockTabs.includes(layout.dockTab) ? layout.dockTab : dockTabs[0];
  /** Set when a terminal link asks the browser for a page. Consumed once. */
  const [requestedUrl, setRequestedUrl] = useState<string | null>(null);

  /** Running panes a design request can be sent to, named as they appear. */
  const dispatchTargets = useMemo(
    () =>
      configuration.terminals
        .map((terminal) => ({
          terminal,
          session: runtime.byTerminal[terminal.id] ?? null,
        }))
        .filter(
          (entry) =>
            entry.session !== null && isSessionLive(entry.session.status),
        )
        .map((entry) => ({
          id: entry.session!.id,
          label: entry.terminal.displayName,
        })),
    [configuration.terminals, runtime.byTerminal],
  );

  // ⌘⇧↩ / Ctrl+Shift+↩ toggles focus. Modifier-laden, so it never competes
  // with what the user is typing into the CLI. In a workspace it targets the
  // pane the user is actually in, so several running terminals stay distinct.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || !event.shiftKey) return;
      if (event.key !== "Enter") return;

      // Whichever pane holds focus is the one that maximizes.
      const focused = document.activeElement?.closest?.(".tpane");
      const label = focused?.getAttribute("aria-label") ?? null;
      const target =
        configuration.terminals.find(
          (terminal) => label?.startsWith(terminal.displayName) === true,
        ) ?? null;
      if (target === null && maximizedTerminalId === null) return;
      event.preventDefault();
      setMaximizedTerminalId((current) =>
        current === null ? (target?.id ?? null) : null,
      );
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [configuration, maximizedTerminalId]);

  // ⌘J / Ctrl+J opens and closes the dock. Chosen because it is not something
  // a CLI in a pane is likely to want, and it matches the shortcut the rest of
  // the app uses for "show me the panel beside this".
  const { setDockOpen } = layoutApi;
  const closeDock = useCallback(() => {
    setDockMaximized(false);
    setDockOpen(false);
  }, [setDockOpen]);
  useEffect(() => {
    if (!layout.dockOpen) setDockMaximized(false);
  }, [layout.dockOpen]);
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.shiftKey) return;
      if (event.key.toLowerCase() !== "j") return;
      event.preventDefault();
      if (layout.dockOpen) {
        closeDock();
      } else {
        setDockOpen(true);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [closeDock, layout.dockOpen, setDockOpen]);

  // A pane id from one workspace means nothing in another.
  useEffect(() => {
    setMaximizedTerminalId(null);
    setDockMaximized(false);
  }, [configuration.id]);

  // Deleting the focused pane should restore the grid immediately rather than
  // leaving a stale, invisible maximized id behind.
  useEffect(() => {
    if (
      maximizedTerminalId !== null &&
      !configuration.terminals.some(
        (terminal) => terminal.id === maximizedTerminalId,
      )
    ) {
      setMaximizedTerminalId(null);
    }
  }, [configuration.terminals, maximizedTerminalId]);

  // Reopening a workspace asks what is really running. It never starts
  // anything: a saved auto-start preference is not consent to spend usage on
  // app launch.
  const { refreshWorkspace } = runtime;
  useEffect(() => {
    void refreshWorkspace(configuration.id);
  }, [configuration.id, refreshWorkspace]);

  const { startWorkspace } = runtime;

  // A workspace just created with auto-start chosen launches its assigned
  // panes itself. The consent is the auto-start box in the wizard, given
  // moments earlier — a second dialog on top of it only cost a click.
  //
  // This is still creation-only: `autoStartRequested` is never set by
  // reopening a saved workspace, so a stored preference cannot spend account
  // usage at app launch. Stopping stays per pane.
  const autoStarted = useRef<string | null>(null);
  useEffect(() => {
    if (!autoStartRequested) return;
    if (autoStarted.current === configuration.id) return;
    autoStarted.current = configuration.id;

    const assigned = configuration.terminals.filter(
      (terminal) => terminal.runtimeId !== null,
    );
    if (assigned.length > 0) {
      void startWorkspace(
        configuration.id,
        80,
        24,
        assigned.map((terminal) => terminal.id),
      );
    }
  }, [configuration, autoStartRequested, startWorkspace]);

  /**
   * What clicking something an agent printed does.
   *
   * A URL opens in FlagForge AI's own browser, beside the pane that printed it.
   * A path opens in the editor — but only when it is genuinely inside this
   * project, because that is all the editor is allowed to reach; anything else
   * stays plain text rather than becoming a link that fails when clicked.
   */
  const { showDockTab } = layoutApi;
  const { open: openFile } = files;
  const terminalLinks = useMemo(
    () => ({
      onOpenUrl: (url: string) => {
        setRequestedUrl(url);
        showDockTab("browser");
      },
      canOpenPath: (path: string) => {
        const relative = projectRelativePath(path, project.canonicalPath);
        return relative !== null && relative.length > 0;
      },
      onOpenPath: (path: string, line: number | null) => {
        const relative = projectRelativePath(path, project.canonicalPath);
        if (relative === null || relative.length === 0) return;
        showDockTab("code");
        void openFile(relative, line);
      },
    }),
    [showDockTab, openFile, project.canonicalPath],
  );

  /**
   * Shows one agent's pane.
   *
   * The terminals get the area, that pane is maximized, and it flashes once —
   * the flash matters when a grid holds twelve panes and "it is highlighted"
   * would otherwise mean scanning for a border.
   *
   * The single implementation of jump-to-pane. A toast routes through App's
   * `handleJumpToPane`, which may have to open another workspace first and
   * then hands the pane id down as `focusTerminalId`; in-page callers reach it
   * directly. Both end here, so both behave identically. A pane id from another
   * workspace is ignored rather than maximizing nothing.
   */
  const [flashTerminalId, setFlashTerminalId] = useState<string | null>(null);
  const flashTimer = useRef<number | null>(null);
  const flashPane = useCallback((terminalConfigurationId: string) => {
    setFlashTerminalId(terminalConfigurationId);
    if (flashTimer.current !== null) window.clearTimeout(flashTimer.current);
    flashTimer.current = window.setTimeout(() => setFlashTerminalId(null), 1_400);
  }, []);
  const jumpToPane = useCallback(
    (terminalConfigurationId: string) => {
      if (
        !configuration.terminals.some(
          (terminal) => terminal.id === terminalConfigurationId,
        )
      ) {
        return;
      }
      setMaximizedTerminalId(terminalConfigurationId);
      flashPane(terminalConfigurationId);
    },
    [configuration, flashPane],
  );

  /**
   * A pane that has just been added has to be visible to have been added.
   *
   * Adding one from the titlebar while another pane had the whole area to
   * itself would otherwise look like the button did nothing, so the grid comes
   * back. It flashes for the same reason jumping to a pane does: in a grid of
   * seven, "it is the new one" is a scan rather than a glance.
   */
  const paneCount = configuration.terminals.length;
  const knownPanes = useRef({ id: configuration.id, count: paneCount });
  useEffect(() => {
    const previous = knownPanes.current;
    const id = configuration.id;
    knownPanes.current = { id, count: paneCount };
    // Opening another workspace is not a pane appearing in this one.
    if (previous.id !== id || paneCount <= previous.count) return;
    const newest = configuration.terminals[paneCount - 1] ?? null;
    if (newest === null) return;
    setMaximizedTerminalId(null);
    flashPane(newest.id);
  }, [configuration, paneCount, flashPane]);

  // A timer outliving the workspace would clear a flash that belongs to
  // whatever mounted next.
  useEffect(
    () => () => {
      if (flashTimer.current !== null) window.clearTimeout(flashTimer.current);
    },
    [],
  );

  useEffect(() => {
    if (focusTerminalId === null) return;
    onFocusConsumed();
    jumpToPane(focusTerminalId);
  }, [focusTerminalId, jumpToPane, onFocusConsumed]);

  return (
    <TerminalLinksContext.Provider value={terminalLinks}>
    <div className="wmain">
      <>
          {/* The dock splits this area rather than covering it, so a pane and
              the file it is editing are on screen at the same time. */}
          <div
            className="wmain__area"
            data-dock-maximized={layout.dockOpen && dockMaximized}
          >
          {/* The signature element: every task in this workspace as a node,
              in start order, on the mark's own geometry. It is the fastest
              answer to "is anything still running" on the screen. */}
          {/* A race is several tasks at once, so it marks none of them
              current — the evidence surface is the only thing that says
              "you are reading this one". */}
          <OrchestrationRail
            tasks={stack.tasks}
            currentTaskId={reviewTask?.id ?? null}
            onSelect={setReviewTaskId}
          />
          <div className="wmain__content">
          {queueable.length > 1 && !queueOpen ? (
            <div className="stack-leftovers" role="status">
              <span className="stack-leftovers__text">
                {queueable.length} attempts are ready to land. Each passed on
                its own base — the queue checks they pass together.
              </span>
              <button
                type="button"
                className="wbar__btn"
                onClick={() => setQueueOpen(true)}
              >
                Merge queue
              </button>
            </div>
          ) : null}
          {races.length > 0 && openRaceId === null ? (
            <div className="stack-leftovers" role="status">
              <span className="stack-leftovers__text">
                A race is running — {races[0].candidates.length} candidates on
                one prompt.
              </span>
              <button
                type="button"
                className="wbar__btn"
                onClick={() => setOpenRaceId(races[0].raceId)}
              >
                Compare
              </button>
            </div>
          ) : null}
          {leftoverCount > 0 && !leftoversDismissed ? (
            <div className="stack-leftovers" role="status">
              <span className="stack-leftovers__text">
                Reconcile found{" "}
                {stack.orphanWorktrees.length > 0
                  ? `${stack.orphanWorktrees.length} leftover ${
                      stack.orphanWorktrees.length === 1
                        ? "worktree"
                        : "worktrees"
                    }`
                  : null}
                {stack.orphanWorktrees.length > 0 &&
                stack.orphanBranches.length > 0
                  ? " and "
                  : null}
                {stack.orphanBranches.length > 0
                  ? `${stack.orphanBranches.length} leftover ${
                      stack.orphanBranches.length === 1 ? "branch" : "branches"
                    }`
                  : null}{" "}
                from earlier tasks.
              </span>
              <button
                type="button"
                className="wbar__btn"
                onClick={() => void stack.cleanupOrphans()}
              >
                Clean up
              </button>
              <button
                type="button"
                className="wbar__btn"
                onClick={() => setLeftoversDismissed(true)}
              >
                Not now
              </button>
            </div>
          ) : null}
          <div className="wmain__grid wmain__grid--flush">
            <TerminalGrid
              configuration={configuration}
              project={project}
              runtimes={runtimes}
              runtime={runtime}
              stack={stack}
              flashTerminalId={flashTerminalId}
              maximizedTerminalId={maximizedTerminalId}
              arrangement={paneArrangement.arrangement}
              columns={paneArrangement.columns}
              onArrangementChange={paneArrangement.saveArrangement}
              onToggleMaximize={(terminalId) =>
                setMaximizedTerminalId((current) =>
                  current === terminalId ? null : terminalId,
                )
              }
              onDeleteTerminal={onDeleteTerminal}
              onRequestStart={(terminal) => {
                if (terminal.runtimeId === null) return;
                // An explicit click is the user's consent to begin this pane.
                // The terminal reports its real size as soon as it mounts.
                void runtime.start(
                  terminal.id,
                  terminal.runtimeId,
                  80,
                  24,
                  configuration.id,
                );
              }}
              onReviewTask={(task) => setReviewTaskId(task.id)}
              onPickPaneDir={onPickPaneDir}
              onResetPaneDir={onResetPaneDir}
            />
          </div>
          </div>

          {/* Several attempts, landed in order and re-verified as they go. */}
          {queueOpen ? (
            <QueueView
              queueable={queueable}
              gateNames={stack.gateNames}
              onReview={(taskId) => setReviewTaskId(taskId)}
              onFinished={() => {
                void stack.refresh();
                void runtime.refreshWorkspace(configuration.id);
              }}
              onClose={() => setQueueOpen(false)}
            />
          ) : null}

          {/* Best-of-N, side by side. The evidence surface stacks above it
              when one candidate's diff is being read. */}
          {openRace !== null ? (
            <RaceView
              race={openRace}
              gateNames={stack.gateNames}
              runtimes={runtimes}
              onReview={(taskId) => setReviewTaskId(taskId)}
              onPick={(raceId, winnerTaskId, acceptOverride) =>
                stack
                  .finishRace(raceId, winnerTaskId, acceptOverride)
                  .then((records) => {
                    void runtime.refreshWorkspace(configuration.id);
                    return records;
                  })
              }
              onClose={() => setOpenRaceId(null)}
            />
          ) : null}

          {/* The evidence, over the whole working area: the one place light in
              a dark app, because reading a record is not running a machine. */}
          {reviewTask !== null ? (
            <EvidenceView
              task={reviewTask}
              gateNames={stack.gateNames}
              onAccept={(taskId, acceptOverride) =>
                stack.accept(taskId, acceptOverride).then((record) => {
                  void runtime.refreshWorkspace(configuration.id);
                  return record;
                })
              }
              onDiscard={(taskId) => stack.discard(taskId)}
              onClose={() => setReviewTaskId(null)}
            />
          ) : null}

          <WorkspaceDock
            browserProps={{
              requestedUrl, onRequestConsumed: () => setRequestedUrl(null), targets: dispatchTargets,
              onDispatch: (sessionId, prompt) => { runtime.submitPrompt(sessionId, prompt); },
              onAttach: async () => {
                const source = await pickAttachment();
                return source === null ? null : attachProjectFile(project.id, source).catch(() => null);
              },
            }}
            open={layout.dockOpen}
            tabs={dockTabs}
            tab={dockTab}
            width={layout.dockWidth}
            maximized={dockMaximized}
            onTabChange={layoutApi.showDockTab}
            onClose={closeDock}
            onResize={layoutApi.resizeDock}
            onToggleMaximize={() => setDockMaximized((current) => !current)}
          >
            {dockTab === "code" ? (
              <CodePanel files={files} projectName={project.name} />
            ) : null}
            {dockTab === "dashboard" ? (
              <AgentDashboardPanel
                projects={projects}
                configurations={workspaceConfigurations}
                runtimes={runtimes}
                visible={layout.dockOpen}
                onOpenSession={onOpenAgentSession}
              />
            ) : null}
            {dockTabs.includes("simulator") ? (
              <div className="dock__keep" hidden={dockTab !== "simulator"}>
                <SimulatorPanel
                  visible={dockTab === "simulator" && layout.dockOpen}
                  focused={dockTab === "simulator" && layout.dockOpen}
                  projectPath={project.canonicalPath}
                />
              </div>
            ) : null}
          </WorkspaceDock>
          </div>

      </>

    </div>
    </TerminalLinksContext.Provider>
  );
}
