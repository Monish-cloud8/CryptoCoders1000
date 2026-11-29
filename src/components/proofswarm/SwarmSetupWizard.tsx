import { useMemo, useState } from "react";
import {
  managerConversation,
  renameWorkspaceConfiguration,
  sendManagerMessage,
  updateConversationSettings,
} from "../../lib/api";
import type { ProjectRecord, RuntimeDetection, WorkspaceConfiguration } from "../../types";
import { AttachIcon, FolderIcon, LayersIcon, SparkIcon } from "../Icons";

const STEPS = ["Roster", "Mission", "Directory", "Context", "Name"] as const;
type Step = (typeof STEPS)[number];

const RULES = [
  ["Atomic commits", "Keep changes small and reviewable."],
  ["Refactor guard", "Preserve behavior unless mission says otherwise."],
  ["Monorepo aware", "Respect package boundaries and shared tooling."],
  ["Tests first", "Use project tests as evidence."],
  ["Review gate", "Require independent diff review."],
  ["Documentation", "Update docs when behavior changes."],
  ["Security scan", "Treat secrets and protected paths as blockers."],
  ["Accessibility", "Keep keyboard and visible focus behavior."],
  ["Keep CI green", "Run detected checks before integration."],
  ["Migration safe", "Keep data changes reversible."],
  ["Performance", "Measure before claiming improvement."],
] as const;

