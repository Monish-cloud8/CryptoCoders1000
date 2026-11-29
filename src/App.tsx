import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  Suspense,
  lazy,
} from "react";
import { listen } from "@tauri-apps/api/event";
import { CommandPalette } from "./components/CommandPalette";
import { Mark } from "./components/Mark";
import { IntroSplash } from "./components/IntroSplash";
import { Onboarding } from "./components/onboarding/Onboarding";
import { SetupWizard } from "./components/setup/SetupWizard";
import { AgentSidebar } from "./components/agent/AgentSidebar";
import { CheckSidebar } from "./components/check/CheckSidebar";
import { FileRail } from "./components/shell/FileRail";
import { StatusBar } from "./components/shell/StatusBar";
import { Titlebar } from "./components/shell/Titlebar";
import { CodePanel } from "./components/workspace/CodePanel";
import { WorkspaceDock } from "./components/workspace/WorkspaceDock";
import { WorkspaceSidebar } from "./components/workspace/WorkspaceSidebar";
import { CommandCenter } from "./pages/CommandCenter";
import { AgentChat, type AgentSection } from "./pages/AgentChat";
import { PlanReview } from "./pages/PlanReview";
import { Settings } from "./pages/Settings";
import { Dashboard } from "./pages/Dashboard";
import { Updates } from "./pages/Updates";

const ReleaseGuard = lazy(() => import("./pages/ReleaseGuard"));

const ProofCheck = lazy(() =>
  import("./pages/ProofCheck").then((module) => ({
    default: module.ProofCheck,
  })),
);
const ProofSwarm = lazy(() =>
  import("./pages/ProofSwarm").then((module) => ({
    default: module.ProofSwarm,
  })),
);

const Routines = lazy(() =>
  import("./pages/Routines").then((module) => ({
    default: module.Routines,
  })),
);
const Skills = lazy(() =>
  import("./pages/Skills").then((module) => ({
    default: module.Skills,
  })),
);
const Plugins = lazy(() =>
  import("./pages/Plugins").then((module) => ({
    default: module.Plugins,
  })),
);
const Profile = lazy(() =>
  import("./pages/Profile").then((module) => ({
    default: module.Profile,
  })),
);
const Subscribe = lazy(() =>
  import("./pages/Subscribe").then((module) => ({
    default: module.Subscribe,
  })),
);
import {
  confirmProofCheckWorkspaceRemoval,
  deleteAgentConversation,
  deleteAgentConversationsForAgent,
  errorMessage,
  launchSquad,
  listProjects,
  listAgentConversations,
  openProofSwarmWorkspace,
  openProject,
  pickProjectFolder,
  pickWorkingFolder,
  startRuntimeSession,
  workspaceSessions,
  sessionCapacity,
  syncAgentProfiles,
} from "./lib/api";
import {
  loadActiveChatId,
  loadChats,
  loadActiveAgentId,
  loadAgents,
  mergeCanonicalChats,
  newAgentId,
  saveActiveChatId,
  saveActiveAgentId,
  saveAgents,
  withoutAgent,
  withoutAgentChats,
  saveChats,
  withoutChat,
  type AgentRecord,
  type AgentChat as AgentChatRecord,
} from "./workspace/agentChats";
import { workspaceActivity, chatTerminalKey } from "./workspace/activity";
import {
  LAST_ROUTE_KEY,
  commitProductRoute,
  parseProductRoute,
  productRoutePath,
  leavesRouteOrphaned,
  restoredProductRoute,
  showsOpenWorkspace,
  type ProductRoute,
} from "./workspace/routing";
import type { PaletteCommand } from "./workspace/palette";
import { appNotice, type FinishedNotice } from "./workspace/notifications";
import { isSessionLive } from "./workspace/session";
import { hasOnboarded } from "./workspace/onboarding";
import { accountDisplayName } from "./workspace/auth";
import { useAuth, type AuthController } from "./workspace/useAuth";

// The gate carries the orbit's motion library, and it is the one surface a
// signed-in launch never needs — so it rides in its own chunk, off the
// application budget, and the main bundle stays lean.
const AuthGate = lazy(() =>
  import("./components/auth/AuthGate").then((module) => ({
    default: module.AuthGate,
  })),
);
import { addPaneRefusal } from "./workspace/setup";
import { attentionKind, type AgentAttentionKind } from "./workspace/swarm";
import {
  codingAgentFixPrompt,
  fixHandoffProjectId,
  isRunningWorkspace,
} from "./workspace/proofcheck2";
import { productTabFor, type ProductTab } from "./workspace/productTabs";
import { useAgentNotifications } from "./workspace/useAgentNotifications";
import { useProjectWorkspace } from "./workspace/useProjectWorkspace";
import { browserStore } from "./workspace/viewMode";
import { useRuntimes } from "./workspace/useRuntimes";
import { useRuntimeSessions } from "./workspace/useRuntimeSessions";
import { useTokenActivity } from "./workspace/useTokenActivity";
import { useProofCheckWorkspaces } from "./workspace/useProofCheckWorkspaces";
import { useSwarmHeartbeat } from "./workspace/useSwarmHeartbeat";
import { useWorkspaceConfigurations } from "./workspace/useWorkspaceConfigurations";
import { useWorkspaceLayout } from "./workspace/useWorkspaceLayout";
import { usePaneArrangement } from "./workspace/usePaneArrangement";
import { useProjectFiles } from "./workspace/useProjectFiles";
import { clampDockWidth, type DockTab } from "./workspace/layout";
import type {
  ProjectRecord,
  ProofCheckWorkspace,
  RuntimeSessionRecord,
  ScanFinding,
  SquadLaunchSpec,
  SwarmAgentRecord,
  SwarmDashboard,
  TerminalConfiguration,
  WorkspaceConfiguration,
  WorkspaceDraftInput,
} from "./types";

type View = "workspaces" | "settings" | "setup";
/**
 * How many times a restored deep link asks for its workspace before giving up.
 *
 * A saved workspace can be a moment late — the records file is still loading —
 * so a single miss is not proof it is gone. After these, it is: the route falls
 * back rather than leaving the app pointed at something that will never load.
 */
const RESTORE_ATTEMPTS = 3;
/** Which surface the selected project shows. Both keep their state. */
type WorkspaceView = "commandCenter" | "plan";

function App() {
  const [onboarded, setOnboarded] = useState(hasOnboarded);

  // Onboarding is a launch gate of its own. Keeping it outside the account
  // controller means neither authentication nor the workspace can start while
  // the first-run choices are still being answered.
  return (
    <>
      {onboarded ? <AccountGate /> : <FirstRun onDone={() => setOnboarded(true)} />}
    </>
  );
}

function FirstRun({ onDone }: { onDone: () => void }) {
  const runtimes = useRuntimes();

  return <Onboarding runtimes={runtimes.runtimes} onDone={onDone} />;
}

function AccountGate() {
  const auth = useAuth();

  if (auth.status === "loading") {
    return (
      <div className="gate gate--boot">
        <Mark size={26} thinking label="ProofStack" />
      </div>
    );
  }
  if (auth.status === "signedOut" || auth.status === "connecting") {
    return (
      <Suspense
        fallback={
          <div className="gate gate--boot">
            <Mark size={26} thinking label="ProofStack" />
          </div>
        }
      >
        <AuthGate auth={auth} />
      </Suspense>
    );
  }
  if (auth.status === "free" || (auth.justUpgraded && !auth.entered)) {
    return (
      <Suspense fallback={<div className="gate gate--boot"><Mark size={26} thinking label="ProofStack" /></div>}>
        <Subscribe auth={auth} onEnter={auth.enterApp} />
      </Suspense>
    );
  }

  // This branch is reached only after the stored session has been restored and
  // the live account check has granted access. The workspace and its launch
  // intro therefore cannot race a password prompt or an earlier first-run gate.
  return (
    <>
      <AuthenticatedApp auth={auth} />
      <IntroSplash />
    </>
  );
}

