import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useState,
} from "react";
import { applyTheme, readPreference, systemTheme } from "../workspace/theme";
import type { AuthController } from "../workspace/useAuth";
import { Button } from "../components/Button";
import { AgentsPanel } from "../components/settings/AgentsPanel";
import { ComputerUsePanel } from "../components/settings/ComputerUsePanel";
import { SimulatorSettingsPanel } from "../components/settings/SimulatorPanel";
import { PluginsPanel } from "../components/settings/PluginsPanel";
import { ProviderAccounts } from "../components/settings/ProviderAccounts";
import { ProvidersPanel } from "../components/settings/ProvidersPanel";
import { RemoteAccess } from "./RemoteAccess";
import {
  ArrowLeftIcon,
  BellIcon,
  CheckIcon,
  CloseIcon,
  KeyIcon,
  MonitorIcon,
  MoonIcon,
  PlugIcon,
  SearchIcon,
  ShieldCheckIcon,
  SoundIcon,
  SunIcon,
  TerminalIcon,
  UserIcon,
} from "../components/Icons";
import {
  configureAgent,
  errorMessage,
  modelCatalog,
  openDocumentation,
  providerSettings,
  resetAgent,
} from "../lib/api";
import {
  playChime,
  readNotificationSettings,
  writeNotificationSettings,
  type NotificationSettings,
} from "../workspace/chime";
import {
  type AgentOverride,
  type CredentialStatus,
  type ModelCatalog,
  type RuntimeDetection,
} from "../types";

const Profile = lazy(() =>
  import("./Profile").then((module) => ({ default: module.Profile })),
);

/**
 * The settings sections, organized into logical groups.
 */
const SECTIONS = [
  {
    group: "AI capabilities",
    items: [
      { id: "agents", label: "Agents & Runtimes", badge: null },
      { id: "plugins", label: "Plugins & MCP", badge: null },
      { id: "computerUse", label: "Computer Use", badge: null },
      { id: "simulator", label: "iOS Simulator", badge: "macOS" },
      { id: "accounts", label: "AI Provider Accounts", badge: "Optional" },
      { id: "providers", label: "Model Providers", badge: null },
    ],
  },
  {
    group: "System & Interface",
    items: [
      { id: "appearance", label: "Appearance & Theme", badge: null },
      { id: "notifications", label: "Notifications & Audio", badge: null },
      { id: "remote", label: "Remote Access", badge: null },
    ],
  },
  {
    group: "Account",
    items: [{ id: "profile", label: "Profile", badge: null }],
  },
] as const;

type SectionId =
  | "remote"
  | (typeof SECTIONS)[number]["items"][number]["id"];

/** Title and context shown above every panel. */
const HEADINGS: Record<SectionId, { title: string; category: string; lede: string }> = {
  remote: {
    category: "System & Interface",
    title: "Remote Access",
    lede: "Control and monitor your running agents and sessions securely from the iPhone companion app.",
  },
  agents: {
    category: "AI capabilities",
    title: "Agents & Runtimes",
    lede: "Configure local coding-agent CLIs, execution permissions, and third-party gateway mappings.",
  },
  plugins: {
    category: "AI capabilities",
    title: "Plugins & MCP Servers",
    lede: "Connected tools, accounts, and MCP services available to your coding agents.",
  },
  computerUse: {
    category: "AI capabilities",
    title: "Computer Use",
    lede: "Let a directed Agent operate this Mac: open apps, click, type, and read the screen. Off until you enable it and grant Accessibility and Screen Recording to FlagForge AI.",
  },
  simulator: {
    category: "AI capabilities",
    title: "iOS Simulator",
    lede: "Boot, slim, and embed Apple’s iOS Simulator beside Code. Screen Recording captures the Simulator window; Accessibility forwards taps and keys. Slimming never touches host macOS daemons.",
  },
  accounts: {
    category: "AI capabilities",
    title: "AI Provider Accounts",
    lede: "Switch between multiple workspaces or login identities on the same machine.",
  },
  providers: {
    category: "AI capabilities",
    title: "Model Providers",
    lede: "API keys for the LLM providers used for planning and coordination. Stored in the OS secure credential store.",
  },
  appearance: {
    category: "System & Interface",
    title: "Appearance & Theme",
    lede: "Customize interface theme and visual preferences with precision contrast tokens.",
  },
  notifications: {
    category: "System & Interface",
    title: "Notifications & Audio",
    lede: "Audio cues and notification alerts when an agent finishes running or requests operator input.",
  },
  profile: {
    category: "Account",
    title: "Profile",
    lede: "Manage your account details, plan, and sign-in.",
  },
};

