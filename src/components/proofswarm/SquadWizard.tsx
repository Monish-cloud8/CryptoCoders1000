import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { SquadWizardRoster } from "./SquadWizardRoster";
import { SquadWizardMissionField } from "./SquadWizardMissionField";
import { SquadWizardContext } from "./SquadWizardContext";
import {
  AlertIcon,
  SwarmIcon,
  CloseIcon,
  FolderIcon,
  SparkIcon,
  ChevronIcon,
} from "../Icons";
import "../setup/WorkspaceSetup.css";
import { autoPermissions, errorMessage } from "../../lib/api";
import { readChoices } from "../../workspace/onboarding";
import {
  emptyDraft,
  MAX_SWARM_NAME_CHARS,
  presetById,
  presetSize,
  squadIssues,
  toLaunchSpec,
  withDetectedRuntimes,
  withDirectory,
  type SquadWizardDraft,
} from "../../workspace/squadWizard";
import type {
  ProjectRecord,
  RuntimeDetection,
  SquadLaunchSpec,
  SwarmDashboard,
} from "../../types";

type SquadWizardProps = {
  project: ProjectRecord | null;
  projects: ProjectRecord[];
  runtimes: RuntimeDetection[] | null;
  capacity: { live: number; maximum: number } | null;
  onPickFolder: () => Promise<ProjectRecord | null>;
  onCancel: () => void;
  onLaunch: (
    projectId: string,
    spec: SquadLaunchSpec,
  ) => Promise<SwarmDashboard>;
  onLaunched: (dashboard: SwarmDashboard) => void;
  initialMission?: string | null;
};

interface MissionTemplate {
  id: string;
  label: string;
  name: string;
  mission: string;
}

const MISSION_TEMPLATES: ReadonlyArray<MissionTemplate> = [
  {
    id: "feature",
    label: "Build a feature",
    name: "Full-Stack Feature",
    mission: "Design, implement, and verify a complete end-to-end feature in this project:\n- Review existing architecture and data flow\n- Implement backend APIs and frontend UI components with high craft polish\n- Add thorough unit and integration test coverage\n- Verify CI builds and ensure zero regressions",
  },
  {
    id: "security",
    label: "Fix bugs",
    name: "Security Audit & Bug Sweep",
    mission: "Perform a comprehensive security audit and defect sweep across the repository:\n- Inspect authentication, input validation, and data serialization\n- Identify and remediate high-priority vulnerabilities and edge cases\n- Verify with reproduction tests before and after fixes\n- Document changes cleanly with atomic commits",
  },
  {
    id: "refactor",
    label: "Refactor",
    name: "Core Architecture Refactor",
    mission: "Refactor core subsystems to improve maintainability, performance, and type safety:\n- Simplify complex control flows and reduce coupling\n- Preserve existing public API contracts and behaviors\n- Run full test suite as evidence of zero regressions\n- Update relevant documentation and type definitions",
  },
  {
    id: "tests",
    label: "Add tests",
    name: "Test Suite Expansion",
    mission: "Expand automated test coverage across all critical code paths:\n- Write robust unit tests for unverified functions and edge cases\n- Add end-to-end integration scenarios with mock fixtures\n- Measure and report test execution speed and coverage improvements\n- Keep tests deterministic and isolated",
  },
  {
    id: "redesign",
    label: "Improve UI",
    name: "Modern UI/UX Overhaul",
    mission: "Redesign the user interface with high-end aesthetic craft, fluid transitions, and accessible ergonomics:\n- Refine typography, dark-mode surfaces, and subtle 1px hairlines\n- Implement smooth micro-interactions and keyboard shortcuts\n- Audit responsiveness and eliminate visual layout shifts\n- Verify WCAG AA contrast compliance across all components",
  },
];

/**
 * The swarm setup surface.
 *
 * It is a document, not a dashboard: one column on the app's own ground, four
 * hairline-separated questions — where the swarm works, what it is asked to do,
 * who runs it, and what else they should have in hand — and one filled button
 * at the floor. Every control a swarm needs is here; nothing else is, because
 * a card around every field made nine boxes where the page has one decision.
 */
