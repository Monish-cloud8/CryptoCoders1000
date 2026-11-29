import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import {
  AlertIcon,
  CheckIcon,
  CloseIcon,
  CodeIcon,
  CompassIcon,
  CopyIcon,
  FilmIcon,
  FlaskIcon,
  FolderIcon,
  GridIcon,
  LayersIcon,
  PackageIcon,
  PaletteIcon,
  PlusIcon,
  RefreshIcon,
  SearchIcon,
  SparkIcon,
  TerminalIcon,
  WorkflowIcon,
  WrenchIcon,
} from "../components/Icons";
import {
  applySkillReconciliation,
  errorMessage,
  installSkillFromGitHub,
  listInstalledSkills,
  listSkillInstallProviders,
  skillReconciliationPlan,
  submitRuntimeSessionSkill,
} from "../lib/api";
import type {
  InstalledSkill,
  RuntimeDetection,
  RuntimeSessionRecord,
  SkillInstallResult,
  SkillInstallProvider,
} from "../types";
import { readChoices } from "../workspace/onboarding";
import type { RuntimeSessionsApi } from "../workspace/useRuntimeSessions";

export type SkillCategory =
  | "all"
  | "design"
  | "workflow"
  | "code"
  | "testing"
  | "animation"
  | "tools";

interface CategoryMeta {
  id: SkillCategory;
  label: string;
  icon: (props: { size?: number }) => ReactNode;
  description: string;
}

const CATEGORIES: CategoryMeta[] = [
  {
    id: "all",
    label: "All skills",
    icon: (props) => <CompassIcon {...props} />,
    description: "All installed skills",
  },
  {
    id: "design",
    label: "Design",
    icon: (props) => <PaletteIcon {...props} />,
    description: "UI, typography, palettes, design systems",
  },
  {
    id: "workflow",
    label: "Workflow",
    icon: (props) => <WorkflowIcon {...props} />,
    description: "Swarms, routines, triage, communication",
  },
  {
    id: "code",
    label: "Code",
    icon: (props) => <WrenchIcon {...props} />,
    description: "Refactoring, simplification, language tools",
  },
  {
    id: "testing",
    label: "Testing",
    icon: (props) => <FlaskIcon {...props} />,
    description: "TDD, test generation, audits, reviews",
  },
  {
    id: "animation",
    label: "Media",
    icon: (props) => <FilmIcon {...props} />,
    description: "Animation, GSAP, transitions, video",
  },
  {
    id: "tools",
    label: "Tools",
    icon: (props) => <PackageIcon {...props} />,
    description: "Compression, search, helpers, media",
  },
];

function classifySkill(skill: InstalledSkill): SkillCategory {
  const namedCategory = classifySkillText(`${skill.name} ${skill.slashCommand}`.toLowerCase());
  return namedCategory !== "tools" ? namedCategory : classifySkillText(skill.description.toLowerCase());
}

function classifySkillText(text: string): SkillCategory {

  if (
    text.includes("animat") ||
    text.includes("motion") ||
    text.includes("gsap") ||
    text.includes("hyperframes") ||
    text.includes("keyframe") ||
    text.includes("video") ||
    text.includes("emil") ||
    text.includes("waapi")
  ) {
    return "animation";
  }

  if (
    text.includes("design") ||
    /\bui\b/.test(text) ||
    text.includes("frontend") ||
    text.includes("css") ||
    text.includes("tailwind") ||
    text.includes("typography") ||
    text.includes("palette") ||
    text.includes("banner") ||
    text.includes("apple-design") ||
    text.includes("brutalist") ||
    text.includes("minimalist") ||
    text.includes("taste") ||
    text.includes("brandkit") ||
    text.includes("brand") ||
    text.includes("slides")
  ) {
    return "design";
  }

  if (
    text.includes("test") ||
    text.includes("tdd") ||
    text.includes("audit") ||
    text.includes("check") ||
    text.includes("review") ||
    text.includes("debt") ||
    /\bqa\b/.test(text) ||
    text.includes("triage")
  ) {
    return "testing";
  }

  if (
    text.includes("refactor") ||
    text.includes("simplif") ||
    text.includes("rust") ||
    text.includes("typescript") ||
    text.includes("python") ||
    text.includes("pattern") ||
    text.includes("output") ||
    text.includes("code") ||
    text.includes("rtk")
  ) {
    return "code";
  }

  if (
    text.includes("swarm") ||
    text.includes("cavecrew") ||
    text.includes("caveman") ||
    text.includes("ponytail") ||
    text.includes("routine") ||
    text.includes("workflow") ||
    text.includes("agent")
  ) {
    return "workflow";
  }

  return "tools";
}

function skillProviders(skill: InstalledSkill): string[] {
  return Array.from(
    new Set(skill.installations.map((installation) => installation.providerName)),
  );
}

function skillProviderLabel(skill: InstalledSkill): string {
  const providers = skillProviders(skill);
  if (providers.length === 0) return "Source only";
  if (providers.length === 1) return providers[0];
  return `${providers[0]} +${providers.length - 1}`;
}

function skillDeliveryLabel(delivery: string): string {
  if (delivery === "promptExpansion") return "prompt expansion";
  return delivery;
}

function skillReloadLabel(reload: string): string {
  return reload.replace(/([A-Z])/g, " $1").toLowerCase();
}

/** A conflicted row must name its selected logical record explicitly. */
function skillInvocationCommand(skill: InstalledSkill): string {
  return skill.conflicts.length > 0 ? `/skills:${skill.id}` : skill.slashCommand;
}