function sectionIcon(id: SectionId) {
  switch (id) {
    case "remote":
      return <ShieldCheckIcon size={16} />;
    case "agents":
      return <TerminalIcon size={16} />;
    case "plugins":
      return <PlugIcon size={16} />;
    case "computerUse":
      return <MonitorIcon size={16} />;
    case "simulator":
      return <MonitorIcon size={16} />;
    case "accounts":
      return <UserIcon size={16} />;
    case "providers":
      return <KeyIcon size={16} />;
    case "appearance":
      return <SunIcon size={16} />;
    case "notifications":
      return <BellIcon size={16} />;
    case "profile":
      return <UserIcon size={16} />;
  }
}

type SettingsProps = {
  /** Opens directly on the Remote Access panel. */
  initialSection?: "remote";
  auth: AuthController;
  workspacesCount: number;
  runtimes: RuntimeDetection[] | null;
  runtimesLoading: boolean;
  runtimesError: string | null;
  onRefreshRuntimes: () => void;
  onRuntimesChanged: (runtimes: RuntimeDetection[]) => void;
  onBack: () => void;
};

export function Settings({
  initialSection,
  auth,
  workspacesCount,
  runtimes,
  runtimesLoading,
  runtimesError,
  onRefreshRuntimes,
  onRuntimesChanged,
  onBack,
}: SettingsProps) {
  const firstSection: Exclude<SectionId, "profile"> = initialSection ?? "agents";
  const [section, setSection] = useState<SectionId>(firstSection);
  const [returnSection, setReturnSection] = useState<Exclude<SectionId, "profile">>(
    firstSection,
  );
  const [query, setQuery] = useState("");
  const [agentBusy, setAgentBusy] = useState(false);
  const [catalog, setCatalog] = useState<ModelCatalog | null>(null);
  const [statuses, setStatuses] = useState<CredentialStatus[]>([]);
  const [theme, setTheme] = useState(readPreference);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [notifications, setNotifications] = useState<NotificationSettings>(
    readNotificationSettings,
  );

  const updateNotifications = useCallback((next: NotificationSettings) => {
    setNotifications(next);
    writeNotificationSettings(next);
  }, []);

  useEffect(() => {
    Promise.all([modelCatalog(), providerSettings()])
      .then(([nextCatalog, nextStatuses]) => {
        setCatalog(nextCatalog);
        setStatuses(nextStatuses);
      })
      .catch((cause: unknown) => setLoadError(errorMessage(cause)));
  }, []);

  const applyStatus = useCallback(
    (providerId: string, status: CredentialStatus) => {
      setStatuses((current) =>
        current.map((entry) =>
          entry.providerId === providerId ? status : entry,
        ),
      );
    },
    [],
  );

  const handleConfigure = useCallback(
    (configuration: AgentOverride) => {
      setAgentBusy(true);
      return configureAgent(configuration)
        .then(onRuntimesChanged)
        .finally(() => setAgentBusy(false));
    },
    [onRuntimesChanged],
  );

  const handleResetAgent = useCallback(
    (agentId: string) => {
      setAgentBusy(true);
      return resetAgent(agentId)
        .then(onRuntimesChanged)
        .finally(() => setAgentBusy(false));
    },
    [onRuntimesChanged],
  );

  const groups = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (needle === "") return SECTIONS.map((g) => ({ ...g, items: [...g.items] }));
    return SECTIONS.map((group) => ({
      ...group,
      items: group.items.filter((item) =>
        `${item.label} ${HEADINGS[item.id].lede} ${HEADINGS[item.id].title}`.toLowerCase().includes(needle),
      ),
    })).filter((group) => group.items.length > 0);
  }, [query]);

  const heading = HEADINGS[section];

  return (
    <div className="sset">
      <nav className="sset__nav" aria-label="Settings navigation">
        <div className="sset__nav-top">
          <button
            type="button"
            className="sset__back"
            onClick={onBack}
            title="Return to workspaces (Esc)"
          >
            <ArrowLeftIcon size={14} />
            <span>Back to app</span>
          </button>
        </div>

        <div className="sset__search">
          <SearchIcon size={14} />
          <input
            type="search"
            className="sset__search-input"
            placeholder="Search settings…"
            aria-label="Search settings"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") setQuery("");
            }}
          />
          {query.trim().length > 0 ? (
            <button
              type="button"
              className="sset__search-clear"
              aria-label="Clear search"
              onClick={() => setQuery("")}
            >
              <CloseIcon size={12} />
            </button>
          ) : null}
        </div>

        <div className="sset__nav-sections">
          {groups.length === 0 ? (
            <div className="sset__no-match">
              <p className="sset__no-match-text">No settings found</p>
              <p className="sset__no-match-sub">Try searching for a different keyword.</p>
            </div>
          ) : (
            groups.map((group) => (
              <div className="sset__group" key={group.group}>
                <p className="sset__group-label">{group.group}</p>
                <div className="sset__group-items">
                  {group.items.map((item) => {
                    const isCurrent = item.id === section;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        className="sset__item"
                        data-current={isCurrent}
                        aria-current={isCurrent ? "page" : undefined}
                        onClick={() => {
                          if (item.id === "profile") {
                            if (section !== "profile") setReturnSection(section);
                            setSection("profile");
                            return;
                          }
                          setReturnSection(item.id);
                          setSection(item.id);
                        }}
                      >
                        <span className="sset__item-icon" aria-hidden="true">
                          {sectionIcon(item.id)}
                        </span>
                        <span className="sset__item-label">{item.label}</span>
                        {item.badge !== null ? (
                          <span className="sset__item-badge">{item.badge}</span>
                        ) : null}
                      </button>
                    );
                  })}
                </div>
              </div>
            ))
          )}
        </div>
      </nav>

      <main className="sset__body">
        {section === "profile" ? (
          <Suspense fallback={<div className="sset__inner">Loading profile…</div>}>
            <Profile
              auth={auth}
              workspacesCount={workspacesCount}
              backLabel="Settings"
              onBack={() => setSection(returnSection)}
            />
          </Suspense>
        ) : null}
        <div className="sset__inner" hidden={section === "profile"}>
          <header className="sset__head">
            <div className="sset__head-eyebrow">
              <span>Settings</span>
              <span className="sset__head-divider">/</span>
              <span>{heading.category}</span>
            </div>
            <div className="sset__head-main">
              <h1 className="sset__title">
                {heading.title}
                {section === "accounts" ? (
                  <span className="sset__title-badge">Optional</span>
                ) : null}
              </h1>
              <p className="sset__lede">{heading.lede}</p>
            </div>
          </header>

          {loadError ? (
            <div className="alert alert--error" role="alert">
              <p>{loadError}</p>
            </div>
          ) : null}

          <div className="sset__panel">
            {section === "remote" ? <RemoteAccess /> : null}

            {section === "agents" ? (
              <AgentsPanel
                runtimes={runtimes}
                loading={runtimesLoading}
                error={runtimesError}
                busy={agentBusy}
                onRefresh={onRefreshRuntimes}
                onConfigure={handleConfigure}
                onReset={handleResetAgent}
                onOpenDocumentation={(url) => {
                  void openDocumentation(url);
                }}
              />
            ) : null}

            {section === "plugins" ? (
              <PluginsPanel
                runtimes={runtimes ?? []}
                loading={runtimesLoading}
                error={runtimesError}
                onRefreshRuntimes={onRefreshRuntimes}
                heading={false}
              />
            ) : null}

            {section === "computerUse" ? <ComputerUsePanel /> : null}

            {section === "simulator" ? <SimulatorSettingsPanel /> : null}

            {section === "accounts" ? (
              <ProviderAccounts runtimes={runtimes} />
            ) : null}

            {section === "appearance" ? (
              <div className="themepick">
                <div className="themepick__grid" role="radiogroup" aria-label="Color theme">
                  {(
                    [
                      {
                        id: "system",
                        name: "System default",
                        desc: "Automatically adapts to your system appearance setting.",
                        icon: <MonitorIcon size={16} />,
                      },
                      {
                        id: "dark",
                        name: "Dark mode",
                        desc: "Deep neutral dark surfaces engineered for long coding sessions.",
                        icon: <MoonIcon size={16} />,
                      },
                      {
                        id: "light",
                        name: "Light mode",
                        desc: "High-contrast clean surfaces for bright workspaces.",
                        icon: <SunIcon size={16} />,
                      },
                    ] as const
                  ).map((option) => {
                    const isSelected = theme === option.id;
                    const previewTheme =
                      option.id === "system" ? systemTheme() : option.id;

                    return (
                      <button
                        key={option.id}
                        type="button"
                        role="radio"
                        aria-checked={isSelected}
                        className="themepick__card"
                        data-selected={isSelected}
                        onClick={() => {
                          setTheme(option.id);
                          applyTheme(option.id);
                        }}
                      >
                        <div
                          className="themepick__preview"
                          data-theme-preview={previewTheme}
                        >
                          <div className="themepick__preview-window">
                            <div className="themepick__preview-dots">
                              <span />
                              <span />
                              <span />
                            </div>
                            <div className="themepick__preview-body">
                              <div className="themepick__preview-side">
                                <span className="themepick__preview-line themepick__preview-line--short" />
                                <span className="themepick__preview-line" />
                                <span className="themepick__preview-line" />
                              </div>
                              <div className="themepick__preview-main">
                                <div className="themepick__preview-card">
                                  <span className="themepick__preview-accent-dot" />
                                </div>
                                <div className="themepick__preview-card" />
                              </div>
                            </div>
                          </div>
                        </div>

                        <div className="themepick__info">
                          <div className="themepick__label-row">
                            <span className="themepick__icon">{option.icon}</span>
                            <span className="themepick__name">{option.name}</span>
                            {isSelected ? (
                              <span className="themepick__check" aria-hidden="true">
                                <CheckIcon size={13} />
                              </span>
                            ) : null}
                          </div>
                          <p className="themepick__desc">{option.desc}</p>
                        </div>
                      </button>
                    );
                  })}
                </div>
              </div>
            ) : null}

            {section === "notifications" ? (
              <div className="notif">
                <div className="notif__card">
                  <div className="notif__section">
                    <div className="notif__header-row">
                      <div className="notif__icon-box" aria-hidden="true">
                        <BellIcon size={18} />
                      </div>
                      <div className="notif__text-block">
                        <h3 className="notif__title">Task Completion Chime</h3>
                        <p className="notif__desc">
                          Play an audio chime whenever a background agent, swarm mission, or terminal task finishes working.
                        </p>
                      </div>
                      <button
                        type="button"
                        className="notif__switch"
                        role="switch"
                        aria-checked={notifications.sound}
                        onClick={() =>
                          updateNotifications({
                            ...notifications,
                            sound: !notifications.sound,
                          })
                        }
                      >
                        <span className="notif__switch-track">
                          <span className="notif__switch-thumb" />
                        </span>
                      </button>
                    </div>
                  </div>

                  <div
                    className="notif__section notif__section--volume"
                    data-disabled={!notifications.sound}
                  >
                    <div className="notif__header-row">
                      <div className="notif__icon-box" aria-hidden="true">
                        <SoundIcon size={18} />
                      </div>
                      <div className="notif__text-block">
                        <h3 className="notif__title">Chime Volume</h3>
                        <p className="notif__desc">
                          Adjust output volume for completion audio alerts.
                        </p>
                      </div>
                      <div className="notif__volume-controls">
                        <input
                          type="range"
                          min={0}
                          max={100}
                          step={5}
                          className="notif__slider"
                          value={Math.round(notifications.volume * 100)}
                          disabled={!notifications.sound}
                          aria-label="Chime volume"
                          onChange={(event) =>
                            updateNotifications({
                              ...notifications,
                              volume: Number(event.target.value) / 100,
                            })
                          }
                        />
                        <span className="notif__volume-value">
                          {Math.round(notifications.volume * 100)}%
                        </span>
                        <Button
                          variant="secondary"
                          compact
                          disabled={!notifications.sound}
                          onClick={() => playChime(notifications)}
                        >
                          Test Sound
                        </Button>
                      </div>
                    </div>
                  </div>
                </div>

                <div className="notif__hint">
                  <p className="notif__hint-text">
                    Notification settings are persisted across sessions in your local client storage.
                  </p>
                </div>
              </div>
            ) : null}

            {section === "providers" ? (
              <ProvidersPanel
                catalog={catalog}
                statuses={statuses}
                onSave={applyStatus}
                onRemove={applyStatus}
              />
            ) : null}
          </div>
        </div>
      </main>
    </div>
  );
}