export function SquadWizard({
  project,
  projects,
  runtimes,
  capacity,
  onPickFolder,
  onCancel,
  onLaunch,
  onLaunched,
  initialMission = null,
}: SquadWizardProps) {
  const configuredDefaultId = useMemo(() => readChoices().defaultAgentId, []);

  const [draft, setDraft] = useState<SquadWizardDraft>(() => {
    const empty = emptyDraft(project, runtimes, configuredDefaultId);
    return initialMission === null
      ? empty
      : { ...empty, mission: initialMission };
  });
  const permissionModeTouched = useRef(false);
  const [autoModeSupportedIds, setAutoModeSupportedIds] = useState<Set<string> | null>(null);

  const [showIssues, setShowIssues] = useState(false);
  const [busy, setBusy] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [confirmCancel, setConfirmCancel] = useState(false);
  const [pickError, setPickError] = useState<string | null>(null);
  const [launchError, setLaunchError] = useState<string | null>(null);

  // Optional mission starters.
  const [startersOpen, setStartersOpen] = useState(false);
  const [briefPrompt, setBriefPrompt] = useState("");

  useEffect(() => {
    setDraft((current) =>
      withDetectedRuntimes(current, runtimes, configuredDefaultId),
    );
  }, [runtimes, configuredDefaultId]);

  useEffect(() => {
    let active = true;
    void autoPermissions()
      .then((view) => {
        if (!active) return;
        setAutoModeSupportedIds(new Set(view.swarmSupportedAgentIds));
        if (!permissionModeTouched.current) {
          setDraft((current) => ({
            ...current,
            permissionMode: view.enabled ? "auto" : "ask",
          }));
        }
      })
      .catch(() => {
        // Rust validates support again before creating any panes.
      });
    return () => { active = false; };
  }, []);

  const context = { runtimes, workspaceProject: project, capacity };
  const allIssues = squadIssues(draft, context);
  const canContinue = allIssues.length === 0;

  const preset = presetById(draft.presetId);
  const chosen =
    projects.find((entry) => entry.id === draft.projectId) ??
    (project?.id === draft.projectId ? project : null);
  const autoModeUnavailable = useMemo(() => {
    if (draft.permissionMode !== "auto" || autoModeSupportedIds === null) return [];
    const names = new Map(
      (runtimes ?? []).map((runtime) => [runtime.runtimeId, runtime.displayName] as const),
    );
    return [
      ...new Set(
        draft.members
          .filter(
            (member) =>
              member.runtimeId !== "" && !autoModeSupportedIds.has(member.runtimeId),
          )
          .map((member) => names.get(member.runtimeId) ?? member.runtimeId),
      ),
    ];
  }, [autoModeSupportedIds, draft.members, draft.permissionMode, runtimes]);

  const updateDraft = useCallback(
    (change: (current: SquadWizardDraft) => SquadWizardDraft) => {
      setDirty(true);
      setConfirmCancel(false);
      setDraft(change);
    },
    [],
  );

  const requestCancel = useCallback(() => {
    if (!dirty) {
      onCancel();
      return;
    }
    setConfirmCancel(true);
  }, [dirty, onCancel]);

  const selectDirectory = useCallback(
    (next: ProjectRecord) => {
      setPickError(null);
      updateDraft((current) => {
        const previous =
          projects.find((entry) => entry.id === current.projectId) ??
          (project?.id === current.projectId ? project : null);
        return withDirectory(current, next, previous?.name);
      });
    },
    [projects, project, updateDraft],
  );

  const handlePickFolder = useCallback(async () => {
    setPickError(null);
    try {
      const picked = await onPickFolder();
      if (picked !== null) selectDirectory(picked);
    } catch (cause: unknown) {
      setPickError(errorMessage(cause));
    }
  }, [onPickFolder, selectDirectory]);

  const launch = useCallback(async () => {
    if (allIssues.length > 0) {
      setShowIssues(true);
      return;
    }
    if (autoModeUnavailable.length > 0) {
      setLaunchError(
        `Auto mode is not available for ${autoModeUnavailable.join(", ")}. Choose Ask before actions or select another CLI.`,
      );
      return;
    }
    setBusy(true);
    setLaunchError(null);
    try {
      const dashboard = await onLaunch(draft.projectId, toLaunchSpec(draft));
      onLaunched(dashboard);
    } catch (cause: unknown) {
      setLaunchError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }, [allIssues, autoModeUnavailable, draft, onLaunch, onLaunched]);

  const applyTemplate = (template: MissionTemplate) => {
    updateDraft((current) => ({
      ...current,
      name: template.name,
      mission: template.mission,
      acceptedMentions: [],
    }));
    setStartersOpen(false);
  };

  const applyBrief = () => {
    const prompt = briefPrompt.trim();
    if (!prompt) return;

    const title = prompt
      .replace(/^(build|create|make|refactor|fix|implement|add)\s+/i, "")
      .slice(0, 40)
      .trim();
    const cleanName = title ? title.charAt(0).toUpperCase() + title.slice(1) : "Swarm Project";

    const brief = [
      `Mission: ${prompt}`,
      "",
      "Key Objectives & Standards:",
      "- Examine existing repository codebase and module contracts",
      "- Implement changes with atomic, verifiable commits",
      "- Ensure comprehensive test suite verification for zero regressions",
      "- Maintain clean documentation and type definitions",
    ].join("\n");

    updateDraft((current) => ({ ...current, name: cleanName, mission: brief, acceptedMentions: [] }));
    setStartersOpen(false);
    setBriefPrompt("");
  };

  // Keyboard handling
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || busy || event.defaultPrevented) return;
      event.preventDefault();
      if (confirmCancel) setConfirmCancel(false);
      else if (startersOpen) setStartersOpen(false);
      else requestCancel();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [busy, confirmCancel, startersOpen, requestCancel]);

  const nameLength = Array.from(draft.name).length;

  return (
    <section
      className="wiz wiz--squad wiz--swarm-setup"
      aria-labelledby="squad-wiz-title"
    >
      {/* The rail says what this is and gets out of the way. */}
      <header className="wiz__top sqwiz__header">
        <div className="sqwiz__identity">
          <span className="sqwiz__glyph" aria-hidden="true">
            <SwarmIcon size={13} />
          </span>
          <h1 className="sqwiz__title" id="squad-wiz-title">
            New swarm
          </h1>
          <p className="sqwiz__subtitle">
            One project, one mission, and the agents to run it.
          </p>
        </div>

        <button
          type="button"
          className="wiz__close"
          aria-label="Cancel swarm setup"
          disabled={busy}
          onClick={requestCancel}
        >
          <CloseIcon size={15} />
        </button>
      </header>

      <div className="wiz__scroll">
        <div className="wiz__body sqwiz__body">
          <fieldset className="swarm-fields" disabled={busy}>
            <div className="swarm-stack">

              {/* --- where the swarm works, and what it is called --- */}
              <section
                className="swarm-block"
                aria-labelledby="squad-project-label"
              >
                <div className="swarm-block__head">
                  <h2 className="swarm-block__label" id="squad-project-label">
                    Workspace
                  </h2>
                  <span className="swarm-block__meta">
                    {chosen === null
                      ? "No folder yet"
                      : chosen.isGitRepository
                        ? "Git repository"
                        : "Local folder"}
                  </span>
                </div>

                {/* One target for the whole row: the folder and the way to
                    change it are the same affordance, so the row is the
                    button and "Change" is a label on it. */}
                <button
                  type="button"
                  className="sqdir-card"
                  onClick={() => void handlePickFolder()}
                >
                  <span className="sqdir-card__icon" aria-hidden="true">
                    <FolderIcon size={15} />
                  </span>
                  <span className="sqdir-card__info">
                    <strong className="sqdir-card__name">
                      {chosen?.name ??
                        (draft.cwd ? draft.cwd.split("/").pop() : "Choose a folder")}
                    </strong>
                    <span className="sqdir-card__path" title={draft.cwd}>
                      {draft.cwd ||
                        "The folder every agent in this swarm works in"}
                    </span>
                  </span>
                  <span className="sqdir-card__action">
                    {chosen ? "Change" : "Browse"}
                  </span>
                </button>

                {pickError !== null ? (
                  <p className="wnote wnote--bad" role="alert">
                    {pickError}
                  </p>
                ) : null}

                {chosen !== null && !chosen.folderAccessible ? (
                  <p className="wnote wnote--bad" role="alert">
                    This folder cannot be read right now. Choose another before
                    launching.
                  </p>
                ) : null}

                <div className="sqname-input-wrap">
                  <input
                    className="sqname-input"
                    type="text"
                    value={draft.name}
                    placeholder="Name this swarm"
                    aria-label="Swarm name"
                    onChange={(event) =>
                      updateDraft((current) => ({
                        ...current,
                        name: Array.from(event.target.value)
                          .slice(0, MAX_SWARM_NAME_CHARS)
                          .join(""),
                      }))
                    }
                  />
                </div>

                {/* The limit says nothing until it starts to matter. */}
                {nameLength > MAX_SWARM_NAME_CHARS - 10 ? (
                  <p className="swarm-block__hint">
                    {nameLength} / {MAX_SWARM_NAME_CHARS} characters
                  </p>
                ) : null}
              </section>

              {/* --- what the team is asked to do --- */}
              <section
                className="swarm-block"
                aria-labelledby="squad-brief-label"
              >
                <div className="swarm-block__head">
                  <h2 className="swarm-block__label" id="squad-brief-label">
                    Mission
                  </h2>
                  <span className="swarm-block__meta">
                    Handed to every agent verbatim
                  </span>
                </div>

                <SquadWizardMissionField
                  projectId={draft.projectId}
                  mission={draft.mission}
                  accepted={draft.acceptedMentions}
                  onChange={(mission, acceptedMentions) =>
                    updateDraft((current) => ({
                      ...current,
                      mission,
                      acceptedMentions,
                    }))
                  }
                />

                <div className="swarm-templates">
                  <button
                    type="button"
                    className="swarm-templates__toggle"
                    aria-expanded={startersOpen}
                    aria-controls="swarm-mission-starters"
                    onClick={() => setStartersOpen((prev) => !prev)}
                  >
                    <SparkIcon size={12} />
                    Start from a template
                    <ChevronIcon size={12} />
                  </button>

                  {startersOpen ? (
                    <div
                      className="swarm-templates__drawer"
                      id="swarm-mission-starters"
                    >
                      <div
                        className="swarm-templates__chips"
                        role="group"
                        aria-label="Mission templates"
                      >
                        {MISSION_TEMPLATES.map((template) => (
                          <button
                            key={template.id}
                            type="button"
                            className="swarm-templates__chip"
                            onClick={() => applyTemplate(template)}
                          >
                            {template.label}
                          </button>
                        ))}
                      </div>

                      <div className="swarm-templates__prompt">
                        <input
                          type="text"
                          className="swarm-templates__input"
                          aria-label="Describe a task to turn into a brief"
                          placeholder="Or describe the task in one line…"
                          value={briefPrompt}
                          autoFocus
                          onChange={(event) => setBriefPrompt(event.target.value)}
                          onKeyDown={(event) => {
                            if (event.key !== "Enter") return;
                            event.preventDefault();
                            applyBrief();
                          }}
                        />
                        <button
                          type="button"
                          className="swarm-templates__use"
                          disabled={briefPrompt.trim() === ""}
                          onClick={applyBrief}
                        >
                          Use brief
                        </button>
                      </div>
                    </div>
                  ) : null}
                </div>
              </section>

              {/* --- engine, size, and the per-agent override --- */}
              <section className="swarm-block" aria-labelledby="squad-team-label">
                <div className="swarm-block__head">
                  <h2 className="swarm-block__label" id="squad-team-label">
                    Team
                  </h2>
                  <span className="swarm-block__meta">
                    {presetSize(preset)} agents · {preset.name}
                  </span>
                </div>

                <SquadWizardRoster
                  draft={draft}
                  runtimes={runtimes}
                  configuredDefaultId={configuredDefaultId}
                  onDraftChange={updateDraft}
                />

                <fieldset
                  className="sqpermission"
                  aria-describedby="sqpermission-note"
                >
                  <legend className="sqpermission__legend">Agent permission mode</legend>
                  <div
                    className="sqpermission__options"
                    role="radiogroup"
                    aria-label="Agent permission mode"
                  >
                    <button
                      type="button"
                      className="sqpermission__option"
                      role="radio"
                      aria-checked={(draft.permissionMode ?? "auto") === "auto"}
                      data-active={(draft.permissionMode ?? "auto") === "auto"}
                      onClick={() => {
                        permissionModeTouched.current = true;
                        setLaunchError(null);
                        updateDraft((current) => ({ ...current, permissionMode: "auto" }));
                      }}
                    >
                      <span className="sqpermission__dot" aria-hidden="true" />
                      <span className="sqpermission__copy">
                        <strong>Auto mode / bypass prompts</strong>
                        <small>
                          Use each CLI's documented auto-approval mode. OpenCode starts with{" "}
                          <code>opencode --auto</code>; explicit deny rules still apply.
                        </small>
                      </span>
                    </button>
                    <button
                      type="button"
                      className="sqpermission__option"
                      role="radio"
                      aria-checked={draft.permissionMode === "ask"}
                      data-active={draft.permissionMode === "ask"}
                      onClick={() => {
                        permissionModeTouched.current = true;
                        setLaunchError(null);
                        updateDraft((current) => ({ ...current, permissionMode: "ask" }));
                      }}
                    >
                      <span className="sqpermission__dot" aria-hidden="true" />
                      <span className="sqpermission__copy">
                        <strong>Ask before actions</strong>
                        <small>Keep each provider's normal permission prompts.</small>
                      </span>
                    </button>
                  </div>
                  <p
                    className="sqpermission__note"
                    id="sqpermission-note"
                    data-warning={autoModeUnavailable.length > 0}
                  >
                    {autoModeUnavailable.length > 0
                      ? `Auto mode is unavailable for ${autoModeUnavailable.join(", ")}. Choose Ask or change those CLIs.`
                      : "The choice applies to every agent in this run and is preserved if you restart one."}
                  </p>
                </fieldset>
              </section>

              {/* --- anything else the team should have in hand --- */}
              <details className="swarm-context">
                <summary>
                  <span className="swarm-context__label">Context</span>
                  <span className="swarm-context__meta">
                    {draft.contextItems.length === 0
                      ? "Optional"
                      : `${draft.contextItems.length} attached`}
                  </span>
                  <ChevronIcon size={13} />
                </summary>
                <SquadWizardContext draft={draft} onDraftChange={updateDraft} />
              </details>

            </div>
          </fieldset>
        </div>
      </div>

      {/* One filled button on the page, and it is the one that starts work. */}
      <footer className="wiz__foot sqwiz__foot">
        <div className="sqwiz__foot-note" aria-live="polite">
          {launchError !== null ? (
            <span className="wiz__issue">
              <AlertIcon size={13} />
              {launchError}
            </span>
          ) : showIssues && allIssues.length > 0 ? (
            <span className="wiz__issue">
              <AlertIcon size={13} />
              {allIssues[0].message}
            </span>
          ) : (
            <span className="sqwiz__foot-hint">
              Every agent starts in its own terminal on this mission.
            </span>
          )}
        </div>

        <div className="sqwiz__foot-actions">
          <button
            type="button"
            className="sqwiz__cancel-btn"
            disabled={busy}
            onClick={requestCancel}
          >
            Cancel
          </button>

          <button
            type="button"
            className="sqwiz__launch-btn"
            disabled={
              busy || (showIssues && !canContinue) || autoModeUnavailable.length > 0
            }
            onClick={() => void launch()}
          >
            {busy ? "Launching…" : "Launch swarm"}
          </button>
        </div>
      </footer>

      {/* Discard Confirmation Dialog */}
      {confirmCancel ? (
        <div className="wiz__discard-backdrop" role="presentation">
          <section
            className="wiz__discard"
            role="alertdialog"
            aria-modal="true"
            aria-labelledby="wiz-discard-title"
            aria-describedby="wiz-discard-copy"
          >
            <h2 id="wiz-discard-title">Discard this squad draft?</h2>
            <p id="wiz-discard-copy">
              Your mission, roster choices, and supporting context will be lost.
            </p>
            <div>
              <button type="button" autoFocus onClick={() => setConfirmCancel(false)}>
                Keep editing
              </button>
              <button type="button" className="is-danger" onClick={onCancel}>
                Discard draft
              </button>
            </div>
          </section>
        </div>
      ) : null}
    </section>
  );
}