function skillAvailabilitySummary(skill: InstalledSkill): string {
  const native = skill.availability.filter((entry) => entry.status === "native").length;
  const adapted = skill.availability.filter((entry) => entry.status === "adapted").length;
  const conflicts = skill.availability.filter((entry) => entry.status === "conflict").length;
  const parts = [];
  if (native > 0) parts.push(`${native} native`);
  if (adapted > 0) parts.push(`${adapted} adapted`);
  if (conflicts > 0) parts.push(`${conflicts} conflict${conflicts === 1 ? "" : "s"}`);
  return parts.length > 0 ? parts.join(" · ") : "Unavailable";
}

async function copyToClipboard(value: string): Promise<void> {
  if (!navigator.clipboard) throw new Error("Clipboard unavailable");
  await navigator.clipboard.writeText(value);
}

function CopyBtn({
  value,
  label,
  className = "",
  compact = false,
}: {
  value: string;
  label: string;
  className?: string;
  compact?: boolean;
}) {
  const [copied, setCopied] = useState(false);
  const [copyFailed, setCopyFailed] = useState(false);

  const handleCopy = (e: React.MouseEvent) => {
    e.stopPropagation();
    void copyToClipboard(value).then(() => {
      setCopied(true);
      setCopyFailed(false);
      window.setTimeout(() => setCopied(false), 1600);
    }).catch(() => setCopyFailed(true));
  };

  return (
    <button
      type="button"
      className={`skills__copy-btn ${compact ? "skills__copy-btn--compact" : ""} ${
        copied ? "skills__copy-btn--copied" : ""
      } ${className}`}
      aria-label={copied ? `Copied ${label}` : `Copy ${label}`}
      title={copyFailed ? "Could not copy. Try again." : copied ? "Copied" : `Copy ${label}`}
      onClick={handleCopy}
    >
      {copied ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
      {(copied || copyFailed) && <span className="skills__copy-feedback" role="status">{copyFailed ? "Try again" : "Copied"}</span>}
    </button>
  );
}

function useSkillDialogFocus() {
  const dialogRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const dialog = dialogRef.current;
    if (!dialog) return;
    const selector = 'button:not(:disabled), input:not(:disabled), select:not(:disabled), [href], [tabindex="0"]';
    dialog.querySelector<HTMLElement>(selector)?.focus();
    const trapFocus = (event: KeyboardEvent) => {
      if (event.key !== "Tab") return;
      const items = Array.from(dialog.querySelectorAll<HTMLElement>(selector));
      const first = items[0];
      const last = items[items.length - 1];
      if (!first || !last) { event.preventDefault(); dialog.focus(); return; }
      if (event.shiftKey && (document.activeElement === first || !dialog.contains(document.activeElement))) {
        event.preventDefault(); last.focus();
      } else if (!event.shiftKey && (document.activeElement === last || !dialog.contains(document.activeElement))) {
        event.preventDefault(); first.focus();
      }
    };
    document.addEventListener("keydown", trapFocus);
    return () => {
      document.removeEventListener("keydown", trapFocus);
      if (previous?.isConnected) previous.focus();
    };
  }, []);
  return dialogRef;
}

function SkillDetailModal({
  skill,
  onClose,
  onReconcile,
  reconciling,
}: {
  skill: InstalledSkill;
  onClose: () => void;
  onReconcile: () => void;
  reconciling: boolean;
}) {
  const dialogRef = useSkillDialogFocus();
  const category = classifySkill(skill);
  const catMeta = CATEGORIES.find((c) => c.id === category) ?? CATEGORIES[0];
  const starterPrompt = `Use the ${skillInvocationCommand(skill) || skill.name} skill to `;

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [onClose]);

  return (
    <div className="skills__modal-backdrop" onClick={onClose} role="dialog" aria-modal="true" aria-label={`${skill.name} details`}>
      <div ref={dialogRef} tabIndex={-1} className="skills__modal" onClick={(e) => e.stopPropagation()}>
        <header className="skills__modal-header">
          <div className="skills__modal-meta">
            <span className="skills__category-icon" aria-hidden="true">
              <catMeta.icon size={18} />
            </span>
            <div>
              <div className="skills__modal-title-row">
                <h2>{skill.name}</h2>
                <span className="skills__runtime-tag">{skillProviderLabel(skill)}</span>
              </div>
              <p className="skills__modal-category">{catMeta.label}</p>
            </div>
          </div>
          <button
            type="button"
            className="skills__modal-close"
            onClick={onClose}
            aria-label="Close skill details"
          >
            <CloseIcon size={16} />
          </button>
        </header>

        <div className="skills__modal-body">
          <div className="skills__modal-section">
            <label className="skills__modal-label">Description & Instructions</label>
            <div className="skills__modal-desc">{skill.description}</div>
          </div>

          <div className="skills__modal-grid">
            <div className="skills__modal-section">
              <label className="skills__modal-label">Slash Command</label>
              <div className="skills__code-box">
                <code>{skillInvocationCommand(skill)}</code>
                <CopyBtn value={skillInvocationCommand(skill)} label="slash command" />
              </div>
            </div>

            <div className="skills__modal-section">
              <label className="skills__modal-label">Delivery</label>
              <div className="skills__code-box">
                <code>{skillAvailabilitySummary(skill)}</code>
              </div>
            </div>
          </div>

          <div className="skills__modal-section">
            <label className="skills__modal-label">Canonical Source</label>
            <div className="skills__code-box skills__code-box--path">
              <code>{skill.sourcePath}</code>
              <CopyBtn value={skill.sourcePath} label="source path" />
            </div>
          </div>

          <div className="skills__modal-section">
            <label className="skills__modal-label">Provider availability</label>
            <div className="skills__availability-matrix">
              {skill.availability.map((entry) => (
                <div className="skills__availability-row" key={entry.providerId}>
                  <span className="skills__availability-provider">
                    {entry.providerName}
                  </span>
                  <span
                    className="skills__availability-status"
                    data-status={entry.status}
                  >
                    {entry.status === "adapted"
                      ? "FlagForge AI adapted"
                      : entry.status === "native"
                        ? "Installed natively"
                        : entry.status === "conflict"
                          ? "Conflict"
                          : "Unavailable"}
                  </span>
                  <small>{entry.reason}</small>
                </div>
              ))}
            </div>
          </div>

          {skill.conflicts.length > 0 ? (
            <div className="skills__modal-section">
              <label className="skills__modal-label">Conflict choices</label>
              <div className="skills__conflict-list">
                <div className="skills__conflict-item">
                  <strong>Current source</strong>
                  <code>/skills:{skill.id}</code>
                  <span>{skill.sourcePath}</span>
                  <small>{skill.contentDigest}</small>
                </div>
                {skill.conflicts.map((conflict) => (
                  <div className="skills__conflict-item" key={conflict.skillId}>
                    <strong>{conflict.name}</strong>
                    <code>/skills:{conflict.skillId}</code>
                    <span>{conflict.sourcePaths.join(" · ")}</span>
                    <small>{conflict.contentDigest}</small>
                  </div>
                ))}
              </div>
              <p className="skills__modal-help">
                Choose one namespaced command for this invocation. Selecting a
                source does not change any files or set a hidden preference.
              </p>
            </div>
          ) : null}

          <div className="skills__modal-section">
            <label className="skills__modal-label">Starter Agent Prompt</label>
            <div className="skills__prompt-box">
              <p>{starterPrompt}<em>[describe your task...]</em></p>
              <CopyBtn value={starterPrompt} label="starter prompt" />
            </div>
          </div>
        </div>

        <footer className="skills__modal-foot">
          <span className="skills__modal-foot-info">
            <FolderIcon size={13} /> {skill.sourceKind} · {skill.contentDigest.slice(0, 12)}
          </span>
          {skill.conflicts.length === 0 && (
            <button type="button" className="skills__btn-primary" onClick={onReconcile} disabled={reconciling}>
              {reconciling ? "Preparing…" : "Make available to other agents"}
            </button>
          )}
        </footer>
      </div>
    </div>
  );
}