function AuthenticatedApp({ auth }: { auth: AuthController }) {
  // "workspaces" is the ordinary state of the shell: the route names the
  // product and the product's own surface is on screen. "setup" overlays a
  // creation wizard on the ProofSpace route; "settings" replaces the whole
  // window. Neither is a place — the titlebar's product tabs are.
  const [view, setView] = useState<View>("workspaces");
  const [accountReturn, setAccountReturn] = useState<{
    view: View;
    route: ProductRoute;
  } | null>(null);
  const [settingsSection, setSettingsSection] = useState<"agents" | "remote">(
    "agents",
  );
  const tokenActivity = useTokenActivity();
  const [route, setRoute] = useState<ProductRoute>(() =>
    restoredProductRoute(
      window.location.pathname,
      window.localStorage.getItem(LAST_ROUTE_KEY),
    ),
  );
  const navigateProduct = useCallback((next: ProductRoute, replace = false) => {
    setRoute(
      commitProductRoute(
        next,
        {
          writeHistory: (path, shouldReplace) =>
            window.history[shouldReplace ? "replaceState" : "pushState"]({}, "", path),
          persist: (key, path) => window.localStorage.setItem(key, path),
        },
        replace,
      ),
    );
  }, []);
  const [workspaceView, setWorkspaceView] =
    useState<WorkspaceView>("commandCenter");
  const [projects, setProjects] = useState<ProjectRecord[]>([]);
  const [selected, setSelected] = useState<ProjectRecord | null>(null);
  /** Non-null when the selected project was opened as a saved Agent Workspace. */
  const [configuration, setConfiguration] =
    useState<WorkspaceConfiguration | null>(null);
  const [swarmProject, setSwarmProject] = useState<ProjectRecord | null>(null);
  const [swarmConfiguration, setSwarmConfiguration] =
    useState<WorkspaceConfiguration | null>(null);
  /** Set only by Create-and-start, and cleared as soon as it is consumed. */
  const [autoStartRequested, setAutoStartRequested] = useState(false);
  /**
   * A pane a notification asked to be shown. Lives here because jumping to one may
   * mean changing workspace first, which only this level can do.
  */
  const [focusTerminalId, setFocusTerminalId] = useState<string | null>(null);
  const [shellDockOpen, setShellDockOpen] = useState(false);
  const [shellDockWidth, setShellDockWidth] = useState(0.42);
  const [shellDockMaximized, setShellDockMaximized] = useState(false);
  const [swarmDockOpen, setSwarmDockOpen] = useState(false);
  const [swarmDockTab, setSwarmDockTab] = useState<DockTab>("dashboard");
  const [paletteOpen, setPaletteOpen] = useState(false);
  /** The bell is the single global destination for app-level errors. */
  const announceRef = useRef<(notice: FinishedNotice) => void>(() => {});
  const reportError = useCallback((cause: unknown) => {
    announceRef.current(appNotice(errorMessage(cause)));
  }, []);
  /** One squad launch in flight; a second would save a second workspace. */
  const openingSwarm = useRef(false);
  /**
   * A ProofSwarm workspace created for a launch that then failed.
   *
   * Binding happens before the squad starts, so a launch refused after it —
   * a CLI that is not ready, no room for five more panes — leaves a saved
   * workspace with nothing in it. Retrying reuses that one instead of leaving
   * the sidebar to collect an empty swarm per attempt.
   */
  const pendingSwarm = useRef<{
    projectId: string;
    opened: {
      project: ProjectRecord | null;
      configuration: WorkspaceConfiguration;
    };
  } | null>(null);

  const workspace = useProjectWorkspace(selected);
  const layout = useWorkspaceLayout();
  const runtimes = useRuntimes();
  const [machineLimit, setMachineLimit] = useState<number | null>(null);
  useEffect(() => {
    void sessionCapacity()
      .then((capacity) => setMachineLimit(capacity.maximum))
      .catch(() => undefined);
  }, []);
  const runtime = useRuntimeSessions(route.mode === "proofswarm" ? swarmProject : selected);
  const { refreshAllWorkspaces } = runtime;
  useEffect(() => {
    let refreshing = false;
    const refresh = () => {
      if (refreshing) return;
      refreshing = true;
      void refreshAllWorkspaces().finally(() => {
        refreshing = false;
      });
    };
    refresh();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [refreshAllWorkspaces]);
  /** Agent Mode has no implicit local workspace. */
  const agentRuntime = useRuntimeSessions(null);
  /**
   * The Agent product's chat list, and which section of its page is open.
   * Owned here rather than by the page for the same reason the sessions are:
   * the sidebar lists the same chats, so one state sits over both, and the
   * sidebar's plus has to land the page on its new-chat composer.
   */
  const agentStore = useMemo(() => browserStore(), []);
  const [agents, setAgents] = useState<AgentRecord[]>(() => loadAgents(agentStore));
  // Rust owns the authenticated remote boundary. Keep its bounded, secret-free
  // roster mirror current so mobile sees the exact agents configured here.
  // A failed mirror never mutates the renderer list or interrupts a live chat.
  useEffect(() => {
    void syncAgentProfiles(agents).catch(() => undefined);
  }, [agents]);
  const [activeAgentId, setActiveAgentId] = useState<string | null>(() => {
    const savedId = loadActiveAgentId(agentStore);
    return savedId !== null && loadAgents(agentStore).some((agent) => agent.id === savedId)
      ? savedId
      : loadAgents(agentStore)[0]?.id ?? null;
  });
  const activeAgent = agents.find((agent) => agent.id === activeAgentId) ?? agents[0] ?? null;
  const [agentComposing, setAgentComposing] = useState(false);
  const [agentChats, setAgentChats] = useState<AgentChatRecord[]>(() =>
    loadChats(agentStore),
  );
  const [agentActiveChatId, setAgentActiveChatId] = useState<string | null>(
    () => {
      const savedId = loadActiveChatId(agentStore);
      return savedId !== null &&
        loadChats(agentStore).some((chat) => chat.id === savedId)
        ? savedId
        : null;
    },
  );
  const [agentSection, setAgentSection] = useState<AgentSection>("chats");
  const [pendingAgentSkill, setPendingAgentSkill] = useState<string | null>(null);
  const persistAgentChats = useCallback(
    (next: AgentChatRecord[]) => {
      setAgentChats(next);
      saveChats(agentStore, next);
      void listAgentConversations()
        .then((canonical) => {
          setAgentChats((current) => {
            const merged = mergeCanonicalChats(current, canonical);
            saveChats(agentStore, merged);
            return merged;
          });
        })
        .catch(() => undefined);
    },
    [agentStore],
  );
  const refreshCanonicalAgentChats = useCallback(async () => {
    const canonical = await listAgentConversations();
    setAgentChats((current) => {
      const next = mergeCanonicalChats(current, canonical);
      saveChats(agentStore, next);
      return next;
    });
  }, [agentStore]);

  // Rust owns conversation metadata. Reconcile even when Agent is not visible
  // so a mobile-created chat is in the rail the next time the operator opens it.
  useEffect(() => {
    let disposed = false;
    let inFlight = false;
    const refresh = () => {
      if (disposed || inFlight) return;
      inFlight = true;
      void refreshCanonicalAgentChats()
        .catch(() => undefined)
        .finally(() => {
          inFlight = false;
        });
    };
    refresh();
    const interval = window.setInterval(() => { if (!document.hidden) refresh(); }, 4_000);
    window.addEventListener("focus", refresh);
    return () => {
      disposed = true;
      window.clearInterval(interval);
      window.removeEventListener("focus", refresh);
    };
  }, [refreshCanonicalAgentChats]);
  const selectAgentChat = useCallback(
    (id: string | null) => {
      setAgentActiveChatId(id);
      saveActiveChatId(agentStore, id);
    },
    [agentStore],
  );
  const persistAgents = useCallback(
    (next: AgentRecord[]) => {
      setAgents(next);
      saveAgents(agentStore, next);
    },
    [agentStore],
  );
  const updateAgent = useCallback(
    (patch: Partial<AgentRecord>) => {
      if (activeAgent === null) return;
      const next = agents.map((entry) =>
        entry.id === activeAgent.id
          ? { ...entry, ...patch, updatedAt: Date.now() }
          : entry,
      );
      persistAgents(next);
    },
    [activeAgent, agents, persistAgents],
  );
  const selectAgent = useCallback(
    (id: string) => {
      setActiveAgentId(id);
      saveActiveAgentId(agentStore, id);
      setAgentSection("chats");
      selectAgentChat(null);
      setView("workspaces");
      navigateProduct({ mode: "agent" });
    },
    [agentStore, navigateProduct, selectAgentChat],
  );
  const useSkillInAgentChat = useCallback(
    (command: string) => {
      setPendingAgentSkill(command);
      setAgentSection("chats");
      setAgentComposing(false);
      setView("workspaces");
      navigateProduct({ mode: "agent" });
    },
    [navigateProduct],
  );
  const startAgentSetup = useCallback(() => {
    setAgentSection("chats");
    setAgentComposing(true);
    setView("workspaces");
    navigateProduct({ mode: "agent" });
  }, [navigateProduct]);
  const createAgent = useCallback(
    (draft: { name: string; providerId: string; modelId: string; effort: string; brief: string; personaId?: AgentRecord["personaId"] }) => {
      const now = Date.now();
      const agent: AgentRecord = {
        id: newAgentId(now),
        name: draft.name,
        personaId: draft.personaId,
        providerId: draft.providerId,
        modelId: draft.modelId,
        effort: draft.effort,
        brief: draft.brief,
        memory: "",
        createdAt: now,
        updatedAt: now,
      };
      persistAgents([...agents, agent]);
      setActiveAgentId(agent.id);
      saveActiveAgentId(agentStore, agent.id);
      setAgentComposing(false);
      selectAgentChat(null);
    },
    [agentStore, agents, persistAgents, selectAgentChat],
  );
  const deleteAgent = useCallback(
    (agent: AgentRecord) => {
      if (!window.confirm(`Delete “${agent.name}” and its chats?`)) return;
      void deleteAgentConversationsForAgent(agent.id)
        .then(() => {
          const nextAgents = withoutAgent(agents, agent.id);
          persistAgents(nextAgents);
          persistAgentChats(withoutAgentChats(agentChats, agent.id));
          const nextActive = nextAgents[0]?.id ?? null;
          setActiveAgentId(nextActive);
          saveActiveAgentId(agentStore, nextActive);
          if (activeAgentId === agent.id) selectAgentChat(null);
        })
        .catch(reportError);
    },
    [
      activeAgentId,
      agentChats,
      agentStore,
      agents,
      persistAgentChats,
      persistAgents,
      reportError,
      selectAgentChat,
    ],
  );
  const deleteChat = useCallback(
    (chat: AgentChatRecord) => {
      if (!window.confirm(`Delete “${chat.title}”?`)) return;
      void deleteAgentConversation(chat.id)
        .then(() => {
          persistAgentChats(withoutChat(agentChats, chat.id));
          if (agentActiveChatId === chat.id) selectAgentChat(null);
        })
        .catch(reportError);
    },
    [agentActiveChatId, agentChats, persistAgentChats, reportError, selectAgentChat],
  );
  /** The plus in the Agent sidebar: the new-chat composer, ready to type in. */
  const startAgentChat = useCallback(() => {
    setAgentSection("chats");
    selectAgentChat(null);
  }, [selectAgentChat]);
  /** Which agent chats have a session running, for the sidebar's lamps. */
  const agentLiveIds = useMemo(() => {
    const ids = new Set<string>();
    for (const chat of agentChats) {
      if (chat.status === "running") {
        ids.add(chat.agentId);
        continue;
      }
      const key = chatTerminalKey(`agent-chat:${chat.id}`);
      const record = agentRuntime.byTerminal[key];
      if (record !== undefined && isSessionLive(record.status)) ids.add(chat.agentId);
    }
    return ids;
  }, [agentChats, agentRuntime.byTerminal]);
  /**
   * ProofCheck's lifted workspace store and its two view states. The page is
   * stateless below this level, so leaving ProofCheck and coming back keeps
   * the selected workspace and whether its setup was open.
   */
  const proofCheckWorkspaces = useProofCheckWorkspaces();
  const [proofCheckSelectedId, setProofCheckSelectedId] = useState<
    string | null
  >(null);
  const [proofCheckComposing, setProofCheckComposing] = useState(false);
  const [pendingProductTab, setPendingProductTab] = useState<ProductTab | null>(
    null,
  );
  const saved = useWorkspaceConfigurations();
  const proofSpaceConfigurations = useMemo(
    () =>
      saved.configurations.filter((entry) => entry.productMode === "proofspace"),
    [saved.configurations],
  );
  const swarmConfigurations = useMemo(
    () =>
      saved.configurations.filter((entry) => entry.productMode === "proofswarm"),
    [saved.configurations],
  );

  // A mission ProofCheck handed to "Fix with ProofSwarm", consumed by the
  // wizard's initial draft. Cleared whenever ProofSwarm is left, so a wizard
  // opened later by hand starts blank.
  const [pendingSwarmMission, setPendingSwarmMission] = useState<string | null>(
    null,
  );

  useEffect(() => {
    const desiredPath = productRoutePath(route);
    if (window.location.pathname !== desiredPath) {
      window.history.replaceState({}, "", desiredPath);
    }
    window.localStorage.setItem(LAST_ROUTE_KEY, desiredPath);
  }, [route]);

  useEffect(() => {
    if (route.mode !== "proofswarm") setPendingSwarmMission(null);
  }, [route.mode]);

  useEffect(() => {
    const onPopState = () => {
      const path = window.location.pathname;
      window.localStorage.setItem(LAST_ROUTE_KEY, path);
      setRoute(parseProductRoute(path));
    };
    window.addEventListener("popstate", onPopState);
    return () => window.removeEventListener("popstate", onPopState);
  }, []);

  // Leaving a workspace stops nothing. Sessions belong to the workspace that
  // started them and keep running there; the sidebar reports what each one is
  // doing so a workspace you are not looking at is never a black box.
  // Every saved workspace, swarms included: the sidebar lists both, and a row
  // with no activity entry would report "0 terminals" for a squad of five.
  const activity = useMemo(
    () =>
      Object.fromEntries(
        saved.configurations.map((entry) => [
          entry.id,
          workspaceActivity(entry, runtime.byTerminal),
        ]),
      ),
    [saved.configurations, runtime.byTerminal],
  );

  useEffect(() => {
    listProjects()
      .then(setProjects)
      .catch(reportError);
  }, [reportError]);

  const selectProject = useCallback(
    (project: ProjectRecord | null, opened: WorkspaceConfiguration | null) => {
      setSelected(project);
      setConfiguration(opened);
      setWorkspaceView("commandCenter");
    },
    [],
  );

  /**
   * Out of a workspace whose record is gone, into its own product's setup.
   *
   * The one exit for "the workspace behind this route is gone" — deleted here,
   * or deleted in another window and reached by a stale link. There is no
   * launcher to catch it any more, so the route falls back to the product the
   * dead workspace belonged to, at its creation surface: ProofSpace's wizard
   * or ProofSwarm's. The notification bell carries the reason independently
   * of whichever surface opens next.
   */
  const exitOrphanedWorkspace = useCallback(() => {
    selectProject(null, null);
    setSwarmConfiguration(null);
    setView("workspaces");
    navigateProduct(
      route.mode === "proofswarm"
        ? { mode: "proofswarm", swarmId: null }
        : { mode: "proofspace", workspaceId: null },
      true,
    );
  }, [navigateProduct, route.mode, selectProject]);

  /**
   * Opens a folder through the OS picker and records it.
   *
   * Handed down to the two creation wizards, where choosing a directory is one
   * answer among several. It is deliberately *not* reachable from the launcher,
   * the empty state or the command palette any more: a native folder dialog is
   * no longer an entry point to the app.
  */
  const pickAndOpen = useCallback(async (): Promise<ProjectRecord | null> => {
    try {
      const path = await pickProjectFolder();
      // Cancelling the picker is not an error.
      if (path === null) return null;
      const opened = await openProject(path);
      setProjects(opened.projects);
      return opened.project;
    } catch (cause: unknown) {
      reportError(cause);
      return null;
    }
  }, [reportError]);

  /**
   * Binds the swarm to a project and starts it, in that order.
   *
   * A ProofSwarm workspace belongs to exactly one project and Rust refuses a
   * squad outside it, so the workspace cannot exist before the folder is known.
   * It is therefore created here, from the wizard's own Directory answer, rather
   * than by a picker in front of the wizard.
   *
   * Nothing is adopted until the squad is actually running: setting the
   * workspace earlier re-renders ProofSwarm into its restore branch and pulls
   * the wizard out from under a launch still in flight. The ref closes before
   * the first await, because a second call here is a second saved workspace,
   * not a wasted round trip.
   */
  const handleLaunchSquad = useCallback(
    async (projectId: string, spec: SquadLaunchSpec): Promise<SwarmDashboard> => {
      if (openingSwarm.current) throw new Error("This squad is already starting.");
      openingSwarm.current = true;
      const openId = route.mode === "proofswarm" ? route.swarmId : null;
      try {
        const existing =
          swarmConfiguration !== null && swarmConfiguration.id === openId
            ? { project: swarmProject, configuration: swarmConfiguration }
            : pendingSwarm.current?.projectId === projectId
              ? pendingSwarm.current.opened
              : null;
        const bound = existing ?? (await openProofSwarmWorkspace(projectId));
        if (existing === null) pendingSwarm.current = { projectId, opened: bound };
        const dashboard = await launchSquad(bound.configuration.id, spec);
        pendingSwarm.current = null;
        setSwarmProject(bound.project);
        setSwarmConfiguration(bound.configuration);
        await saved.refresh();
        navigateProduct({
          mode: "proofswarm",
          swarmId: bound.configuration.id,
        });
        return dashboard;
      } finally {
        openingSwarm.current = false;
      }
    },
    [navigateProduct, route, saved, swarmConfiguration, swarmProject],
  );

  /**
   * Switches the shell's overlay state, never the route.
   *
   * "settings" lifts the Settings surface over whatever product is open, and
   * "workspaces" sets it back down. Setup is reached through the product
   * sidebars' plus buttons, which also move the route; this function exists
   * so Settings keeps working from every product without each one needing a
   * settings route of its own.
  */
  const navigate = useCallback((next: View) => {
    setView(next);
  }, []);

  const openSettings = useCallback(() => {
    setSettingsSection("agents");
    navigate("settings");
  }, [navigate]);

  const openAccount = useCallback(() => {
    if (route.mode === "account") return;
    setAccountReturn({ view, route });
    setView("workspaces");
    navigateProduct({ mode: "account" });
  }, [navigateProduct, route, view]);

  const closeAccount = useCallback(() => {
    const destination = accountReturn;
    setAccountReturn(null);
    if (destination) {
      setView(destination.view);
      navigateProduct(destination.route, true);
      return;
    }
    setView("workspaces");
    navigateProduct({ mode: "dashboard" }, true);
  }, [accountReturn, navigateProduct]);

  const openRemoteAccess = useCallback(() => {
    setSettingsSection("remote");
    navigate("settings");
  }, [navigate]);


  const {
    open: openSaved,
    remove: removeSaved,
    create: createSaved,
    rename: renameSaved,
  } = saved;

  /**
   * Opens a fresh Code workspace for exactly one finding, starts the
   * user-selected runtime, and submits a bounded, evidence-aware repair prompt.
   * The ProofCheck directory is enough to create the project record; it does
   * not need to be open in Code first. The workspace is shared with the
   * existing worktree, and the prompt tells the agent to preserve unrelated
   * dirty changes.
   */
  const handleFixProofCheckFinding = useCallback(
    async (projectDirectory: string, finding: ScanFinding, runtimeId: string) => {
      const directory = projectDirectory.trim();
      if (directory.length === 0) {
        throw new Error("ProofCheck did not provide a project directory for this fix.");
      }

      const shortTitle = finding.title.replace(/\s+/g, " ").trim().slice(0, 48);
      const draft: WorkspaceDraftInput = {
        name: `Fix · ${shortTitle || "ProofCheck finding"}`,
        layout: {
          presetId: "proofcheck-fix",
          rows: 1,
          columns: 1,
          terminalCount: 1,
          custom: true,
          paneSizes: [],
        },
        terminals: [
          {
            runtimeId,
            role: "builder",
            workingDir: null,
          },
        ],
        concurrency: {
          maximumConcurrentSessions: 1,
          autoStartAssignedTerminals: false,
          startupMode: "manual",
          startupDelayMs: 0,
          stopAllOnWorkspaceClose: false,
          isolationMode: "sharedProjectFolder",
        },
      };

      const created = await createSaved(directory, draft);
      if (created === null) {
        throw new Error("ProofStack could not create the Code workspace for this fix.");
      }
      const opened = await openSaved(created.id);
      if (opened === null) {
        throw new Error("ProofStack created the fix workspace but could not open it.");
      }

      const terminal = opened.configuration.terminals[0];
      if (terminal === undefined) {
        throw new Error("The fix workspace has no terminal pane to start.");
      }

      setProjects((current) => {
        const withoutOld = current.filter((entry) => entry.id !== opened.project.id);
        return [...withoutOld, opened.project];
      });
      setAutoStartRequested(false);
      selectProject(opened.project, opened.configuration);
      setView("workspaces");
      navigateProduct({ mode: "proofspace", workspaceId: opened.configuration.id });

      // After this point the user has moved to Code, so failures need a
      // persistent app notice as well as a rejected promise for the picker.
      try {
        const session = await startRuntimeSession(
          opened.project.id,
          runtimeId,
          120,
          40,
          opened.configuration.id,
          terminal.id,
        );
        await runtime.adopt(session.id);
        if (session.status !== "running") {
          throw new Error(
            "The Code workspace opened, but the selected agent exited before it could receive the fix prompt.",
          );
        }
        await runtime.submitPromptAndWait(
          session.id,
          codingAgentFixPrompt(finding),
        );
      } catch (cause: unknown) {
        reportError(cause);
        throw cause;
      }
    },
    [
      createSaved,
      navigateProduct,
      openSaved,
      reportError,
      runtime,
      selectProject,
    ],
  );

  useEffect(() => {
    if (route.mode !== "proofspace" || route.workspaceId === null) return;
    if (configuration?.id === route.workspaceId) return;
    const workspaceId = route.workspaceId;
    let cancelled = false;
    let retry: number | null = null;
    const restore = async (attempt: number) => {
      const opened = await openSaved(workspaceId);
      if (cancelled) return;
      if (opened?.configuration.productMode === "proofspace") {
        selectProject(opened.project, opened.configuration);
        return;
      }
      if (attempt < RESTORE_ATTEMPTS - 1) {
        retry = window.setTimeout(() => void restore(attempt + 1), 250 * (attempt + 1));
        return;
      }
      // The saved workspace this link names is gone — deleted in another
      // window, or removed from the app-data file. Leaving the route pointing
      // at it left an app that could never finish loading and never recover,
      // so it falls back to the launcher while the notification bell retains
      // the reason rather than swallowing it.
      reportError("That workspace is no longer saved.");
      exitOrphanedWorkspace();
    };
    void restore(0);
    return () => {
      cancelled = true;
      if (retry !== null) window.clearTimeout(retry);
    };
  }, [configuration?.id, exitOrphanedWorkspace, openSaved, reportError, route]);

  useEffect(() => {
    if (route.mode !== "proofswarm" || route.swarmId === null) return;
    if (swarmConfiguration?.id === route.swarmId) return;
    const swarmId = route.swarmId;
    let cancelled = false;
    let retry: number | null = null;
    const restore = async (attempt: number) => {
      const opened = await openSaved(swarmId);
      if (cancelled) return;
      if (opened?.configuration.productMode === "proofswarm") {
        setSwarmProject(opened.project);
        setSwarmConfiguration(opened.configuration);
        return;
      }
      if (attempt < RESTORE_ATTEMPTS - 1) {
        retry = window.setTimeout(() => void restore(attempt + 1), 250 * (attempt + 1));
        return;
      }
      reportError("That ProofSwarm is no longer saved.");
      setSwarmProject(null);
      setSwarmConfiguration(null);
      navigateProduct({ mode: "proofswarm", swarmId: null }, true);
    };
    void restore(0);
    return () => {
      cancelled = true;
      if (retry !== null) window.clearTimeout(retry);
    };
  }, [navigateProduct, openSaved, reportError, route, swarmConfiguration?.id]);

  /**
   * Reopens a saved swarm with everything it had: the graph, the conversation
   * and the panes are all read back from the stored run, so the row in the
   * sidebar is the way back into a swarm that is still working.
   */
  const handleOpenSwarm = useCallback(
    async (entry: WorkspaceConfiguration) => {
      const opened = await openSaved(entry.id);
      if (opened === null) return;
      setSwarmProject(opened.project);
      setSwarmConfiguration(opened.configuration);
      setView("workspaces");
      navigateProduct({ mode: "proofswarm", swarmId: entry.id });
    },
    [navigateProduct, openSaved],
  );

  /**
   * Reopens a saved workspace: still starts nothing.
   *
   * Which product it is comes off the record, so the one row type opens
   * either — the swarm rows live in the Swarm sidebar and the ProofSpace
   * rows in its own, but both open through here.
   */
  const handleOpenWorkspace = useCallback(
    async (entry: WorkspaceConfiguration) => {
      if (entry.productMode === "proofswarm") {
        await handleOpenSwarm(entry);
        return;
      }
      const opened = await openSaved(entry.id);
      if (opened === null) return;
      // Reopening shows the grid and waits for a click.
      setAutoStartRequested(false);
      selectProject(opened.project, opened.configuration);
      setView("workspaces");
      navigateProduct({ mode: "proofspace", workspaceId: entry.id });
    },
    [handleOpenSwarm, navigateProduct, openSaved, selectProject],
  );

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<{ route: string; workspaceConfigurationId?: string }>(
      "proofstack-mcp-navigation-request",
      ({ payload }) => {
        if (disposed) return;
        setView("workspaces");
        if (payload.workspaceConfigurationId) {
          const entry = saved.configurations.find((item) => item.id === payload.workspaceConfigurationId);
          if (entry) void handleOpenWorkspace(entry);
          return;
        }
        if (payload.route === "dashboard") navigateProduct({ mode: "dashboard" });
        else if (payload.route === "proofspace") navigateProduct({ mode: "proofspace", workspaceId: null });
        else if (payload.route === "proofswarm") navigateProduct({ mode: "proofswarm", swarmId: null });
        else if (payload.route === "proofcheck") navigateProduct({ mode: "proofcheck" });
        else if (payload.route === "agent-chat") navigateProduct({ mode: "agent" });
      },
    ).then((cleanup) => { if (disposed) cleanup(); else unlisten = cleanup; }).catch(() => {});
    return () => { disposed = true; unlisten?.(); };
  }, [handleOpenWorkspace, navigateProduct, saved.configurations]);

  const focusAgentSession = useCallback(
    async (session: RuntimeSessionRecord) => {
      const workspaceId = session.workspaceConfigurationId;
      const terminalId = session.terminalConfigurationId;
      if (workspaceId === null || terminalId === null) return;
      const entry = saved.configurations.find((item) => item.id === workspaceId);
      if (entry === undefined) return;
      const currentWorkspaceId =
        route.mode === "proofswarm"
          ? swarmConfiguration?.id
          : configuration?.id;
      if (currentWorkspaceId !== workspaceId) {
        await handleOpenWorkspace(entry);
      }
      setFocusTerminalId(terminalId);
    },
    [
      configuration?.id,
      handleOpenWorkspace,
      route.mode,
      saved.configurations,
      swarmConfiguration?.id,
    ],
  );

  const handleDeleteWorkspace = useCallback(
    async (entry: WorkspaceConfiguration) => {
      // Deleting the grid takes its sessions with it — panes are the only way
      // to reach them — so the confirmation says how many.
      //
      // Asked of Rust rather than read from `activity`, which only holds the
      // workspaces this window has polled: a swarm running in the background
      // that had never been opened this session reported "0 running", and then
      // deletion stopped five agents the operator was never warned about.
      let live = activity[entry.id]?.live ?? 0;
      try {
        live = (await workspaceSessions(entry.id)).filter((session) =>
          isSessionLive(session.status),
        ).length;
      } catch {
        // The confirmation is worth showing even if the count cannot be had.
      }
      if (!(await removeSaved(entry, live))) return;
      setConfiguration((current) => (current?.id === entry.id ? null : current));
      setSwarmConfiguration((current) => (current?.id === entry.id ? null : current));

      // Deleting the workspace you are *inside* leaves nothing to be inside of,
      // so it returns to the launcher. Staying on `/proofspace` kept the open
      // grid on screen with no configuration behind it: every pane empty, every
      // action dead, and the URL still naming a workspace the restore effect
      // would then try to reopen.
      //
      // Deleting any other workspace from the sidebar moves nobody. You are
      // still in the one you were working in, and it is still there.
      if (leavesRouteOrphaned(route, entry.id)) exitOrphanedWorkspace();
    },
    [removeSaved, activity, exitOrphanedWorkspace, route],
  );

  const handleRenameWorkspace = useCallback(
    async (entry: WorkspaceConfiguration, name: string) => {
      if (!(await renameSaved(entry.id, name))) return;
      // The open copy carries the name into its own header, so it is corrected
      // rather than left showing the old one until the next reopen.
      const rename = (current: WorkspaceConfiguration | null) =>
        current?.id === entry.id ? { ...current, name } : current;
      setConfiguration(rename);
      setSwarmConfiguration(rename);
    },
    [renameSaved],
  );

  const handleDeleteProofCheckWorkspace = useCallback(
    async (workspace: ProofCheckWorkspace) => {
      const confirmed = await confirmProofCheckWorkspaceRemoval(workspace.name);
      if (!confirmed) return;
      const ok = await proofCheckWorkspaces.remove(workspace.id);
      if (ok && proofCheckSelectedId === workspace.id) {
        setProofCheckSelectedId(null);
      }
    },
    [proofCheckWorkspaces, proofCheckSelectedId],
  );

  /**
   * The latest dashboard seen for each swarm, from whichever loop owns it.
   *
   * Notifications need Rust's confirmed preamble dispatch time to arm — a
   * session merely starting is not a mission having been typed into it — and
   * that timestamp only exists on the dashboard. Held here so a swarm nobody is
   * looking at can still arm and fire.
   */
  const [swarmDashboards, setSwarmDashboards] = useState<
    Record<string, SwarmDashboard>
  >({});
  const recordDashboard = useCallback(
    (workspaceId: string, dashboard: SwarmDashboard) => {
      setSwarmDashboards((current) =>
        current[workspaceId] === dashboard
          ? current
          : { ...current, [workspaceId]: dashboard },
      );
    },
    [],
  );

  // A deleted swarm's dashboard is up to 150 messages of preview text, and
  // while it was retained its terminals stayed armed for notifications that
  // could never fire. Dropped as soon as the workspace stops existing.
  useEffect(() => {
    const live = new Set(saved.configurations.map((entry) => entry.id));
    setSwarmDashboards((current) => {
      const stale = Object.keys(current).filter((id) => !live.has(id));
      if (stale.length === 0) return current;
      const next = { ...current };
      for (const id of stale) delete next[id];
      return next;
    });
  }, [saved.configurations]);

  /**
   * The swarm the routed workspace is advancing itself, if any.
   *
   * Set by `SquadWorkspace` when its own poll is running and cleared when it
   * stops. Keying this off the *route* looked equivalent and was not: between
   * the route changing and that workspace mounting — and for as long as the
   * operator sits on a "retry" card — the route named a swarm that nothing was
   * advancing, so agents went unbriefed and messages undelivered with no sign
   * of it anywhere. Overlapping for a moment is free; a gap is not.
   */
  const [advancedByView, setAdvancedByView] = useState<string | null>(null);
  // Filled below, once `useAgentNotifications` exists. The heartbeat is
  // declared before it because it feeds the arming map the hook consumes.
  useSwarmHeartbeat(
    saved.configurations,
    advancedByView,
    recordDashboard,
    useCallback(
      (workspaceId: string, cause: unknown) => {
        // Reported once, after the hook has retried and failed several times,
        // through the bell rather than an inline banner: a stalled background
        // swarm happened somewhere the operator may not be looking.
        const workspace = saved.configurations.find((entry) => entry.id === workspaceId);
        announceRef.current({
          id: `stalled:${workspaceId}`,
          terminalId: "",
          paneName: workspace?.name ?? "A ProofSwarm",
          workspaceId,
          workspaceName: workspace?.name ?? "that workspace",
          elsewhere: route.mode !== "proofswarm" || route.swarmId !== workspaceId,
          kind: "stalled",
          at: Date.now(),
        });
        console.error(`ProofSwarm ${workspaceId} stopped advancing:`, cause);
      },
      [route, saved.configurations],
    ),
  );

  const promptDispatchedAtByTerminal = useMemo(() => {
    const map: Record<string, number | null> = {};
    for (const dashboard of Object.values(swarmDashboards)) {
      for (const agent of dashboard.agents) {
        map[agent.terminalConfigurationId] = agent.promptDispatchedAt;
      }
    }
    return map;
  }, [swarmDashboards]);

  // Watches every pane in every workspace, not only the one on screen: being
  // told about a workspace you are not looking at is the entire point.
  const notifications = useAgentNotifications(
    runtime,
    saved.configurations,
    route.mode === "proofspace"
      ? (configuration?.id ?? null)
      : route.mode === "proofswarm"
        ? (swarmConfiguration?.id ?? null)
        : null,
    promptDispatchedAtByTerminal,
  );

  /**
   * Announces every agent that changes into a state worth knowing about, for
   * every swarm — not only the one on screen.
   *
   * This used to live inside the routed workspace, which meant a background
   * agent stopping at a login or trust prompt was announced to nobody: its
   * process is still running, so the runtime-transition path never fires, and
   * the only code that could see the status change was unmounted. That is
   * precisely the event the background heartbeat exists to surface.
   */
  const announce = notifications.announce;
  announceRef.current = announce;
  const previousAgentKinds = useRef(new Map<string, AgentAttentionKind | null>());
  const seenSwarms = useRef(new Set<string>());
  useEffect(() => {
    const now = Date.now();
    for (const [workspaceId, dashboard] of Object.entries(swarmDashboards)) {
      const workspace = saved.configurations.find((entry) => entry.id === workspaceId);
      if (workspace === undefined) continue;
      // The first dashboard for a swarm is its history, not news. Opening a
      // finished run must not replay every one of its endings as fresh.
      const first = !seenSwarms.current.has(workspaceId);
      seenSwarms.current.add(workspaceId);
      for (const agent of dashboard.agents) {
        const kind = attentionKind(agent);
        const key = `${workspaceId}${agent.id}`;
        const previous = previousAgentKinds.current.get(key);
        previousAgentKinds.current.set(key, kind);
        // The first dashboard for a swarm is history for everything that has
        // already ended — but `attention` is a halt that is still happening and
        // still needs a person, and suppressing it meant an agent sitting at a
        // login or trust prompt when the app started was never announced at all.
        if (kind === null || previous === kind) continue;
        if (first && kind !== "attention") continue;
        const terminal = workspace.terminals.find(
          (entry) => entry.id === agent.terminalConfigurationId,
        );
        announce({
          id: `swarm:${agent.id}:${agent.status}`,
          terminalId: agent.terminalConfigurationId,
          paneName: agent.handle || terminal?.displayName || "Swarm agent",
          workspaceId,
          workspaceName: workspace.name,
          elsewhere: route.mode !== "proofswarm" || route.swarmId !== workspaceId,
          kind,
          at: now,
        });
      }
    }
  }, [swarmDashboards, saved.configurations, route, announce]);

  const handleSwarmAgentAttention = useCallback(
    (_agent: SwarmAgentRecord, _kind: AgentAttentionKind) => {
      // The routed workspace no longer announces on its own — every swarm's
      // dashboard flows through `swarmDashboards` and is announced above, so
      // announcing here too produced two notices and two chimes per event.
    },
    [],
  );

  /**
   * Goes to the pane a notification is about.
   *
   * It may be in another workspace, so this opens that workspace first and
   * hands the pane id down; nothing is stopped or started on the way.
   */
  const handleJumpToPane = useCallback(
    async (workspaceId: string, terminalId: string) => {
      const opened = await openSaved(workspaceId);
      if (opened === null) {
        // The notice was already dismissed, so explain why the jump could not
        // complete rather than silently leaving the operator in place.
        reportError("That workspace is no longer saved, so ProofStack could not open it.");
        return;
      }
      if (opened.configuration.productMode === "proofswarm") {
        setSwarmProject(opened.project);
        setSwarmConfiguration(opened.configuration);
        navigateProduct({ mode: "proofswarm", swarmId: workspaceId });
      } else {
        selectProject(opened.project, opened.configuration);
        navigateProduct({ mode: "proofspace", workspaceId });
      }
      setView("workspaces");
      // A whole-swarm notice names no pane; opening the workspace is the whole
      // of the jump.
      setFocusTerminalId(terminalId === "" ? null : terminalId);
    },
    [
      navigateProduct,
      openSaved,
      reportError,
      selectProject,
    ],
  );

  // WKWebView turns a Mac trackpad pinch into browser/page zoom, which makes
  // the entire desktop UI shrink or grow. ProofStack owns zoom inside specific
  // surfaces (for example Swarm World), so suppress only the browser-level
  // magnification gesture. The event still propagates to those surfaces, where
  // ctrl+wheel pinch input can be interpreted as local camera zoom.
  useEffect(() => {
    const preventBrowserPinchZoom = (event: WheelEvent) => {
      if (event.ctrlKey) event.preventDefault();
    };
    const preventWebKitGestureZoom = (event: Event) => event.preventDefault();

    window.addEventListener("wheel", preventBrowserPinchZoom, { passive: false, capture: true });
    document.addEventListener("gesturestart", preventWebKitGestureZoom, { passive: false });
    document.addEventListener("gesturechange", preventWebKitGestureZoom, { passive: false });
    document.addEventListener("gestureend", preventWebKitGestureZoom, { passive: false });
    return () => {
      window.removeEventListener("wheel", preventBrowserPinchZoom, { capture: true });
      document.removeEventListener("gesturestart", preventWebKitGestureZoom);
      document.removeEventListener("gesturechange", preventWebKitGestureZoom);
      document.removeEventListener("gestureend", preventWebKitGestureZoom);
    };
  }, []);

  // ⌘K / Ctrl+K anywhere. Registered here rather than per view so it works on
  // the launcher and in a workspace alike.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.shiftKey) return;
      if (event.key.toLowerCase() !== "k") return;
      event.preventDefault();
      setPaletteOpen((current) => !current);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  /* --- the four create doors ---------------------------------------------- */

  /**
   * The plus in each product's sidebar, one per product.
   *
   * Each lands on that product's own setup: ProofSpace's wizard (which shares
   * its route with the open grid, so `view` decides which is on screen),
   * ProofSwarm's squad wizard (its route with no id *is* the wizard),
   * ProofCheck's name-and-directory form, and the Agent composer with a
   * blank chat. None of them routes through a launcher; the sidebar they
   * sit in is the context.
   */
  const startProofSpaceSetup = useCallback(() => {
    setView("setup");
    navigateProduct({ mode: "proofspace", workspaceId: null });
  }, [navigateProduct]);

  const startSwarmSetup = useCallback(() => {
    setView("workspaces");
    navigateProduct({ mode: "proofswarm", swarmId: null });
  }, [navigateProduct]);

  const startCheckSetup = useCallback(() => {
    setProofCheckComposing(true);
    setProofCheckSelectedId(null);
    setView("workspaces");
    navigateProduct({ mode: "proofcheck" });
  }, [navigateProduct]);

  /**
   * Everything the palette can do, ordered most-useful-first.
   *
   * Every entry is something already reachable by clicking — the palette is a
   * faster route to the app, never a back door into something the UI does not
   * otherwise offer. Nothing here starts a session: launching an agent stays
   * behind its confirmation.
   */
  const paletteCommands = useMemo<PaletteCommand[]>(() => {
    const commands: PaletteCommand[] = [];

    for (const entry of proofSpaceConfigurations) {
      const live = activity[entry.id]?.live ?? 0;
      commands.push({
        id: `workspace-${entry.id}`,
        title: entry.name,
        detail: live > 0 ? `${live} running` : "workspace",
        group: "workspace",
        keywords: ["open", "workspace"],
        run: () => void handleOpenWorkspace(entry),
      });
    }

    // Panes of the workspace on screen. Panes elsewhere are reachable by
    // opening that workspace first, which is one row up this same list.
    if (configuration !== null) {
      for (const terminal of configuration.terminals) {
        commands.push({
          id: `pane-${terminal.id}`,
          title: terminal.displayName,
          detail: configuration.name,
          group: "pane",
          keywords: ["pane", "terminal", "jump"],
          run: () => void handleJumpToPane(configuration.id, terminal.id),
        });
      }
    }

    for (const entry of swarmConfigurations) {
      commands.push({
        id: `swarm-${entry.id}`,
        title: entry.name,
        detail: "swarm",
        group: "workspace",
        keywords: ["proofswarm", "swarm"],
        run: () =>
          navigateProduct({ mode: "proofswarm", swarmId: entry.id }),
      });
    }

    commands.push(
      {
        // One create command per product, each landing on that product's own
        // setup — the same door its sidebar's plus opens. The launcher that
        // used to ask "which product" is gone; the products are the tabs.
        id: "action-new-workspace",
        title: "New Code workspace",
        detail: "terminals and agents, saved as a workspace",
        group: "action",
        keywords: [
          "create",
          "setup",
          "add",
          "workspace",
          // Inherited from the removed "Open a project folder" command, so the
          // words people already type still find the way in.
          "open",
          "folder",
          "project",
          "import",
          "directory",
        ],
        run: startProofSpaceSetup,
      },
      {
        id: "action-new-swarm",
        title: "New ProofSwarm",
        detail: "plan, launch, and verify an agent team",
        group: "action",
        keywords: ["create", "swarm", "team", "squad", "agents"],
        run: startSwarmSetup,
      },
      {
        id: "action-new-check",
        title: "New ProofCheck workspace",
        detail: "find release-blocking issues before you ship",
        group: "action",
        keywords: ["create", "check", "test", "qa", "audit"],
        run: startCheckSetup,
      },
      {
        id: "action-new-agent",
        title: "New agent",
        detail: "start a chat with a coding-agent CLI",
        group: "action",
        keywords: ["create", "agent", "chat", "cli"],
        run: startAgentChat,
      },
      {
        id: "action-routines",
        title: "Routines",
        detail: "scheduled, verified agent runs",
        group: "action",
        keywords: ["schedule", "cron", "proof", "nightly", "automation", "routine"],
        run: () => navigateProduct({ mode: "routines" }),
      },
      {
        id: "action-settings",
        title: "Settings",
        detail: "runtimes, notifications, providers",
        group: "action",
        keywords: ["preferences", "sound", "api key"],
        run: openSettings,
      },
      // "Open a project folder" used to sit here and open the native directory
      // chooser directly. It is gone: a picker is no longer an entry point to
      // the app, only one answer inside workspace creation. The keywords it
      // answered to now land on New ProofSpace workspace above, which asks for
      // the folder along with everything else a workspace needs.
    );

    return commands;
  }, [
    proofSpaceConfigurations,
    swarmConfigurations,
    configuration,
    activity,
    handleOpenWorkspace,
    handleJumpToPane,
    openSettings,
    navigateProduct,
    startAgentChat,
    startCheckSetup,
    startProofSpaceSetup,
    startSwarmSetup,
  ]);

  const handleCreateWorkspace = useCallback(
    async (path: string, draft: WorkspaceDraftInput) => {
      const created = await createSaved(path, draft);
      if (created === null) return;
      const project = await openProject(path).catch(() => null);
      if (project === null) return;
      setProjects(project.projects);
      // Only a workspace created right now with auto-start confirmed launches
      // by itself. Reopening one never does, however this flag was saved.
      setAutoStartRequested(created.concurrency.autoStartAssignedTerminals);
      selectProject(project.project, created);
      setView("workspaces");
      navigateProduct({ mode: "proofspace", workspaceId: created.id });
    },
    [createSaved, navigateProduct, selectProject],
  );

  // The wizard and an open workspace share the `/proofspace` route, so both
  // halves decide which one is on screen.
  const inWorkspace = showsOpenWorkspace(route, selected !== null, view);

  // What the titlebar's product switcher shows, derived from the route alone.
  // The route is the one source of truth for where the window is, so the
  // switcher and the address bar cannot drift apart.
  const currentProductTab = productTabFor(route);
  const commandCenterOwnsDock =
    view !== "settings" &&
    route.mode === "proofspace" &&
    inWorkspace &&
    workspaceView === "commandCenter" &&
    selected !== null &&
    configuration !== null;
  const shellDockVisible =
    view !== "settings" &&
    currentProductTab !== null &&
    route.mode !== "proofswarm" &&
    !commandCenterOwnsDock;
  const handleSelectProduct = useCallback(
    (tab: ProductTab) => {
      // Pressing the product already on screen is a no-op, not a second
      // navigation to the same place.
      if (productTabFor(route) === tab) return;

      // Code and Swarm cannot decide whether to open or create until their
      // saved records have answered. Keep the user's choice until then rather
      // than treating the hook's initial empty array as a real empty state.
      if (
        saved.loading &&
        (tab === "proofspace" || tab === "swarm")
      ) {
        setPendingProductTab(tab);
        return;
      }

      setPendingProductTab(null);
      // Whichever product is left, any overlay goes with it: Settings does
      // not follow you into another product, and a half-open wizard belongs
      // to the product it was opened from.
      setView("workspaces");
      if (tab === "agent") {
        const existingAgent = activeAgent ?? agents[0] ?? null;
        if (existingAgent === null) {
          startAgentSetup();
        } else {
          setAgentComposing(false);
          selectAgent(existingAgent.id);
        }
      } else if (tab === "swarm") {
        const existingSwarm = swarmConfigurations[0] ?? null;
        if (existingSwarm === null) {
          startSwarmSetup();
        } else {
          void handleOpenSwarm(existingSwarm);
        }
      } else if (tab === "check") {
        const checkList = proofCheckWorkspaces.workspaces;
        const existingCheck =
          checkList?.find((entry) => entry.id === proofCheckSelectedId) ??
          checkList?.find(isRunningWorkspace) ??
          checkList?.[0] ??
          null;
        // Check has a dedicated zero state with its own New Workspace button;
        // only that button enters the setup form.
        setProofCheckComposing(false);
        setProofCheckSelectedId(existingCheck?.id ?? null);
        navigateProduct({ mode: "proofcheck" });
      } else {
        const existingWorkspace = proofSpaceConfigurations[0] ?? null;
        if (existingWorkspace === null) {
          startProofSpaceSetup();
        } else {
          void handleOpenWorkspace(existingWorkspace);
        }
      }
    },
    [
      activeAgent,
      agents,
      handleOpenSwarm,
      handleOpenWorkspace,
      navigateProduct,
      proofCheckSelectedId,
      proofCheckWorkspaces.workspaces,
      proofSpaceConfigurations,
      route,
      saved.loading,
      selectAgent,
      startAgentSetup,
      startProofSpaceSetup,
      startSwarmSetup,
      swarmConfigurations,
    ],
  );

  // A tab click can arrive before the native saved-workspace list has loaded.
  // Replay it once the list is authoritative; the normal handler then chooses
  // an existing record or the correct product-specific empty state.
  useEffect(() => {
    if (pendingProductTab === null || saved.loading) return;
    const tab = pendingProductTab;
    setPendingProductTab(null);
    handleSelectProduct(tab);
  }, [handleSelectProduct, pendingProductTab, saved.loading]);

  /**
   * Adding a seventh terminal to a six-terminal workspace, from the titlebar.
   *
   * Offered only on an open ProofSpace grid: a swarm allocates its own panes,
   * and there is nothing to grow on the launcher. The saved record and the one
   * this screen is holding are both updated from the same reply, so the grid
   * re-renders at its new size without a round trip through the sidebar.
   */
  const { addTerminal, addingTerminal, deleteTerminal } = saved;
  const [addPaneError, setAddPaneError] = useState<string | null>(null);
  const handleAddPane = useCallback(
    async (runtimeId: string | null) => {
      if (configuration === null) return false;
      setAddPaneError(null);
      const outcome = await addTerminal(configuration.id, runtimeId);
      if (outcome.configuration === null) {
        setAddPaneError(outcome.error);
        return false;
      }
      setConfiguration(outcome.configuration);
      const addedTerminal =
        outcome.configuration.terminals[outcome.configuration.terminals.length - 1];
      if (addedTerminal?.runtimeId !== null && addedTerminal !== undefined) {
        void runtime.start(
          addedTerminal.id,
          addedTerminal.runtimeId,
          80,
          24,
          configuration.id,
        );
      }
      return true;
    },
    [configuration, addTerminal, runtime.start],
  );

  /**
   * Points one pane at its own starting folder from its header bar.
   *
   * The folder comes from the trusted native picker; Rust re-validates it
   * against the workspace's project before saving. `null` returns the pane to
   * the project root. Applies to the pane's next session — one already running
   * keeps the folder it was spawned in.
   */
  const { setTerminalDir } = saved;
  const handleChangePaneDir = useCallback(
    async (
      terminalConfigurationId: string,
      currentDir: string,
    ): Promise<string | null> => {
      if (configuration === null) return null;
      const folder = await pickWorkingFolder(currentDir);
      if (folder === null) return null;
      const outcome = await setTerminalDir(
        configuration.id,
        terminalConfigurationId,
        folder,
      );
      if (outcome.configuration !== null) setConfiguration(outcome.configuration);
      return outcome.error;
    },
    [configuration, setTerminalDir],
  );
  const handleResetPaneDir = useCallback(
    async (terminalConfigurationId: string): Promise<string | null> => {
      if (configuration === null) return null;
      const outcome = await setTerminalDir(
        configuration.id,
        terminalConfigurationId,
        null,
      );
      if (outcome.configuration !== null) setConfiguration(outcome.configuration);
      return outcome.error;
    },
    [configuration, setTerminalDir],
  );
  const handleDeleteTerminal = useCallback(
    async (terminal: TerminalConfiguration): Promise<string | null> => {
      if (configuration === null) return null;
      const liveSessions = Object.values(runtime.byTerminal).filter(
        (session) =>
          session.workspaceConfigurationId === configuration.id &&
          session.terminalConfigurationId === terminal.id &&
          isSessionLive(session.status),
      ).length;
      const running =
        liveSessions === 0
          ? ""
          : `\n\n${liveSessions} live session${
              liveSessions === 1 ? "" : "s"
            } for this terminal will be stopped.`;
      if (
        !window.confirm(
          `Remove “${terminal.displayName}” from this workspace?\n\nThis removes only the terminal pane from the current workspace. Project files are not changed.${running}`,
        )
      ) {
        return null;
      }
      const outcome = await deleteTerminal(configuration.id, terminal.id);
      if (outcome.configuration === null) return outcome.error;
      setConfiguration(outcome.configuration);
      void runtime.refreshWorkspace(outcome.configuration.id);
      return null;
    },
    [configuration, deleteTerminal, runtime.byTerminal, runtime.refreshWorkspace],
  );
  const addPane =
    inWorkspace && route.mode === "proofspace" && configuration !== null
      ? {
          runtimes: runtimes.runtimes,
          refusal: addPaneRefusal(configuration, machineLimit ?? undefined),
          busy: addingTerminal,
          error: addPaneError,
          onAdd: handleAddPane,
        }
      : null;
  const paneArrangement = usePaneArrangement(
    addPane !== null && configuration !== null ? configuration.id : null,
    configuration?.terminals.map((terminal) => terminal.id) ?? [],
    configuration?.layout.columns ?? 2,
  );

  // The project whose files the right rail shows. It *follows* whatever is
  // open — never a folder the rail was separately pointed at.
  const railProjectId =
    route.mode === "proofswarm"
      ? (swarmProject?.id ?? null)
      : (selected?.id ?? null);

  const selectedCheckWorkspace =
    route.mode === "proofcheck"
      ? proofCheckWorkspaces.workspaces?.find(
          (workspace) => workspace.id === proofCheckSelectedId,
        ) ?? null
      : null;
  const shellDockProjectId =
    route.mode === "proofswarm"
      ? swarmProject?.id ?? null
      : route.mode === "proofcheck" && selectedCheckWorkspace !== null
        ? fixHandoffProjectId(selectedCheckWorkspace, projects)
        : selected?.id ?? null;
  const shellDockProject =
    projects.find((project) => project.id === shellDockProjectId) ?? null;
  const shellFiles = useProjectFiles(shellDockProject?.id ?? null);

  // Which product's sidebar the shell shows. Every product has its own —
  // ProofSpace and ProofSwarm share the workspace tree with different words,
  // Check and Agent bring their own lists — and the non-product routes
  // (Dashboard, Routines, Skills, Plugins, the account page) keep ProofSpace's, since
  // the sidebar belongs to the shell and one of the four must always show.
  const sidebarProduct = currentProductTab ?? "proofspace";
  const activeNav =
    view === "settings"
      ? (settingsSection === "remote" ? "remote" : null)
      : route.mode === "release"
        ? "release"
      : route.mode === "updates"
        ? "updates"
      : route.mode === "skills"
        ? "skills"
        : route.mode === "plugins"
          ? "plugins"
          : route.mode === "routines"
            ? "routines"
            : route.mode === "dashboard"
              ? "dashboard"
              : null;

  const sidebarChrome = {
    activeNav,
    collapsed: layout.railForced,
    hidden: layout.layout.sidebarCollapsed,
    settingsOpen: view === "settings",
    onOpenSettings: openSettings,
    onOpenDashboard: () => {
      setView("workspaces");
      navigateProduct({ mode: "dashboard" });
    },
    onOpenUpdates: () => {
      setView("workspaces");
      navigateProduct({ mode: "updates" });
    },
    onOpenRelease: () => {
      setView("workspaces");
      navigateProduct({ mode: "release" });
    },
    // The account row leads to the account page — who, what plan, sign
    // out — not into configuration.
    onOpenAccount: openAccount,
    onOpenSkills: () => {
      setView("workspaces");
      navigateProduct({ mode: "skills" });
    },
    onOpenPlugins: () => {
      setView("workspaces");
      navigateProduct({ mode: "plugins" });
    },
    onOpenRoutines: () => {
      setView("workspaces");
      navigateProduct({ mode: "routines" });
    },
    onOpenRemoteAccess: openRemoteAccess,
    // The footer's account row: who is signed in, and on what plan. The
    // shell only renders past the gates, so the session is real here —
    // the fallbacks are for the type, not for a state that occurs.
    account: {
      name: accountDisplayName(auth.session),
      plan: auth.session?.plan ?? "free",
    },
  } as const;

  const activeContentKey =
    view === "settings"
      ? `settings:${settingsSection}`
      : route.mode === "dashboard"
        ? "dashboard"
        : route.mode === "updates"
          ? "updates"
        : route.mode === "account"
        ? "account"
        : route.mode === "agent"
          ? "agent"
          : route.mode === "routines"
            ? "routines"
            : route.mode === "skills"
              ? "skills"
              : route.mode === "plugins"
                ? "plugins"
                : route.mode === "proofcheck"
                  ? "proofcheck"
                  : route.mode === "proofswarm"
                    ? `swarm:${route.swarmId ?? "new"}`
                    : inWorkspace && selected
                      ? `workspace:${selected.id}:${workspaceView}`
                      : route.mode === "proofspace"
                        ? `proofspace:${route.workspaceId ?? "setup"}`
                        : route.mode;

  return (
    <div
      className="app"
      data-rail={layout.railForced}
      data-sidebar-hidden={layout.layout.sidebarCollapsed}
      data-product={route.mode}
      // Settings takes the whole window, the way the reference does: its own
      // nav *replaces* the app sidebar rather than sitting beside it, so there
      // are never two navs on screen competing to be the index.
      data-settings={view === "settings"}
    >
      <Titlebar
        title="ProofStack"
        sidebarHidden={layout.layout.sidebarCollapsed}
        onToggleSidebar={() =>
          layout.setSidebarCollapsed(!layout.layout.sidebarCollapsed)
        }
        dockOpen={
          commandCenterOwnsDock
            ? layout.layout.dockOpen
            : route.mode === "proofswarm"
              ? swarmDockOpen
              : shellDockOpen
        }
        onToggleDock={
          currentProductTab === null || view === "settings"
            ? null
            : () => {
                if (commandCenterOwnsDock) {
                  if (layout.layout.dockOpen) layout.setDockOpen(false);
                  else layout.showDockTab("code");
                } else if (route.mode === "proofswarm") {
                  if (swarmDockOpen) setSwarmDockOpen(false);
                  else {
                    setSwarmDockTab("code");
                    setSwarmDockOpen(true);
                  }
                } else if (shellDockOpen) {
                  setShellDockOpen(false);
                  setShellDockMaximized(false);
                } else {
                  setShellDockOpen(true);
                }
              }
        }
        productTab={currentProductTab}
        onSelectProduct={handleSelectProduct}
        addPane={addPane}
        paneLayout={
          paneArrangement.visible
            ? {
                nextLabel: paneArrangement.nextLabel,
                onCycle: paneArrangement.cycleLayout,
              }
            : null
        }
        bell={{
          notices: notifications.notices,
          unreadCount: notifications.unreadCount,
          bellPulse: notifications.bellPulse,
          onJump: (notice) => {
            // By notice id: FinishedNotice.id is the session id, and passing
            // the terminal id here is why acting on a notice never cleared it.
            notifications.dismiss(notice.id);
            void handleJumpToPane(notice.workspaceId, notice.terminalId);
          },
          onDismiss: notifications.dismiss,
          onMarkAllRead: notifications.markAllRead,
        }}
      />

      <div className="app__body">
        {sidebarProduct === "swarm" ? (
          <WorkspaceSidebar
            {...sidebarChrome}
            // The Swarm tab's sidebar: its own records under its own word.
            heading="Swarms"
            newItemLabel="New swarm"
            emptyTitle="No swarms yet"
            emptyText="Set up a swarm and its agents are briefed and launched together."
            emptyActionLabel="Set up a swarm"
            projects={projects}
            configurations={swarmConfigurations}
            currentId={route.mode === "proofswarm" ? route.swarmId : null}
            activity={activity}
            runtimes={runtimes.runtimes}
            onNewWorkspace={startSwarmSetup}
            onOpenWorkspace={(entry) => void handleOpenWorkspace(entry)}
            onDeleteWorkspace={(entry) => void handleDeleteWorkspace(entry)}
            onRenameWorkspace={(entry, name) => void handleRenameWorkspace(entry, name)}
          />
        ) : sidebarProduct === "check" ? (
          <CheckSidebar
            {...sidebarChrome}
            workspaces={proofCheckWorkspaces.workspaces}
            selectedId={proofCheckSelectedId}
            onSelect={setProofCheckSelectedId}
            onNew={startCheckSetup}
            onDelete={handleDeleteProofCheckWorkspace}
          />
        ) : sidebarProduct === "agent" ? (
          <AgentSidebar
            {...sidebarChrome}
            agents={agents}
            liveIds={agentLiveIds}
            activeId={activeAgent?.id ?? null}
            onSelect={selectAgent}
            onNew={startAgentSetup}
            onDelete={deleteAgent}
          />
        ) : (
          <WorkspaceSidebar
            {...sidebarChrome}
            // The ProofSpace tab's sidebar: its workspaces, and the one way
            // to make another.
            heading="Workspaces"
            newItemLabel="New workspace"
            emptyTitle="No workspaces yet"
            emptyText="Set up a workspace and its panes are saved for every return."
            emptyActionLabel="Set up a workspace"
            configurations={proofSpaceConfigurations}
            projects={projects}
            // One current destination, and it is whichever the route names. A
            // ProofSpace configuration stays selected while ProofSwarm is open —
            // so returning to it is instant — but it is not "here" any more, and
            // marking both rows current left no way to tell which one was.
            currentId={route.mode === "proofspace" ? configuration?.id ?? null : null}
            activity={activity}
            runtimes={runtimes.runtimes}
            onNewWorkspace={startProofSpaceSetup}
            onOpenWorkspace={(entry) => void handleOpenWorkspace(entry)}
            onDeleteWorkspace={(entry) => void handleDeleteWorkspace(entry)}
            onRenameWorkspace={(entry, name) => void handleRenameWorkspace(entry, name)}
          />
        )}

      <main
        className="app__main"
        data-workspace={inWorkspace}
        data-global-dock={shellDockVisible}
        data-global-dock-maximized={shellDockVisible && shellDockOpen && shellDockMaximized}
      >
        <div className="app__view-transition" key={activeContentKey}>
          <Suspense fallback={null}>
            {/* Settings is checked first on purpose: it lifts over whatever
                product is open (see `navigate`), and the shell hides the sidebar
                the moment view becomes "settings" — so if a route branch below
                won first, the sidebar would vanish and nothing would replace it. */}
            {view === "settings" ? (
              <Settings
                initialSection={settingsSection === "remote" ? "remote" : undefined}
                auth={auth}
                workspacesCount={saved.configurations.length}
                // Settings is where an operator can opt a discovered CLI into
                // the default-agent role, so keep the full machine roster
                // here. Workspace launch surfaces still use the curated list.
                runtimes={runtimes.all}
                runtimesLoading={runtimes.loading}
                runtimesError={runtimes.error}
                onRefreshRuntimes={runtimes.refresh}
                onRuntimesChanged={runtimes.replace}
                onBack={() => navigate("workspaces")}
              />
            ) : route.mode === "dashboard" ? (
              <Dashboard activity={tokenActivity} />
            ) : route.mode === "release" ? (
              <ReleaseGuard projects={projects} />
            ) : route.mode === "updates" ? (
              <Updates />
            ) : route.mode === "account" ? (
              <Profile
                auth={auth}
                workspacesCount={saved.configurations.length}
                onBack={closeAccount}
              />
            ) : route.mode === "agent" ? (
              <AgentChat
                runtimes={runtimes.runtimes}
                runtimesLoading={runtimes.loading}
                onRefreshRuntimes={runtimes.refresh}
                runtime={agentRuntime}
                agent={activeAgent}
                projectPath={selected?.canonicalPath ?? null}
                composing={agentComposing}
                onComposingChange={setAgentComposing}
                onSetupCreate={createAgent}
                onAgentChange={updateAgent}
                chats={agentChats}
                onChatsChange={persistAgentChats}
                onDeleteChat={deleteChat}
                activeChatId={agentActiveChatId}
                onActiveChatChange={selectAgentChat}
                section={agentSection}
                onSectionChange={setAgentSection}
                pendingSkillCommand={pendingAgentSkill}
                onPendingSkillConsumed={() => setPendingAgentSkill(null)}
              />
            ) : route.mode === "routines" ? (
              <Routines projects={projects} runtimes={runtimes.runtimes} />
            ) : route.mode === "skills" ? (
              <Skills
                runtimes={runtimes.runtimes}
                projectPath={selected?.canonicalPath ?? null}
                projectId={selected?.id ?? null}
                runtime={runtime}
                onUseInAgentChat={useSkillInAgentChat}
              />
            ) : route.mode === "plugins" ? (
              <Plugins />
            ) : route.mode === "proofcheck" ? (
              <ProofCheck
                projects={projects}
                api={proofCheckWorkspaces}
                selectedId={proofCheckSelectedId}
                onSelect={setProofCheckSelectedId}
                composing={proofCheckComposing}
                onComposingChange={setProofCheckComposing}
                runtimes={runtimes.all}
                onOpenAgentSettings={openSettings}
                onFixFinding={handleFixProofCheckFinding}
                onFixWithSwarm={(_projectId, mission) => {
                  setPendingSwarmMission(mission);
                  navigateProduct({ mode: "proofswarm", swarmId: null });
                }}
              />
            ) : route.mode === "proofswarm" ? (
              <ProofSwarm
                projects={projects}
                workspaceConfigurations={saved.configurations}
                onOpenAgentSession={focusAgentSession}
                project={
                  route.swarmId !== null && swarmConfiguration?.id === route.swarmId
                    ? swarmProject
                    : null
                }
                configuration={
                  route.swarmId !== null && swarmConfiguration?.id === route.swarmId
                    ? swarmConfiguration
                    : null
                }
                runtimes={runtimes.all}
                runtime={runtime}
                dockOpen={swarmDockOpen}
                dockTab={swarmDockTab}
                onDockOpenChange={setSwarmDockOpen}
                onDockTabChange={setSwarmDockTab}
                focusTerminalId={focusTerminalId}
                onFocusConsumed={() => setFocusTerminalId(null)}
                onAgentAttention={handleSwarmAgentAttention}
                onDashboard={recordDashboard}
                onAdvancingChange={setAdvancedByView}
                onPickFolder={pickAndOpen}
                onLaunch={handleLaunchSquad}
                onWorkspaceChanged={() => {
                  void saved.refresh().then((latest) => {
                    const current = latest.find(
                      (entry) => entry.id === swarmConfiguration?.id,
                    );
                    if (current !== undefined) setSwarmConfiguration(current);
                  });
                }}
                onExit={() => {
                  setView("workspaces");
                  navigateProduct({ mode: "proofswarm", swarmId: null });
                }}
                initialMission={pendingSwarmMission}
              />
            ) : inWorkspace &&
              selected &&
              workspaceView === "plan" &&
              workspace.planResult ? (
              <PlanReview
                result={workspace.planResult}
                run={workspace.plannerRun}
                events={workspace.plannerEvents}
                onEditRequest={() => setWorkspaceView("commandCenter")}
                onBackToProject={() => setWorkspaceView("commandCenter")}
              />
          ) : inWorkspace && selected && configuration ? (
            <CommandCenter
                project={selected}
                projects={projects}
                workspaceConfigurations={saved.configurations}
                onOpenAgentSession={focusAgentSession}
                layout={layout}
                runtimes={runtimes.runtimes}
                runtime={runtime}
                configuration={configuration}
                autoStartRequested={autoStartRequested}
                focusTerminalId={focusTerminalId}
                onFocusConsumed={() => setFocusTerminalId(null)}
                onPickPaneDir={handleChangePaneDir}
                onResetPaneDir={handleResetPaneDir}
                onDeleteTerminal={handleDeleteTerminal}
                paneArrangement={paneArrangement}
              />
            ) : route.mode === "proofspace" ? (
              <SetupWizard
                projects={projects}
                configurations={proofSpaceConfigurations}
                runtimes={runtimes.runtimes}
                machineLimit={machineLimit}
                busy={saved.busy}
                saveError={saved.error}
                onPickFolder={pickAndOpen}
                onCancel={() => {
                  setView("workspaces");
                  navigateProduct({ mode: "proofspace", workspaceId: null });
                }}
                onCreate={(path, draft) => void handleCreateWorkspace(path, draft)}
              />
            ) : null}
          </Suspense>
        </div>
        {shellDockVisible ? (
          <WorkspaceDock
            open={shellDockOpen}
            tabs={["code"]}
            tab="code"
            width={shellDockWidth}
            maximized={shellDockMaximized}
            onTabChange={() => undefined}
            onClose={() => {
              setShellDockOpen(false);
              setShellDockMaximized(false);
            }}
            onResize={(width) => setShellDockWidth(clampDockWidth(width))}
            onToggleMaximize={() => setShellDockMaximized((current) => !current)}
          >
            {shellDockProject !== null ? (
              <CodePanel
                key={shellDockProject.id}
                files={shellFiles}
                projectName={shellDockProject.name}
              />
            ) : (
              <div className="code__empty">
                <strong>No project selected</strong>
                <p className="code__emptyhint">Open a workspace to browse its files.</p>
              </div>
            )}
          </WorkspaceDock>
        ) : null}
      </main>

        {layout.layout.fileRailOpen ? (
          <FileRail
            projectId={railProjectId}
            onOpenFile={() => layout.showDockTab("code")}
          />
        ) : null}
      </div>

      {route.mode === "agent" ? null : <StatusBar
        // Labels only — the count comes from the sampler, which sees every
        // workspace rather than just the one on screen.
        sessions={Object.values(runtime.byTerminal).filter((session) =>
          isSessionLive(session.status),
        )}
        runtimes={runtimes.runtimes}
        activeTasks={Object.values(activity).reduce(
          (total, entry) => total + entry.live,
          0,
        )}
        onKillSession={(sessionId) => void runtime.stopSession(sessionId)}
        // Undo restarts panes, which only the workspace that owns them can do.
        // Wired to null until that path exists rather than showing a button
        // that would silently do nothing.
        onUndoKillAll={null}
        onOpenSettings={openSettings}
      />}

      {/* Notices live behind the titlebar bell now — a pile of pop-ups in the
          bottom corner blocked the view it was reporting on. */}

      <CommandPalette
        open={paletteOpen}
        commands={paletteCommands}
        onClose={() => setPaletteOpen(false)}
      />
    </div>
  );
}

export default App;
