import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { ProjectRecord } from "../types";
import {
  ActivityIcon, CheckIcon, ChevronIcon, CloseIcon, EyeIcon, FolderIcon,
  GitBranchIcon, MonitorIcon, RefreshIcon, SearchIcon, TerminalIcon, ZapIcon,
} from "../components/Icons";
import "./FlagsmithLab.css";

type LabStatus = { running: boolean; missing: string[]; url: string };
type LabOperation = "start" | "stop" | "preflight";
type LabResult = { success: boolean; report: string };

const expectedChecks = [
  { name: "Exposure events", detail: "Flagsmith records who saw a variant.", Icon: EyeIcon },
  { name: "Conversion events", detail: "Flagsmith receives the expected goal events.", Icon: ZapIcon },
  { name: "Traffic split", detail: "Variant allocation matches the configured weights.", Icon: GitBranchIcon },
  { name: "Variant rendering", detail: "The browser shows the assigned variant.", Icon: MonitorIcon },
];

type PreflightCheck = { passed: boolean; name: string; detail: string };
type ExperimentReport = { name: string; checks: PreflightCheck[] };

function reportChecks(report: string) {
  const experiments: ExperimentReport[] = [];
  for (const line of report.split("\n")) {
    if (line.startsWith("### ")) {
      experiments.push({ name: line.slice(4).replace(/`/g, ""), checks: [] });
      continue;
    }
    const match = line.match(/^\| (✅|❌) \| (.+?) \| (.*)\|$/);
    if (!match) continue;
    experiments[experiments.length - 1]?.checks.push({
      passed: match[1] === "✅",
      name: match[2].replace(/`/g, ""),
      detail: match[3].trim().replace(/\\\|/g, "|"),
    });
  }
  return experiments.filter((experiment) => experiment.checks.length > 0);
}

function ProjectPicker({ projects, selected, disabled, onChange }: {
  projects: ProjectRecord[];
  selected?: ProjectRecord;
  disabled: boolean;
  onChange: (project: ProjectRecord) => void;
}) {
  const id = useId();
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const term = query.trim().toLocaleLowerCase();
  const matches = projects.filter((project) =>
    project.name.toLocaleLowerCase().includes(term) || project.canonicalPath.toLocaleLowerCase().includes(term));
  const expanded = open && !disabled && projects.length > 0;
  const activeIndex = Math.min(active, matches.length - 1);

  useEffect(() => {
    if (!expanded) return;
    search.current?.focus();
    function dismiss(event: PointerEvent) {
      if (event.target instanceof Node && !root.current?.contains(event.target)) setOpen(false);
    }
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [expanded]);

  useEffect(() => {
    if (expanded && activeIndex >= 0) {
      list.current?.children[activeIndex]?.scrollIntoView({ block: "nearest" });
    }
  }, [activeIndex, expanded]);

  function show() {
    setQuery("");
    setActive(Math.max(0, projects.findIndex((project) => project.id === selected?.id)));
    setOpen(true);
  }

  function close() {
    setOpen(false);
    trigger.current?.focus();
  }

  function choose(project: ProjectRecord) {
    onChange(project);
    close();
  }

  function navigate(event: KeyboardEvent<HTMLInputElement>) {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "Escape" || (event.key === "Tab" && event.shiftKey)) {
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (event.key === "Enter" && matches[activeIndex]) {
      event.preventDefault();
      choose(matches[activeIndex]);
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      setActive(Math.max(0, Math.min(matches.length - 1, activeIndex + (event.key === "ArrowDown" ? 1 : -1))));
    }
  }

  return <div className="lab-picker" ref={root} onBlur={(event) => {
    if (!event.currentTarget.contains(event.relatedTarget)) setOpen(false);
  }}>
    <label htmlFor={`${id}-trigger`} id={`${id}-label`}>Project</label>
    <button type="button" id={`${id}-trigger`} ref={trigger} className="lab-picker-trigger"
      aria-labelledby={`${id}-label ${id}-value`} aria-expanded={expanded}
      aria-controls={expanded ? `${id}-popup` : undefined} disabled={disabled || !projects.length}
      onClick={() => expanded ? close() : show()}
      onKeyDown={(event) => {
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          if (expanded) search.current?.focus();
          else show();
        }
      }}>
      <span className="lab-picker-folder"><FolderIcon size={16} /></span>
      <span className="lab-picker-text">
        <span id={`${id}-value`}>{selected?.name ?? (projects.length ? "Choose a project" : "No available projects")}</span>
        {selected && <small title={selected.canonicalPath}>{selected.canonicalPath}</small>}
      </span>
      <span className="lab-picker-chevron"><ChevronIcon size={15} /></span>
    </button>
    {expanded && <div className="lab-picker-popup" id={`${id}-popup`}>
      <div className="lab-picker-search">
        <SearchIcon size={16} />
        <input ref={search} role="combobox" aria-label="Search projects" aria-expanded="true"
          aria-controls={`${id}-list`} aria-autocomplete="list"
          aria-activedescendant={activeIndex >= 0 ? `${id}-option-${activeIndex}` : undefined}
          placeholder="Search projects…" value={query} onChange={(event) => {
            setQuery(event.target.value);
            setActive(0);
          }} onKeyDown={navigate} />
      </div>
      <ul ref={list} id={`${id}-list`} role="listbox" aria-labelledby={`${id}-label`}>
        {matches.map((project, index) => <li key={project.id} id={`${id}-option-${index}`} role="option"
          aria-selected={project.id === selected?.id} data-active={index === activeIndex}
          onMouseDown={(event) => event.preventDefault()} onClick={() => choose(project)}>
          <FolderIcon size={16} />
          <span className="lab-picker-text">
            <span>{project.name}</span><small title={project.canonicalPath}>{project.canonicalPath}</small>
          </span>
          {project.id === selected?.id && <CheckIcon size={15} />}
        </li>)}
      </ul>
      {!matches.length && <div className="lab-picker-empty" role="status">No projects match your search.</div>}
    </div>}
  </div>;
}

export default function FlagsmithLab({ projects }: { projects: ProjectRecord[] }) {
  const [status, setStatus] = useState<LabStatus>();
  const [checking, setChecking] = useState(true);
  const [busy, setBusy] = useState<LabOperation>();
  const [projectId, setProjectId] = useState("");
  const [result, setResult] = useState<LabResult & { projectName: string }>();
  const [statusError, setStatusError] = useState("");
  const [serviceError, setServiceError] = useState("");
  const [error, setError] = useState("");
  const accessible = projects.filter((project) => project.folderAccessible);
  const selected = accessible.find((project) => project.id === projectId);

  async function refresh() {
    setChecking(true);
    setStatusError("");
    try {
      setStatus(await invoke<LabStatus>("flagsmith_lab_status"));
    } catch (cause) {
      setStatusError(String(cause));
    } finally {
      setChecking(false);
    }
  }

  useEffect(() => { void refresh(); }, []);

  async function run(operation: LabOperation) {
    setBusy(operation);
    setError("");
    if (operation === "preflight") setResult(undefined);
    else setServiceError("");
    try {
      const reply = await invoke<LabResult>("flagsmith_lab_run", {
        operation,
        projectId: operation === "preflight" ? projectId : null,
      });
      const report = reply.report.replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "").trim();
      if (operation === "preflight") setResult({ ...reply, report, projectName: selected?.name ?? "" });
      else if (!reply.success) setServiceError(report || "The local server could not be changed.");
    } catch (cause) {
      if (operation === "preflight") setError(String(cause));
      else setServiceError(String(cause));
    } finally {
      await refresh();
      setBusy(undefined);
    }
  }

  const canStart = status && !status.running &&
    !status.missing.some((name) => ["bash", "docker", "curl", "jq", "Docker Compose"].includes(name));
  const canPreflight = selected && status?.running && !status.missing.length;
  const checks = result ? reportChecks(result.report) : [];
  const runningPreflight = busy === "preflight" && !result && !error;
  const emptyReport = !result && !error;
  const verdict = checks.length ? result?.success ? "Preflight passed" : "Preflight failed" : result?.success ? "Completed" : "Check failed";
  const serviceLabel = checking ? "Checking" : statusError ? "Status unavailable" : status?.running ? "Running" : "Stopped";
  const readiness = checking ? "Checking local Flagsmith…" :
    statusError ? "Refresh the local Flagsmith status to continue." :
    !status?.running ? "Start the lab to enable preflight." :
    status.missing.length ? "Install the missing dependencies to continue." :
    !selected ? "Choose a project to enable preflight." : "";

  const serviceTone = statusError ? "error" : !checking && status?.running ? "ok" : "muted";
  const resultTone = result ? result.success ? "ok" : "error" : error ? "error" : runningPreflight ? "local" : "muted";

  return <div className="rg lab-page"><div className="lab-inner">
    <header className="lab-header">
      <div>
        <h1>Flagsmith Lab</h1>
        <p>Validate your experiment with real browser traffic before launch.</p>
      </div>
      <div className="lab-header-status">
        <span className="rg-status" data-tone={serviceTone} role="status">Flagsmith · {serviceLabel}</span>
      </div>
    </header>

    <div className="lab-layout">
      <div className="lab-panel lab-setup">
        <section className="lab-step" aria-labelledby="flagsmith-lab-service">
          <div className="lab-step-head">
            <span className="lab-step-index" aria-hidden="true">01</span>
            <h2 id="flagsmith-lab-service">Local Flagsmith</h2>
            <button type="button" className="rg-icon-button lab-refresh" aria-label="Refresh status" title="Refresh status"
              disabled={!!busy || checking} onClick={() => { setServiceError(""); void refresh(); }}><RefreshIcon size={15} /></button>
          </div>
          {status && !status.running && !statusError && <p className="lab-note">Docker needs to be running before you start the lab.</p>}
          {status?.running && !statusError && <p className="lab-note">Serving at <code>{status.url}</code></p>}
          {!!status?.missing.length && <p className="rg-callout" data-tone="warn">Install {status.missing.join(", ")} to continue.</p>}
          {(serviceError || statusError) && <p className="rg-callout rg-service-error" data-tone="error" role="alert">{[serviceError, statusError].filter(Boolean).join("\n")}</p>}
          <div className="lab-actions">
            {status?.running
              ? <button type="button" className="btn rg-quiet" disabled={!!busy || checking || !!statusError} onClick={() => void run("stop")}>
                {busy === "stop" ? "Stopping lab…" : "Stop lab"}
              </button>
              : <button type="button" className="btn rg-primary" disabled={!!busy || checking || !!statusError || !canStart} onClick={() => void run("start")}>
                <ZapIcon size={14} />{busy === "start" ? "Starting lab…" : "Start lab"}
              </button>}
          </div>
        </section>

        <section className="lab-step" aria-labelledby="flagsmith-lab-preflight">
          <div className="lab-step-head">
            <span className="lab-step-index" aria-hidden="true">02</span>
            <h2 id="flagsmith-lab-preflight">Experiment preflight</h2>
          </div>
          <ProjectPicker projects={accessible} selected={selected} disabled={!!busy} onChange={(project) => setProjectId(project.id)} />
          {!accessible.length && <p className="lab-note">Register a project with an accessible local folder in FlagForge AI.</p>}
          <p className="lab-note">Serve your app locally and add a trusted <code>preflight.config.mjs</code> to its root. The lab executes this file.</p>
          <div className="lab-actions lab-run">
            <button type="button" className="btn rg-primary" disabled={!!busy || checking || !!statusError || !canPreflight}
              onClick={() => void run("preflight")}>
              <ActivityIcon size={15} />{busy === "preflight" ? "Running preflight…" : "Run preflight"}
            </button>
            {readiness && !busy && <p className="lab-hint">{readiness}</p>}
          </div>
        </section>
      </div>

      <section className="lab-panel lab-results" aria-labelledby="flagsmith-lab-results">
        <div className="lab-results-head">
          <div>
            <h2 id="flagsmith-lab-results">Preflight results</h2>
            <p>{result?.projectName ? <>Last run for <strong>{result.projectName}</strong></> :
              runningPreflight ? <>Checking <strong>{selected?.name}</strong> against local Flagsmith.</> :
              "What the browser rendered and which events Flagsmith received."}</p>
          </div>
          <span className="rg-status" data-tone={resultTone} role="status">
            {result ? verdict : error ? "Check failed" : runningPreflight ? "Running" : "Awaiting run"}
          </span>
        </div>
        {emptyReport && <ol className="lab-checks" aria-label="Preflight checks" data-running={runningPreflight || undefined}>
          {expectedChecks.map(({ name, detail, Icon }) => <li key={name}>
            <span className="lab-check-icon" aria-hidden="true"><Icon size={15} /></span>
            <span className="lab-check-text">{name}<small>{detail}</small></span>
            <span className="lab-check-tag">{runningPreflight ? "Waiting" : "Pending"}</span>
          </li>)}
        </ol>}
        {error && <p className="rg-callout" data-tone="error" role="alert">{error}</p>}
        {checks.map((experiment, reportIndex) => <div className="rg-experiment-report" key={`${experiment.name}-${reportIndex}`}>
          <h3>{experiment.name}</h3>
          <ul className="lab-checks">{experiment.checks.map((check, index) => <li key={`${check.name}-${index}`}>
            <span className="lab-check-icon" data-passed={check.passed} aria-hidden="true">{check.passed ? <CheckIcon size={15} /> : <CloseIcon size={15} />}</span>
            <span className="lab-check-text">{check.name}{check.detail && <small>{check.detail}</small>}</span>
            <span className="lab-check-tag" data-passed={check.passed}>{check.passed ? "Passed" : "Failed"}</span>
          </li>)}</ul>
        </div>)}
        {!!result?.report && <details className="rg-details rg-lab-output" open={!checks.length || undefined}>
          <summary><TerminalIcon size={15} />{checks.length ? "Full report" : "Command output"}</summary>
          <pre className="rg-lab-report">{result.report}</pre>
        </details>}
      </section>
    </div>
  </div></div>;
}