function SkillCard({
  skill,
  onInspect,
  onUseInAgentChat,
  onSendToTerminal,
}: {
  skill: InstalledSkill;
  onInspect: () => void;
  onUseInAgentChat: () => void;
  onSendToTerminal: () => void;
}) {
  const catMeta = CATEGORIES.find((category) => category.id === classifySkill(skill)) ?? CATEGORIES[0];
  const command = skillInvocationCommand(skill);
  return (
    <article className="skills__card">
      <div className="skills__card-top">
        <span className="skills__category-badge" aria-hidden="true"><catMeta.icon size={17} /></span>
        <span className="skills__card-category">{catMeta.label}</span>
        {skill.conflicts.length > 0 && <span className="skills__conflict-note">Source conflict</span>}
      </div>
      <button type="button" className="skills__name-button" onClick={onInspect}>
        <h3 className="skills__name">{skill.name}</h3>
      </button>
      <p className="skills__description skills__description--clamped">
        {skill.description?.trim() && ![">", "|"].includes(skill.description.trim())
          ? skill.description : "Open this skill to see its command and availability."}
      </p>
      <div className="skills__command-line">
        <code title={command}>{command}</code>
        <CopyBtn value={command} label="skill command" compact />
      </div>
      <div className="skills__card-footer">
        <span className="skills__card-provider" title={skillProviders(skill).join(", ")}>{skillProviderLabel(skill)}</span>
        <button type="button" className="skills__reconcile-button" onClick={onInspect} aria-label={`Details for ${skill.name}`}>Details</button>
        <button type="button" className="skills__icon-btn" onClick={onSendToTerminal} title="Choose a running terminal" aria-label={`Send ${skill.name} to a terminal`}><TerminalIcon size={14} /></button>
        <button type="button" className="skills__action-button" onClick={onUseInAgentChat} title="Add this skill to Agent Chat">Use in chat</button>
      </div>
    </article>
  );
}