export function SwarmSetupWizard({
  project,
  configuration,
  runtimes,
  onCancel,
  onConfigurationChanged,
  onReview,
}: {
  project: ProjectRecord;
  configuration: WorkspaceConfiguration;
  runtimes: RuntimeDetection[] | null;
  onCancel: () => void;
  onConfigurationChanged: (configuration: WorkspaceConfiguration) => void;
  onReview: () => void;
}) {
  const [step, setStep] = useState<Step>("Roster");
  const [maximumAgents, setMaximumAgents] = useState(4);
  const [mission, setMission] = useState("");
  const [contextPaths, setContextPaths] = useState("");
  const [name, setName] = useState(configuration.name || project.name);
  const [rules, setRules] = useState<string[]>(["Atomic commits", "Tests first", "Review gate"]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const index = STEPS.indexOf(step);
  const readyRuntimes = useMemo(
    () => (runtimes ?? []).filter((runtime) => runtime.readiness === "ready"),
    [runtimes],
  );
  const roles = useMemo(() => {
    const builders = Math.max(1, maximumAgents - 2);
    return ["Coordinator", ...Array.from({ length: builders }, (_, item) => `Builder ${item + 1}`), "Reviewer"].slice(0, maximumAgents);
  }, [maximumAgents]);

  const next = () => setStep(STEPS[Math.min(index + 1, STEPS.length - 1)]);
  const back = () => setStep(STEPS[Math.max(index - 1, 0)]);
  const toggleRule = (rule: string) => setRules((current) =>
    current.includes(rule) ? current.filter((item) => item !== rule) : [...current, rule]);

  const submit = async () => {
    if (!name.trim() || !mission.trim()) return;
    setBusy(true);
    setError(null);
    try {
      const view = await managerConversation(configuration.id);
      await updateConversationSettings(configuration.id, {
        intelligence: view.conversation.selectedManagerRuntime,
        modelPreference: view.conversation.selectedManagerModelPreference,
        qualityPreference: view.conversation.selectedQualityPreference,
        maximumAgents,
        autonomyMode: view.conversation.autonomyMode,
        protectedPaths: view.state.request?.constraints.protectedPaths ?? [],
      });
      const renamed = await renameWorkspaceConfiguration(configuration.id, name.trim());
      onConfigurationChanged(renamed);
      const context = contextPaths.split("\n").map((item) => item.trim()).filter(Boolean);
      await sendManagerMessage(configuration.id, [
        mission.trim(),
        "",
        "ProofSwarm setup:",
        `- Swarm name: ${name.trim()}`,
        `- Team ceiling: ${maximumAgents} agents; Commander must still choose the smallest useful roster.`,
        `- Operating rules: ${rules.length > 0 ? rules.join(", ") : "project defaults"}.`,
        `- Supporting project paths: ${context.length > 0 ? context.join(", ") : "none supplied"}.`,
      ].join("\n"));
      onReview();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="swarm-setup" aria-labelledby="swarm-setup-title">
      <nav className="swarm-setup__steps" aria-label="Swarm setup steps">
        {STEPS.map((item, itemIndex) => (
          <button key={item} type="button" data-active={item === step} data-complete={itemIndex < index} disabled={itemIndex > index} onClick={() => setStep(item)}>
            {itemIndex < index ? "✓ " : ""}{item}
          </button>
        ))}
      </nav>

      <div className="swarm-setup__body">
        {step === "Roster" ? (
          <div className="swarm-setup__screen">
            <span className="swarm-setup__icon"><LayersIcon size={24} /></span>
            <h1 id="swarm-setup-title">Build your roster</h1>
            <p>Choose team ceiling. Commander still keeps only useful roles.</p>
            <span className="swarm-setup__label">Quick presets</span>
            <div className="swarm-preset-grid">
              {/* 5 was the one size the ceiling could not express: it jumped 4 to 6. */}
              {[2, 3, 4, 5, 6].map((count) => <button key={count} type="button" data-active={maximumAgents === count} onClick={() => setMaximumAgents(count)}><strong>{count}</strong><span>{count === 2 ? "Pair" : count === 3 ? "Squad" : count === 4 ? "Team" : count === 5 ? "Large team" : "Maximum"}</span></button>)}
            </div>
            <span className="swarm-setup__label">Available CLI runtimes</span>
            <div className="swarm-runtime-pills">
              {readyRuntimes.length === 0 ? <span>No ready CLI detected</span> : readyRuntimes.map((runtime) => <span key={runtime.runtimeId}>{runtime.displayName}</span>)}
            </div>
            <div className="swarm-roster-list">
              {roles.map((role, roleIndex) => <div key={role}><span>{roleIndex + 1}</span><strong>{role}</strong><small>{role.includes("Builder") ? "Writable · isolated worktree" : "Read-only coordination"}</small></div>)}
            </div>
          </div>
        ) : null}

        {step === "Mission" ? (
          <div className="swarm-setup__screen swarm-setup__screen--wide">
            <span className="swarm-setup__icon"><SparkIcon size={24} /></span>
            <h1 id="swarm-setup-title">Swarm mission</h1>
            <p>Describe what team should build or fix. Every approved agent receives this shared goal.</p>
            <textarea className="swarm-mission-input" value={mission} onChange={(event) => setMission(event.currentTarget.value)} placeholder="Build, fix, investigate, or verify…" autoFocus />
            <div className="swarm-shared-note">Shared with every agent after exact proposal approval.</div>
            <span className="swarm-setup__label">Swarm skills</span>
            <div className="swarm-rule-grid">
              {RULES.map(([rule, detail]) => <label key={rule} data-active={rules.includes(rule)}><span><strong>{rule}</strong><small>{detail}</small></span><input type="checkbox" checked={rules.includes(rule)} onChange={() => toggleRule(rule)} /></label>)}
            </div>
          </div>
        ) : null}

        {step === "Directory" ? (
          <div className="swarm-setup__screen">
            <span className="swarm-setup__icon"><FolderIcon size={24} /></span>
            <h1 id="swarm-setup-title">Choose a directory</h1>
            <p>Agents work only in this recorded Git project.</p>
            <div className="swarm-directory-card"><FolderIcon size={18} /><div><strong>{project.canonicalPath}</strong><small>{project.isGitRepository ? "Git repository · writable tasks get isolated branches" : "Git required before workspace preparation"}</small></div><span>Selected</span></div>
          </div>
        ) : null}

        {step === "Context" ? (
          <div className="swarm-setup__screen">
            <span className="swarm-setup__icon"><AttachIcon size={24} /></span>
            <h1 id="swarm-setup-title">Supporting context</h1>
            <p>Optional project-relative paths help Commander focus bounded inspection.</p>
            <label className="swarm-context-card"><AttachIcon size={24} /><strong>Add context paths</strong><small>One project-relative file or folder per line.</small><textarea value={contextPaths} onChange={(event) => setContextPaths(event.currentTarget.value)} placeholder={"docs/spec.md\nsrc/feature"} /></label>
          </div>
        ) : null}

        {step === "Name" ? (
          <div className="swarm-setup__screen">
            <span className="swarm-setup__icon">T</span>
            <h1 id="swarm-setup-title">Name your swarm</h1>
            <p>Short name identifies this run in FlagForge AI.</p>
            <input className="swarm-name-input" value={name} onChange={(event) => setName(event.currentTarget.value)} placeholder="Release readiness" autoFocus />
            <div className="swarm-launch-summary"><span>{maximumAgents} max agents</span><span>{rules.length} rules</span><span>{project.name}</span></div>
            {error ? <p className="mcv__error" role="alert">{error}</p> : null}
          </div>
        ) : null}
      </div>

      <footer className="swarm-setup__footer">
        <button type="button" className="swarm-setup__back" onClick={index === 0 ? onCancel : back}>{index === 0 ? "Cancel" : "Back"}</button>
        <span>Step {index + 1} of {STEPS.length} · {name || project.name}</span>
        {step === "Name" ? <button type="button" className="swarm-setup__next" disabled={busy || !name.trim() || !mission.trim()} onClick={() => void submit()}>{busy ? "Building plan…" : "Review swarm plan"}</button> : <button type="button" className="swarm-setup__next" disabled={step === "Mission" && !mission.trim()} onClick={next}>Next</button>}
      </footer>
    </section>
  );
}