function SkillTableRow({
  skill,
  onInspect,
  onReconcile,
  reconciling,
  onUseInAgentChat,
  onSendToTerminal,
}: {
  skill: InstalledSkill;
  onInspect: () => void;
  onReconcile: () => void;
  reconciling: boolean;
  onUseInAgentChat: () => void;
  onSendToTerminal: () => void;
}) {
  const category = classifySkill(skill);
  const catMeta = CATEGORIES.find((c) => c.id === category) ?? CATEGORIES[0];

  return (
    <tr className="skills__table-row" onClick={onInspect} onKeyDown={(event) => {
      if (event.target === event.currentTarget && (event.key === "Enter" || event.key === " ")) {
        event.preventDefault();
        onInspect();
      }
    }} tabIndex={0}>
      <td className="skills__table-col-name">
        <div className="skills__table-name-cell">
          <span className="skills__table-icon" aria-hidden="true">
            <catMeta.icon size={14} />
          </span>
          <div>
            <span className="skills__table-name">{skill.name}</span>
            <span className="skills__table-path" title={skill.sourcePath}>
              {skill.sourcePath.split("/").slice(-2).join("/")}
            </span>
          </div>
        </div>
      </td>
      <td className="skills__table-col-runtime">
        <span className="skills__runtime-pill">{skillProviderLabel(skill)}</span>
      </td>
      <td className="skills__table-col-category">
        <span className="skills__category-tag">{catMeta.label}</span>
      </td>
      <td className="skills__table-col-command">
        <div className="skills__table-command-box" onClick={(e) => e.stopPropagation()}>
          <code>{skillInvocationCommand(skill)}</code>
          <CopyBtn value={skillInvocationCommand(skill)} label="slash command" compact />
        </div>
      </td>
      <td className="skills__table-col-desc">
        <span className="skills__table-desc">{skill.description}</span>
      </td>
      <td className="skills__table-col-actions" onClick={(e) => e.stopPropagation()}>
        <button
          type="button"
          className="skills__icon-btn"
          onClick={onInspect}
          title="Inspect skill details"
          aria-label={`Inspect ${skill.name}`}
        >
          <CodeIcon size={13} />
        </button>
        <button
          type="button"
          className="skills__icon-btn"
          onClick={onUseInAgentChat}
          title="Use this skill in Agent Chat"
          aria-label={`Use ${skill.name} in Agent Chat`}
        >
          <SparkIcon size={13} />
        </button>
        <button
          type="button"
          className="skills__icon-btn"
          onClick={onSendToTerminal}
          title="Send this skill to a running terminal"
          aria-label={`Send ${skill.name} to a terminal`}
        >
          <TerminalIcon size={13} />
        </button>
        {skill.conflicts.length === 0 ? (
          <button
            type="button"
            className="skills__icon-btn"
            onClick={onReconcile}
            disabled={reconciling}
            title="Make this skill available to other detected providers"
            aria-label={`Make ${skill.name} available to other providers`}
          >
            <LayersIcon size={13} />
          </button>
        ) : null}
      </td>
    </tr>
  );
}

function SkillsGuideBanner({ onClose }: { onClose: () => void }) {
  const sampleSkill = `---
name: my-custom-skill
description: Comprehensive instructions for this custom skill.
---
# Workflow
1. Analyze the project structure
2. Execute the verification steps`;

  return (
    <div className="skills__guide-banner">
      <div className="skills__guide-head">
        <div className="skills__guide-head-title">
          <SparkIcon size={16} />
          <strong>How Agent Skills Work</strong>
        </div>
        <button
          type="button"
          className="skills__guide-close"
          onClick={onClose}
          aria-label="Close guide"
        >
          <CloseIcon size={14} />
        </button>
      </div>
      <p className="skills__guide-intro">
        Skills are markdown files containing YAML frontmatter that instruct coding CLI agents how to
        perform specialized engineering tasks.
      </p>
      <div className="skills__guide-columns">
        <div className="skills__guide-col">
          <h4>Discovery Directories</h4>
          <ul>
            <li><code>~/.claude/skills/&lt;name&gt;/SKILL.md</code> (Global Claude Code)</li>
            <li><code>~/.agents/skills/&lt;name&gt;/SKILL.md</code> (Global Agent Skills)</li>
            <li><code>.agents/skills/&lt;name&gt;/SKILL.md</code> (Project-specific skills)</li>
          </ul>
        </div>
        <div className="skills__guide-col">
          <div className="skills__guide-template-head">
            <h4>SKILL.md Template</h4>
            <CopyBtn value={sampleSkill} label="skill template" compact />
          </div>
          <pre className="skills__guide-code">{sampleSkill}</pre>
        </div>
      </div>
    </div>
  );
}

function SkillTerminalPicker({
  skill,
  sessions,
  sending,
  error,
  onClose,
  onSend,
}: {
  skill: InstalledSkill;
  sessions: RuntimeSessionRecord[];
  sending: boolean;
  error: string | null;
  onClose: () => void;
  onSend: (session: RuntimeSessionRecord) => void;
}) {
  const dialogRef = useSkillDialogFocus();
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !sending) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, sending]);

  return (
    <div className="skills__modal-backdrop" onClick={onClose} role="dialog" aria-modal="true" aria-label="Choose a terminal">
      <div ref={dialogRef} tabIndex={-1} className="skills__terminal-picker" onClick={(event) => event.stopPropagation()}>
        <header className="skills__modal-header">
          <div>
            <p className="skills__eyebrow">Send to one session</p>
            <h2 className="skills__terminal-picker-title">{skillInvocationCommand(skill)}</h2>
            <p className="skills__modal-category">
              Choose the exact running FlagForge AI session that should receive this skill.
            </p>
          </div>
          <button
            type="button"
            className="skills__modal-close"
            onClick={onClose}
            disabled={sending}
            aria-label="Close terminal picker"
          >
            <CloseIcon size={16} />
          </button>
        </header>

        <div className="skills__terminal-picker-body">
          {sessions.length === 0 ? (
            <p className="skills__modal-help">
              No running coding-agent session is available for this project. Start
              a pane, then return here; the standard shell is intentionally not a
              skill target.
            </p>
          ) : (
            <div className="skills__terminal-targets" role="listbox" aria-label="Running sessions">
              {sessions.map((session) => (
                <button
                  type="button"
                  className="skills__terminal-target"
                  key={session.id}
                  onClick={() => onSend(session)}
                  disabled={sending}
                  role="option"
                >
                  <span>
                    <strong>{session.runtimeName}</strong>
                    <small>{session.workingDirectory ?? "Project workspace"}</small>
                  </span>
                  <code>{session.id.slice(0, 12)}</code>
                </button>
              ))}
            </div>
          )}
          {error !== null ? (
            <p className="skills__install-error" role="alert">
              {error}
            </p>
          ) : null}
        </div>

        <footer className="skills__modal-foot">
          <span className="skills__modal-foot-info">
            <TerminalIcon size={13} /> {sending ? "Sending…" : `${sessions.length} running target${sessions.length === 1 ? "" : "s"}`}
          </span>
          <button type="button" className="skills__btn-primary" onClick={onClose} disabled={sending}>
            Cancel
          </button>
        </footer>
      </div>
    </div>
  );
}

function SkillInstaller({
  visible,
  onInstalled,
}: {
  visible: boolean;
  onInstalled: () => Promise<void>;
}) {
  const [url, setUrl] = useState("");
  const [installing, setInstalling] = useState(false);
  const installLock = useRef(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<SkillInstallResult | null>(null);
  const [providers, setProviders] = useState<SkillInstallProvider[]>([]);
  const [loadingProviders, setLoadingProviders] = useState(false);
  const [providerError, setProviderError] = useState<string | null>(null);
  const [providerId, setProviderId] = useState("");
  const [retry, setRetry] = useState(0);

  useEffect(() => {
    if (!visible) return;
    let current = true;
    setLoadingProviders(true);
    setProviderError(null);
    void listSkillInstallProviders().then((items) => {
      if (!current) return;
      setProviders(items);
      setProviderId((previous) => {
        const preferred = previous || readChoices().defaultAgentId;
        return items.find((item) => item.providerId === preferred)?.providerId ?? items[0]?.providerId ?? "";
      });
    }).catch((cause: unknown) => {
      if (current) setProviderError(errorMessage(cause));
    }).finally(() => {
      if (current) setLoadingProviders(false);
    });
    return () => { current = false; };
  }, [visible, retry]);

  const install = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (installLock.current || !providerId || loadingProviders || providerError) return;
    const link = url.trim();
    if (!/^https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+(?:\/.*)?$/.test(link)) {
      setError("Paste a public GitHub repository, skill folder, or SKILL.md link.");
      setResult(null);
      return;
    }
    installLock.current = true;
    setInstalling(true);
    setError(null);
    setResult(null);
    try {
      const installed = await installSkillFromGitHub(link, providerId);
      setResult(installed);
      setUrl("");
      await onInstalled();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      installLock.current = false;
      setInstalling(false);
    }
  };

  return (
    <section id="skills-installer" className="skills__installer" hidden={!visible} aria-labelledby="skills-installer-title" aria-busy={installing}>
      <div className="skills__installer-copy">
        <h2 id="skills-installer-title">Install from GitHub</h2>
        <p>Paste a link to a skill folder or its <code>SKILL.md</code> file. For a repository with multiple skills, link to the one you want.</p>
      </div>
      <form className="skills__install-form" onSubmit={(event) => void install(event)}>
        <label htmlFor="skills-github-url">GitHub link</label>
        <div className="skills__install-controls">
          <input id="skills-github-url" type="url" value={url} disabled={installing}
            onChange={(event) => { setUrl(event.currentTarget.value); setError(null); setResult(null); }}
            placeholder="https://github.com/owner/repo/tree/main/skills/my-skill"
            autoComplete="off" spellCheck={false}
            aria-describedby={error ? "skills-github-help skills-github-error" : "skills-github-help"}
            aria-invalid={error !== null} required />
        </div>
        <div className="skills__install-target-row">
          <label htmlFor="skills-install-provider">Install for</label>
          <select id="skills-install-provider" className="skills__select" value={providerId}
            onChange={(event) => { setProviderId(event.currentTarget.value); setError(null); setResult(null); }}
            disabled={installing || loadingProviders || !!providerError || providers.length === 0}>
            {loadingProviders ? <option value={providerId}>Finding agents…</option> : providers.length === 0 ? <option value="">No supported agent found</option> :
              providers.map((provider) => <option key={provider.providerId} value={provider.providerId}>{provider.providerName}</option>)}
          </select>
          <button type="submit" className="skills__install-button" disabled={installing || !url.trim() || !providerId || loadingProviders || !!providerError}>
            {installing ? <><RefreshIcon size={13} /> Installing…</> : <><PlusIcon size={13} /> Install skill</>}
          </button>
        </div>
        <p id="skills-github-help" className="skills__install-help">{installing ? "Downloading and installing. This may take up to 90 seconds." : "Existing skills are kept intact."}</p>
        {(providerError || (!loadingProviders && providers.length === 0)) && (
          <p className="skills__install-help" role="status">{providerError ?? "Set up a supported agent, then check again."}
            <button type="button" className="skills__text-button" onClick={() => setRetry((value) => value + 1)} disabled={loadingProviders}>Check again</button>
          </p>
        )}
        {error && <p id="skills-github-error" className="skills__install-error" role="alert">{error}</p>}
        {result && <div className="skills__install-success" role="status"><CheckIcon size={14} /><div>
          <strong>{result.name} {result.targets[0]?.action === "alreadyCurrent" ? "is already installed" : "installed"}.</strong>
          <span> Available for {result.targets[0]?.providerName ?? "your agent"}.</span>
          {result.warnings.map((warning) => <p key={warning}>{warning}</p>)}
        </div></div>}
      </form>
    </section>
  );
}

export function Skills({
  runtimes,
  projectPath = null,
  projectId = null,
  runtime = null,
  onUseInAgentChat,
}: {
  runtimes?: RuntimeDetection[] | null;
  projectPath?: string | null;
  projectId?: string | null;
  runtime?: RuntimeSessionsApi | null;
  onUseInAgentChat?: (command: string) => void;
} = {}) {
  const searchInputId = useId();
  const [skills, setSkills] = useState<InstalledSkill[]>([]);
  const [query, setQuery] = useState("");
  const [selectedRuntime, setSelectedRuntime] = useState<string>("all");
  const [selectedCategory, setSelectedCategory] = useState<SkillCategory>("all");
  const [sortBy, setSortBy] = useState<"name-asc" | "name-desc" | "runtime" | "command">("name-asc");
  const [viewMode, setViewMode] = useState<"grid" | "list">("grid");
  const [showGuide, setShowGuide] = useState(false);
  const [showInstaller, setShowInstaller] = useState(false);
  const [inspectSkill, setInspectSkill] = useState<InstalledSkill | null>(null);
  const [terminalSkill, setTerminalSkill] = useState<InstalledSkill | null>(null);
  const [terminalError, setTerminalError] = useState<string | null>(null);
  const [terminalSending, setTerminalSending] = useState(false);
  const [reconcilingSkillId, setReconcilingSkillId] = useState<string | null>(null);
  const [actionNotice, setActionNotice] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const runningSessions = useMemo(() => {
    const unique = new Map<string, RuntimeSessionRecord>();
    for (const session of Object.values(runtime?.byTerminal ?? {})) {
      if (
        projectId !== null &&
        session.projectId === projectId &&
        session.status === "running" &&
        session.runtimeId !== "terminal"
      ) {
        unique.set(session.id, session);
      }
    }
    return Array.from(unique.values()).sort((left, right) =>
      `${left.runtimeName}:${left.id}`.localeCompare(`${right.runtimeName}:${right.id}`),
    );
  }, [projectId, runtime?.byTerminal]);

  const refresh = async () => {
    setLoading(true);
    setError(null);
    try {
      setSkills(await listInstalledSkills(projectPath));
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setLoading(false);
    }
  };

  const reconcile = async (skill: InstalledSkill) => {
    if (reconcilingSkillId !== null) return;
    setReconcilingSkillId(skill.id);
    setError(null);
    setActionNotice(null);
    try {
      const plan = await skillReconciliationPlan(skill.id, projectPath);
      const installable = plan.targets.filter((target) => target.action === "install");
      const skippedProviders = [
        ...new Set(
          plan.targets
            .filter((target) => target.action !== "install" && target.action !== "alreadyCurrent")
            .map((target) => target.providerName),
        ),
      ];
      if (plan.targets.length === 0) {
        setError(
          plan.warnings[0] ??
            "No other detected provider has an empty verified native skill destination.",
        );
        return;
      }
      if (installable.length === 0) {
        const currentCount = plan.targets.filter((target) => target.action === "alreadyCurrent").length;
        const skippedNote = skippedProviders.length > 0
          ? ` Skipped: ${skippedProviders.join(", ")}.`
          : "";
        setActionNotice(
          currentCount > 0
            ? `${skill.name} is already current at ${currentCount} verified destination${currentCount === 1 ? "" : "s"}.${skippedNote}`
            : `No new native copy was created for ${skill.name}.${skippedNote}`,
        );
        return;
      }
      const confirmed = window.confirm(
        `Dry run for “${skill.name}”:\n\n${plan.targets
          .map(
            (target) => {
              const destination = target.destination === "" ? "" : `\n  ${target.destination}`;
              return `${target.providerName}: ${target.action} · delivery ${skillDeliveryLabel(target.delivery)} · reload ${skillReloadLabel(target.reload)}${destination}\n  ${target.reason}`;
            },
          )
          .join("\n\n")}\n\n${
          plan.warnings.length > 0
            ? `Warnings: ${plan.warnings.join("; ")}\n\n`
            : ""
        }Create these verified copies? Existing folders are kept intact and no scripts are run.`,
      );
      if (!confirmed) return;
      const applied = await applySkillReconciliation(skill.id, projectPath);
      await refresh();
      const installed = applied.plan.targets.filter((target) => target.action === "installed");
      const failed = applied.plan.targets.filter((target) => target.action === "failed");
      const protectedTargets = applied.plan.targets.filter((target) => target.action === "skipExisting");
      const skippedTargets = applied.plan.targets.filter((target) => target.action === "skip");
      const warnings = [...new Set([...applied.plan.warnings, ...applied.warnings])];
      if (failed.length > 0) {
        const failures = failed.map((target) => `${target.providerName}: ${target.reason}`).join("; ");
        setError(`Some verified copies were not created: ${failures}${warnings.length > 0 ? ` Warnings: ${warnings.join("; ")}` : ""}`);
        return;
      }
      const protectedNote = protectedTargets.length > 0
        ? ` Existing content kept at ${protectedTargets.map((target) => target.providerName).join(", ")}.`
        : "";
      const skippedNote = skippedTargets.length > 0
        ? ` Skipped: ${skippedTargets.map((target) => target.providerName).join(", ")}.`
        : "";
      setActionNotice(
        `${installed.length > 0 ? `Prepared ${installed.length} verified ${installed.length === 1 ? "copy" : "copies"}` : `No new copies were created`} for ${skill.name}.${protectedNote}${skippedNote}${warnings.length > 0 ? ` Warnings: ${warnings.join("; ")}` : ""}`,
      );
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setReconcilingSkillId(null);
    }
  };

  const sendToTerminal = (skill: InstalledSkill) => {
    setTerminalSkill(skill);
    setTerminalError(null);
    setActionNotice(null);
  };

  const sendSkillToSession = (skill: InstalledSkill, session: RuntimeSessionRecord) => {
    if (runtime === null || terminalSending) return;
    setTerminalError(null);
    setTerminalSending(true);
    void submitRuntimeSessionSkill(
      session.id,
      skillInvocationCommand(skill),
    )
      .then(() => {
        setTerminalSkill(null);
        setActionNotice(`${skillInvocationCommand(skill)} sent to ${session.runtimeName}.`);
      })
      .catch((cause: unknown) => setTerminalError(errorMessage(cause)))
      .finally(() => setTerminalSending(false));
  };

  useEffect(() => {
    void refresh();
  }, [projectPath]);

  const runtimesList = useMemo(() => {
    const set = new Set<string>();
    for (const s of skills) {
      for (const installation of s.installations) {
        set.add(installation.providerName);
      }
    }
    for (const runtime of runtimes ?? []) {
      if (runtime.installationStatus === "installed") set.add(runtime.displayName);
    }
    return Array.from(set).sort();
  }, [skills, runtimes]);

  const categoryCounts = useMemo(() => {
    const counts: Record<SkillCategory, number> = {
      all: skills.length,
      design: 0,
      workflow: 0,
      code: 0,
      testing: 0,
      animation: 0,
      tools: 0,
    };
    for (const skill of skills) {
      const cat = classifySkill(skill);
      counts[cat] = (counts[cat] || 0) + 1;
    }
    return counts;
  }, [skills]);

  const filteredSkills = useMemo(() => {
    const needle = query.trim().toLowerCase();

    return skills
      .filter((skill) => {
        if (
          selectedRuntime !== "all" &&
          !skill.installations.some(
            (installation) => installation.providerName === selectedRuntime,
          )
        ) {
          return false;
        }
        if (selectedCategory !== "all" && classifySkill(skill) !== selectedCategory) {
          return false;
        }
        if (needle === "") return true;

        const text = [
          skill.name,
          skill.description,
          skillProviderLabel(skill),
          skill.slashCommand,
          skill.sourcePath,
          skillAvailabilitySummary(skill),
          classifySkill(skill),
        ]
          .join(" ")
          .toLowerCase();

        return text.includes(needle);
      })
      .sort((a, b) => {
        if (sortBy === "name-asc") return a.name.localeCompare(b.name);
        if (sortBy === "name-desc") return b.name.localeCompare(a.name);
        if (sortBy === "runtime") return skillProviderLabel(a).localeCompare(skillProviderLabel(b)) || a.name.localeCompare(b.name);
        if (sortBy === "command") return a.slashCommand.localeCompare(b.slashCommand);
        return 0;
      });
  }, [skills, query, selectedRuntime, selectedCategory, sortBy]);

  const groupedByRuntime = useMemo(() => {
    const grouped = new Map<string, InstalledSkill[]>();
    for (const skill of filteredSkills) {
      const group =
        skill.sourceKind === "project"
          ? "Project skills"
          : skill.sourceKind === "provider"
            ? "Provider skills"
            : "User skills";
      const entries = grouped.get(group) ?? [];
      entries.push(skill);
      grouped.set(group, entries);
    }
    return [...grouped.entries()];
  }, [filteredSkills]);

  const resetFilters = () => {
    setQuery("");
    setSelectedRuntime("all");
    setSelectedCategory("all");
    setSortBy("name-asc");
  };

  const isFiltering = query !== "" || selectedRuntime !== "all" || selectedCategory !== "all";

  return (
    <div className="skills">
      {terminalSkill !== null ? (
        <SkillTerminalPicker
          skill={terminalSkill}
          sessions={runningSessions}
          sending={terminalSending}
          error={terminalError}
          onClose={() => {
            if (!terminalSending) setTerminalSkill(null);
          }}
          onSend={(session) => sendSkillToSession(terminalSkill, session)}
        />
      ) : null}
      {inspectSkill && (
        <SkillDetailModal
          skill={inspectSkill}
          onClose={() => setInspectSkill(null)}
          onReconcile={() => { void reconcile(inspectSkill); setInspectSkill(null); }}
          reconciling={reconcilingSkillId !== null}
        />
      )}

      <header className="skills__header">
        <div className="skills__header-info">
          <div className="skills__title-row"><h1>Skills</h1><span className="skills__library-count">{loading ? "…" : skills.length}</span></div>
          <p className="skills__intro">Your agent’s toolkit. Find a skill and put it to work.</p>
        </div>

        <div className="skills__header-actions">
          <button
            type="button"
            className={`skills__guide-btn ${showGuide ? "skills__guide-btn--active" : ""}`}
            onClick={() => setShowGuide((prev) => !prev)}
            title="Toggle skills creation and usage guide"
          >
            {showGuide ? "Hide guide" : "How skills work"}
          </button>
          <button
            type="button"
            className="skills__refresh"
            onClick={() => void refresh()}
            disabled={loading}
            title="Scan and refresh local skill folders"
          >
            <span className={loading ? "skills__spin-icon" : ""}>
              <RefreshIcon size={13} />
            </span>
            {loading ? "Scanning…" : "Refresh"}
          </button>
          <button type="button" className="skills__add-button" aria-expanded={showInstaller} aria-controls="skills-installer" onClick={() => setShowInstaller((value) => !value)}>
            <PlusIcon size={15} /> Add skill
          </button>
        </div>
      </header>

      {showGuide && <SkillsGuideBanner onClose={() => setShowGuide(false)} />}

      {actionNotice !== null ? (
        <p className="skills__action-notice" role="status">
          <CheckIcon size={14} /> {actionNotice}
        </p>
      ) : null}

      <SkillInstaller visible={showInstaller} onInstalled={refresh} />

      <div className="skills__controls-panel">
        <div className="skills__search-bar">
          <SearchIcon size={15} />
          <input
            id={searchInputId}
            type="search"
            value={query}
            onChange={(event) => setQuery(event.currentTarget.value)}
            placeholder="Search skills…"
            aria-label="Search installed skills"
          />
          {query && (
            <button
              type="button"
              className="skills__search-clear"
              onClick={() => setQuery("")}
              aria-label="Clear search query"
            >
              <CloseIcon size={12} />
            </button>
          )}
        </div>

        <div className="skills__filter-bar">
          <div className="skills__category-pills" role="group" aria-label="Filter by category">
            {CATEGORIES.map((cat) => {
              const count = categoryCounts[cat.id];
              const isSelected = selectedCategory === cat.id;
              return (
                <button
                  key={cat.id}
                  type="button"
                  aria-pressed={isSelected}
                  className={`skills__category-pill ${isSelected ? "skills__category-pill--active" : ""}`}
                  onClick={() => setSelectedCategory(cat.id)}
                  title={cat.description}
                >
                  <span className="skills__cat-name">{cat.label}</span>
                  <span className="skills__cat-count">{count}</span>
                </button>
              );
            })}
          </div>

          <div className="skills__filter-right">
            {runtimesList.length > 1 && (
              <select
                className="skills__select"
                value={selectedRuntime}
                onChange={(e) => setSelectedRuntime(e.target.value)}
                aria-label="Filter by runtime"
              >
                <option value="all">All agents</option>
                {runtimesList.map((rt) => (
                  <option key={rt} value={rt}>
                    {rt}
                  </option>
                ))}
              </select>
            )}

            <select
              className="skills__select"
              value={sortBy}
              onChange={(e) => setSortBy(e.target.value as typeof sortBy)}
              aria-label="Sort skills"
            >
              <option value="name-asc">Sort: A → Z</option>
              <option value="name-desc">Sort: Z → A</option>
              <option value="runtime">Sort: Runtime</option>
              <option value="command">Sort: Command</option>
            </select>

            <div className="skills__view-toggle" role="group" aria-label="View layout">
              <button
                type="button"
                className={`skills__view-btn ${viewMode === "grid" ? "skills__view-btn--active" : ""}`}
                onClick={() => setViewMode("grid")}
                aria-label="Grid view"
                aria-pressed={viewMode === "grid"}
                title="Grid cards"
              >
                <GridIcon size={13} />
              </button>
              <button
                type="button"
                className={`skills__view-btn ${viewMode === "list" ? "skills__view-btn--active" : ""}`}
                onClick={() => setViewMode("list")}
                aria-label="Table list view"
                aria-pressed={viewMode === "list"}
                title="Compact list"
              >
                <LayersIcon size={13} />
              </button>
            </div>
          </div>
        </div>
      </div>

      {error !== null ? (
        <div className="skills__state skills__state--error" role="alert">
          <AlertIcon size={20} />
          <div className="skills__state-content">
            <strong>Skill discovery failed</strong>
            <p>{error}</p>
          </div>
          <button type="button" className="skills__state-action" onClick={() => void refresh()}>
            Try again
          </button>
        </div>
      ) : loading ? (
        <div className="skills__state skills__state--loading">
          <span className="skills__spinner" />
          <div className="skills__state-content">
            <strong>Scanning local skill folders...</strong>
            <p>Looking in Claude Code, Codex, and workspace directories.</p>
          </div>
        </div>
      ) : filteredSkills.length === 0 ? (
        <div className="skills__state skills__state--empty">
          <div className="skills__empty-mark">
            <CodeIcon size={22} />
          </div>
          <div className="skills__state-content">
            <strong>{skills.length === 0 ? "No installed skills found" : "No matching skills"}</strong>
            <p>
              {skills.length === 0
                ? "Add your first skill from GitHub to get started."
                : "Try adjusting your search query, runtime, or category filter."}
            </p>
          </div>
          {skills.length === 0 && !isFiltering && <button type="button" className="skills__btn-primary" onClick={() => setShowInstaller(true)}>Add skill</button>}
          {isFiltering && (
            <button type="button" className="skills__state-action" onClick={resetFilters}>
              Clear all filters
            </button>
          )}
        </div>
      ) : viewMode === "list" ? (
        <div className="skills__table-container">
          <table className="skills__table">
            <thead>
              <tr>
                <th className="skills__th-name">Skill</th>
                <th className="skills__th-runtime">Runtime</th>
                <th className="skills__th-category">Category</th>
                <th className="skills__th-command">Slash Command</th>
                <th className="skills__th-desc">Description</th>
                <th className="skills__th-actions" aria-label="Actions" />
              </tr>
            </thead>
            <tbody>
              {filteredSkills.map((skill) => (
                <SkillTableRow
                  key={skill.id}
                  skill={skill}
                  onInspect={() => setInspectSkill(skill)}
                  onReconcile={() => void reconcile(skill)}
                  reconciling={reconcilingSkillId === skill.id}
                  onUseInAgentChat={() => onUseInAgentChat?.(skillInvocationCommand(skill))}
                  onSendToTerminal={() => sendToTerminal(skill)}
                />
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <div className="skills__groups">
          {groupedByRuntime.map(([runtime, entries]) => (
            <section className="skills__group" key={runtime}>
              <div className="skills__group-heading">
                <div className="skills__group-heading-left">
                  <TerminalIcon size={14} />
                  <h2>{runtime}</h2>
                </div>
                <span className="skills__group-count">
                  {entries.length} {entries.length === 1 ? "skill" : "skills"}
                </span>
              </div>
              <div className="skills__grid">
                {entries.map((skill) => (
                  <SkillCard
                    key={skill.id}
                    skill={skill}
                    onInspect={() => setInspectSkill(skill)}
                    onUseInAgentChat={() => onUseInAgentChat?.(skillInvocationCommand(skill))}
                    onSendToTerminal={() => sendToTerminal(skill)}
                  />
                ))}
              </div>
            </section>
          ))}
        </div>
      )}
    </div>
  );
}
