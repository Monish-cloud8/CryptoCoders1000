import {useEffect, useRef, useState, type CSSProperties} from 'react';
import {invoke} from '@tauri-apps/api/core';
import {applyDemo, describe, initialFlags, previewTreatment, type Action, type Draft, type Flag, type Outcome, type Proposal} from '../workspace/releaseGuard';
import type {ProjectRecord} from '../types';
import { FlaskIcon, ShieldCheckIcon } from '../components/Icons';
import ReleaseGuardCanary, {type CanaryEvidence} from './ReleaseGuardCanary';
import FlagsmithLab from './FlagsmithLab';
import './ReleaseGuard.css';

const demoDraft: Draft = {name:'checkout_v2', action:'rollout', percentage:10, reason:'Start at 10% and run the synthetic checkout checks before expanding.'};
const defaultRequest = 'Propose a 10% checkout_v2 rollout in this environment. Require checkout tests before approval and include rollback criteria.';
const steps = ['Connect', 'Plan', 'Approve', 'Canary', 'Recovery'];
const errorText = (error: unknown) => error instanceof Error ? error.message : String(error);
type Usage = {inputTokens:number; cachedInputTokens:number; outputTokens:number};
type Plan = {reply:string; calls:{name:string; arguments:Draft}[]; usage?:Usage; elapsedMs:number};
type Evaluation = {name:string; identity:string; enabled:boolean; treatment:boolean; found:boolean};
type Environment = {id:number; name:string; key:string};


function TrafficSplit({name, percent, proposed}: {name: string; percent: number; proposed: boolean}) {
  return <figure className="rg-traffic">
    <figcaption>
      <span>{proposed ? 'Proposed traffic split' : 'Configured traffic split'}</span>
      <code>{name}</code>
    </figcaption>
    <div className="rg-traffic-track" aria-hidden="true" style={{'--treatment': `${percent}%`} as CSSProperties}><span /></div>
    <div className="rg-traffic-legend">
      <span><i />Control <strong>{100 - percent}%</strong></span>
      <span><i />Treatment <strong>{percent}%</strong></span>
    </div>
  </figure>;
}

function ReleaseWorkflow({projects}: {projects:ProjectRecord[]}) {
  const [demo, setDemo] = useState(true);
  const [project, setProject] = useState('');
  const [environment, setEnvironment] = useState('');
  const [discovered, setDiscovered] = useState<{id:string; name:string; organisation:string}[]>([]);
  const [envs, setEnvs] = useState<Environment[]>([]);
  const [available, setAvailable] = useState<boolean|null>(null);
  const [connected, setConnected] = useState(false);
  const [changingTarget, setChangingTarget] = useState(false);
  const [liveFlags, setLiveFlags] = useState<Flag[]>([]);
  const [demoFlags, setDemoFlags] = useState<Flag[]>(initialFlags);
  const [livePending, setLivePending] = useState<Proposal[]>([]);
  const [demoPending, setDemoPending] = useState<Proposal[]>([]);
  const [liveHistory, setLiveHistory] = useState<Outcome[]>([]);
  const [demoHistory, setDemoHistory] = useState<Outcome[]>([]);
  const [draft, setDraft] = useState<Draft|null>(null);
  const [draftSource, setDraftSource] = useState('Manual draft');
  const [request, setRequest] = useState(defaultRequest);
  const [planResult, setPlanResult] = useState<Plan|null>(null);
  const [projectId, setProjectId] = useState('');
  const [repo, setRepo] = useState<{project:string; head:string|null; changedCount:number; changedFiles:{path:string}[]}|null>(null);
  const [reports, setReports] = useState<CanaryEvidence[]>([]);
  const [liveEvidenceAfter, setLiveEvidenceAfter] = useState(0);
  const [confirm, setConfirm] = useState<string|null>(null);
  const [inspectFlag, setInspectFlag] = useState('');
  const [planning, setPlanning] = useState(false);
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [identity, setIdentity] = useState('release-guard-demo-001');
  const [evaluation, setEvaluation] = useState<Evaluation|null>(null);
  const [bucket, setBucket] = useState(7);
  const lock = useRef(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const approvalButton = useRef<HTMLButtonElement>(null);
  const moveFocus = useRef(false);

  const targetProject = demo ? 'Sandbox' : project.trim();
  const targetEnv = demo ? 'Local demo' : environment.trim();
  const currentEnv = envs.find(row => row.key === targetEnv);
  const projectName = demo ? 'Sandbox' : discovered.find(row => row.id === targetProject)?.name ?? targetProject;
  const envName = demo ? 'Local demo' : currentEnv?.name ?? 'Manual environment';
  const scopeMatches = (item:{project:string; environment:string}) => item.project === targetProject && item.environment === targetEnv;
  const flags = demo ? demoFlags : liveFlags;
  const pending = (demo ? demoPending : livePending).filter(scopeMatches);
  const history = (demo ? demoHistory : liveHistory).filter(row => scopeMatches(row.proposal));
  const source = demo ? 'sandbox' : 'live-sdk';
  const scopedReports = reports.filter(row => row.source === source && scopeMatches(row));
  const proposal = pending[0];
  const lastChange = history.find(row => row.status !== 'rejected');
  const approved = lastChange?.status === 'approved' ? lastChange : undefined;
  const flag = flags.find(row => row.name === (inspectFlag || approved?.proposal.name));
  const recovering = !!flag && flag.enabled === false && approved?.proposal.action === 'disable' && approved.proposal.name === flag.name;
  const evidence = scopedReports.find(row => row.flag === flag?.name && row.startedAt >= Math.max(approved?.resolvedAt ?? 0, demo ? 0 : liveEvidenceAfter));
  const beforeRollback = recovering ? scopedReports.find(row => row.flag === flag?.name && row.startedAt < approved!.resolvedAt && row.assessment === 'rollback') : undefined;
  const scoped = demo || (connected && !changingTarget);
  const stage = !scoped ? 0 : proposal ? (proposal.action === 'disable' ? 4 : 2) :
    planning || draft || !flag || (!inspectFlag && approved?.proposal.action === 'create') ? 1 : recovering ? 4 : 3;
  const stageKey = !scoped ? 'connect' : proposal ? `approval-${proposal.id}` : stage === 1 ? (draft ? 'draft' : 'plan') : `${stage}-${flag?.name}`;

  useEffect(() => {
    if (moveFocus.current) {
      heading.current?.focus();
      moveFocus.current = false;
    }
  }, [stageKey]);
  useEffect(() => {
    if (confirm) approvalButton.current?.focus();
  }, [confirm]);

  function checkCli() {
    setAvailable(null);
    void invoke<{available:boolean}>('release_guard_status').then(result => setAvailable(result.available)).catch(() => setAvailable(false));
  }

  async function syncLive() {
    const [nextPending, nextHistory] = await Promise.all([invoke<Proposal[]>('release_guard_pending'), invoke<Outcome[]>('release_guard_history')]);
    setLivePending(nextPending);
    setLiveHistory(nextHistory);
  }

  async function run(label:string, action:()=>Promise<void>) {
    if (lock.current) return;
    lock.current = true;
    setBusy(label);
    setError('');
    setNotice('');
    try {
      await action();
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      lock.current = false;
      setBusy('');
    }
  }

  function resetStage() {
    moveFocus.current = true;
    setConfirm(null);
    setDraft(null);
    setPlanning(false);
    setInspectFlag('');
    setEvaluation(null);
    setError('');
    setNotice('');
  }

  function switchMode(next:boolean) {
    if (next === demo || lock.current) return;
    resetStage();
    setDemo(next);
    if (!next) checkCli();
  }

  function selectEnvironment(key:string) {
    resetStage();
    setEnvironment(key);
    setConnected(false);
    setLiveFlags([]);
    setPlanResult(null);
  }

  function selectProject(id:string) {
    setProject(id);
    setEnvs([]);
    selectEnvironment('');
    if (id) void run('Loading environments', async () => {
      const rows = await invoke<Environment[]>('release_guard_environments', {project:id});
      setEnvs(rows);
      if (!rows.length) setNotice('This project has no accessible environments.');
    });
  }

  async function readFlags() {
    const result = await invoke<{flags:Flag[]}>('release_guard_list', {project:targetProject, environment:targetEnv});
    setLiveFlags(result.flags);
    setLiveEvidenceAfter(Date.now());
  }

  function connect() {
    void run('Reading Flagsmith environment', async () => {
      await readFlags();
      await syncLive();
      moveFocus.current = true;
      setConnected(true);
      setChangingTarget(false);
      setNotice(`Connected to ${envName}.`);
    });
  }

  function openDraft(next:Draft, label:string) {
    moveFocus.current = true;
    setPlanning(true);
    setDraft(next);
    setDraftSource(label);
  }

  function plan() {
    if (demo) {
      openDraft({...demoDraft}, 'Simulated plan');
      return;
    }
    void run('Drafting with Codex', async () => {
      const started = performance.now();
      setPlanResult(null);
      const context = evidence ? `\nSynthetic canary for ${evidence.flag}: ${JSON.stringify(evidence.summary)}. Intentional fault: ${evidence.faultInjected}.` : '';
      const result = await invoke<Omit<Plan,'elapsedMs'>>('release_guard_plan', {
        project:targetProject, environment:targetEnv, request:request.trim()+context, projectId:projectId || null,
      });
      setPlanResult({...result, elapsedMs:Math.round(performance.now() - started)});
      const call = result.calls.find(item => item.name === 'propose_flag');
      if (call) openDraft({...call.arguments, percentage:call.arguments.percentage ?? null}, 'Codex draft');
      else setNotice('Codex returned advice without a flag proposal. Read its response below, then revise your request or draft manually.');
    });
  }

  function queue(next:Draft) {
    void run('Preparing exact approval', async () => {
      if (demo) {
        applyDemo(demoFlags, next);
        if (demoPending.some(row => row.name === next.name)) throw Error('Resolve the pending change to this flag first.');
        const current = demoFlags.find(row => row.name === next.name);
        setDemoPending(rows => [...rows, {...next, id:crypto.randomUUID(), project:targetProject,
          environment:targetEnv, before:current?.enabled ?? null, beforePercentage:current?.variants?.[0]?.weight ?? null, createdAt:Date.now()}]);
      } else {
        const queued = await invoke<Proposal>('release_guard_propose', {project:targetProject, environment:targetEnv, ...next});
        setLivePending(rows => [...rows, queued]);
      }
      moveFocus.current = true;
      setDraft(null);
      setPlanning(false);
    });
  }

  function decide(item:Proposal, approve:boolean) {
    if (!scopeMatches(item) || (approve && confirm !== item.id)) return;
    void run(approve ? 'Applying and verifying approved change' : 'Rejecting proposal', async () => {
      setConfirm(null);
      moveFocus.current = true;
      if (approve) {
        setInspectFlag('');
        setEvaluation(null);
      }
      if (demo) {
        if (approve) setDemoFlags(applyDemo(demoFlags, item));
        const message = approve ? 'Sandbox flag change applied and verified.' : 'Proposal rejected.';
        setDemoPending(rows => rows.filter(row => row.id !== item.id));
        setDemoHistory(rows => [{id:item.id, proposal:item, status:approve?'approved':'rejected', message, resolvedAt:Date.now()}, ...rows]);
        setNotice(message);
      } else {
        if (!approve) {
          await invoke('release_guard_reject', {id:item.id});
          setLivePending(rows => rows.filter(row => row.id !== item.id));
          await syncLive();
          setNotice('Proposal rejected.');
        } else {
          // The native command consumes the exact proposal and verifies the management read-back.
          try {
            const result = await invoke<{message:string}>('release_guard_approve', {id:item.id});
            setNotice(result.message);
          } finally {
            const [audit, readback] = await Promise.allSettled([syncLive(), readFlags()]);
            if (audit.status === 'rejected' || readback.status === 'rejected') {
              setConnected(false);
              setError('The latest outcome or flag state could not be loaded. Reconnect and check release evidence before attempting another change.');
            }
          }
        }
      }
    });
  }

  function prepareRollback(report:CanaryEvidence) {
    queue({name:report.flag, action:'disable', percentage:null,
      reason:`Synthetic checkout failed for ${report.summary.treatmentFailed} of ${report.summary.treatment} treatment identities, with ${report.summary.controlFailed} control failures and ${report.summary.errors} evaluation errors. ${report.faultInjected ? 'The coupon fault was intentionally injected. ' : ''}Disable the flag and recheck the same synthetic identities.`});
  }

  function copyProof() {
    void run('Preparing evidence pack', async () => {
      const pack = {
        schema:'proofstack.release-guard/v2', source, generatedAt:new Date().toISOString(),
        target:{project:targetProject, environment:envName},
        aiPlan:!demo && planResult ? {reply:planResult.reply, usage:planResult.usage, elapsedMs:planResult.elapsedMs} : null,
        approvals:history.map(row => ({...row, proposal:{...row.proposal, environment:envName}})),
        canary:scopedReports.map(row => ({...row, environment:envName})),
        note:'Synthetic checkout assertions. Environment SDK keys are redacted.',
      };
      let json = JSON.stringify(pack, null, 2);
      const keys = new Set([environment, ...envs.map(row => row.key), ...reports.filter(row => row.source === 'live-sdk').map(row => row.environment), ...liveHistory.map(row => row.proposal.environment)]);
      for (const key of keys) if (key.trim().length >= 8) json = json.split(key.trim()).join('[redacted environment key]');
      await navigator.clipboard.writeText(json);
      setNotice('Evidence pack copied as JSON.');
    });
  }

  const blocked = !!busy;
  const production = currentEnv && /prod/i.test(currentEnv.name);
  const before = proposal?.before === null ? 'Flag does not exist' : proposal?.before ? 'Enabled' : 'Disabled';
  const headingText = !scoped ? 'Connect to Flagsmith' : proposal ? (proposal.action === 'disable' ? 'Approve rollback' : 'Approve exact change') :
    stage === 1 ? (draft ? 'Review the draft' : 'Draft a release plan') : recovering ? 'Verify recovery' : 'Check the canary';
  const hasTarget = !!(project.trim() && environment.trim());
  const hasEvidence = history.length > 0 || scopedReports.length > 0;

  const candidate = proposal ?? draft ?? (demo && stage === 1 ? demoDraft : null);
  const proposedPercent = candidate?.action === 'rollout' ? candidate.percentage :
    candidate?.action === 'disable' || candidate?.action === 'create' ? 0 : null;
  const configuredPercent = flag?.variants?.length === 1 ? (flag.enabled ? flag.variants[0].weight : 0) : null;
  const traffic = candidate?.name && proposedPercent !== null && Number.isInteger(proposedPercent) &&
    proposedPercent >= 0 && proposedPercent <= 100
    ? {name: candidate.name, percent: proposedPercent, proposed: true}
    : !candidate && flag && configuredPercent !== null
      ? {name: flag.name, percent: configuredPercent, proposed: false}
      : null;

  return <div className="rg"><div className="rg-inner">
    <header className="rg-hero">
      <div><h1>Release Guard</h1><p>Review rollout changes and verify what reaches users.</p></div>
      <div className="rg-mode" role="group" aria-label="Release Guard mode">
        <button aria-pressed={demo} disabled={blocked} onClick={() => switchMode(true)}>Sandbox</button>
        <button aria-pressed={!demo} disabled={blocked} onClick={() => switchMode(false)}>Live Flagsmith</button>
      </div>
    </header>

    <div className="rg-workflow">
      <div className="rg-context">
        <span className="rg-status" data-tone={demo ? 'local' : scoped ? 'ok' : 'muted'}>
          {demo ? 'Local sandbox' : scoped ? 'Connected' : 'Disconnected'}
        </span>
        <span className="rg-target">{demo ? 'Simulated flags' : scoped ? `${projectName} / ${envName}` : 'Flagsmith Cloud'}</span>
        {!demo && scoped && <button className="btn rg-quiet" disabled={blocked} onClick={() => {
          resetStage();
          setChangingTarget(true);
        }}>Change environment</button>}
      </div>
      <ol className="rg-journey" aria-label="Release workflow">
        {steps.map((label, index) => <li key={label} aria-current={index === stage ? 'step' : undefined}>
          <span className="rg-step-number" aria-hidden="true">{index + 1}</span>{label}
        </li>)}
      </ol>
    </div>

    <div className="rg-layout">
      <main className="rg-panel rg-main" aria-labelledby="rg-heading">
        <header className="rg-stage-head">
          <h2 id="rg-heading" ref={heading} tabIndex={-1}>{headingText}</h2>
        </header>
        <div className="rg-feedback" aria-live="polite">
          {busy && <div className="rg-callout" role="status">{busy}…</div>}
          {!busy && error && <div className="rg-callout" data-tone="error" role="alert">{error}</div>}
          {!busy && !error && notice && <div className="rg-callout" role="status">{notice}</div>}
        </div>
        {traffic && <TrafficSplit {...traffic} />}

        {!scoped && <>
          <p>Use a signed-in Flagsmith CLI to discover your projects. Choose an isolated Development environment for the demo.</p>
          {available === false && <div className="rg-callout" data-tone="warn">Flagsmith CLI is unavailable in this build or app session. Check your CLI installation, then check again.</div>}
          {available === null && <p role="status">Checking for the Flagsmith CLI…</p>}
          {available === true && <p className="rg-note">If discovery asks you to sign in, run <code>flagsmith login</code> locally and retry.</p>}
          {discovered.length > 0 && <div className="rg-fields">
            <label>Project<select value={project} disabled={blocked} onChange={event => selectProject(event.target.value)}>
              <option value="">Choose project</option>{discovered.map(row => <option key={row.id} value={row.id}>{row.name} · {row.organisation}</option>)}
            </select></label>
            <label>Environment<select value={environment} disabled={blocked || !envs.length} onChange={event => selectEnvironment(event.target.value)}>
              <option value="">Choose environment</option>{envs.map(row => <option key={row.id} value={row.key}>{row.name}</option>)}
            </select></label>
          </div>}
          {production && <div className="rg-callout" data-tone="warn">Production environment selected. Use Development for the demo.</div>}
          <div className="rg-actions">
            {hasTarget ? <button className="btn rg-primary" disabled={blocked} onClick={connect}>Connect environment</button> : available === false ?
              <button className="btn rg-primary" disabled={blocked} onClick={checkCli}>Check CLI again</button> :
              <button className={`btn ${discovered.length ? 'rg-quiet' : 'rg-primary'}`} disabled={blocked || available !== true} onClick={() => void run('Discovering projects', async () => {
                const rows = await invoke<typeof discovered>('release_guard_discover');
                setDiscovered(rows);
                if (!rows.length) setNotice('No accessible projects found. Check your CLI sign-in and project access.');
              })}>{discovered.length ? 'Refresh projects' : 'Discover projects'}</button>}
            {connected && <button className="btn rg-quiet" disabled={blocked} onClick={() => {moveFocus.current = true; setChangingTarget(false);}}>Return to release</button>}
          </div>
          <details className="rg-details"><summary>Manual connection</summary>
            <div className="rg-fields">
              <label>Project ID<input inputMode="numeric" value={project} disabled={blocked} onChange={event => {
                setProject(event.target.value); setEnvs([]); selectEnvironment('');
              }}/></label>
              <label>Environment SDK key<input type="password" autoComplete="off" value={environment} disabled={blocked} onChange={event => selectEnvironment(event.target.value)}/></label>
            </div>
          </details>
        </>}

        {scoped && stage === 1 && !draft && <>
          {lastChange?.status === 'failed' && <div className="rg-callout" data-tone="warn">
            {lastChange.proposal.name} · Management verification failed. Check the current flag state and release evidence before proposing another change.
          </div>}
          {approved?.proposal.action === 'create' && <div className="rg-callout">{approved.proposal.name} was created disabled. Draft a rollout as a separate approval.</div>}
          {demo ? <p>Try a 10% rollout for <code>checkout_v2</code> with synthetic users.</p> :
            <label>Release request<textarea rows={3} value={request} disabled={blocked} onChange={event => setRequest(event.target.value)}/></label>}
          <div className="rg-actions"><button className="btn rg-primary" disabled={blocked || (!demo && !request.trim())} onClick={plan}>{demo ? 'Review sample rollout' : 'Draft with Codex'}</button></div>
          {!demo && !flags.some(row => row.name === 'checkout_v2') && <p className="rg-note">Need a rollout-ready demo flag? Use <strong>Prepare demo flag</strong> under Flags and settings.</p>}
          {!demo && <details className="rg-details"><summary>Repository context</summary>
            <label>FlagForge AI repository<select value={projectId} disabled={blocked} onChange={event => {setProjectId(event.target.value); setRepo(null);}}>
              <option value="">No repository metadata</option>{projects.filter(row => row.isGitRepository && row.folderAccessible).map(row => <option key={row.id} value={row.id}>{row.name}</option>)}
            </select></label>
            <p>Codex receives file names and Git status for the selected repository. Record actual test results before approval.</p>
            <button className="btn rg-quiet" disabled={blocked || !projectId} onClick={() => void run('Inspecting repository', async () => setRepo(await invoke('release_guard_repo', {projectId})))}>Inspect changes</button>
            {repo && <div className="rg-callout"><strong>{repo.project} · {repo.changedCount} changed files</strong><div>HEAD {repo.head?.slice(0,8) ?? 'uncommitted'}</div>{repo.changedFiles.slice(0,8).map(row => <div key={row.path}>{row.path}</div>)}</div>}
          </details>}
        </>}

        {scoped && stage === 1 && draft && <>
          <p><span className="rg-chip">{draftSource}</span> Review the proposed scope and prerequisites before sending it for approval.</p>
          <dl className="rg-facts"><div><dt>Flag</dt><dd><code>{draft.name || 'Enter a flag name'}</code></dd></div><div><dt>Operation</dt><dd>{describe(draft)}</dd></div></dl>
          <p className="rg-reason">{draft.reason}</p>
          <details className="rg-details" open={draftSource === 'Manual draft' ? true : undefined}><summary>Edit draft</summary>
            <div className="rg-fields">
              <label>Flag name<input value={draft.name} disabled={blocked} onChange={event => setDraft({...draft, name:event.target.value})}/></label>
              <label>Operation<select value={draft.action} disabled={blocked} onChange={event => {
                const action = event.target.value as Action;
                setDraft({...draft, action, percentage:action === 'rollout' ? draft.percentage ?? 10 : null});
              }}><option value="create">Create disabled</option><option value="enable">Enable</option><option value="rollout">Treatment rollout</option><option value="disable">Disable / rollback</option></select></label>
            </div>
            {draft.action === 'rollout' && <label>Treatment allocation (%)<input type="number" min={0} max={100} step={1} value={draft.percentage ?? ''} disabled={blocked}
              onChange={event => setDraft({...draft, percentage:event.target.value === '' ? null : Number(event.target.value)})}/></label>}
            <label>Reason and test prerequisites<textarea rows={3} value={draft.reason} disabled={blocked} onChange={event => setDraft({...draft, reason:event.target.value})}/></label>
          </details>
          <div className="rg-actions">
            <button className="btn rg-primary" disabled={blocked || !draft.name.trim() || !draft.reason.trim() || (draft.action === 'rollout' && (draft.percentage === null || !Number.isInteger(draft.percentage) || draft.percentage < 0 || draft.percentage > 100))} onClick={() => queue(draft)}>Queue for approval</button>
            <button className="btn rg-quiet" disabled={blocked} onClick={() => {moveFocus.current = true; setDraft(null);}}>Back to plan</button>
          </div>
        </>}

        {scoped && proposal && <>
          <p>{demo ? 'Review this simulated change.' : 'Approval applies this exact operation to Flagsmith. Compare the target and before state with your intended release.'}</p>
          {production && <div className="rg-callout" data-tone="warn">This approval targets a production environment.</div>}
          <dl className="rg-facts">
            <div><dt>Flag</dt><dd><code>{proposal.name}</code></dd></div>
            <div><dt>Operation</dt><dd>{describe(proposal)}</dd></div>
            <div><dt>Project{!demo && ' ID'}</dt><dd>{targetProject}</dd></div>
            <div><dt>{proposal.action === 'create' ? 'Verification environment' : 'Environment'}</dt><dd>{envName}{!demo && ` · key ending ${targetEnv.slice(-6)}`}</dd></div>
            <div><dt>Before</dt><dd>{before}{proposal.beforePercentage != null && ` · ${proposal.beforePercentage}% configured treatment`}</dd></div>
            <div><dt>Scope</dt><dd>{proposal.action === 'create' ? 'Project-wide, disabled by default' : 'Selected environment default'}</dd></div>
          </dl>
          <p className="rg-reason">{proposal.reason}</p>
          {pending.length > 1 && <p className="rg-note">{pending.length - 1} more proposals await review for this target.</p>}
          {confirm === proposal.id && <div className="rg-callout" data-tone="warn">Confirm {describe(proposal).toLowerCase()} for <strong>{proposal.name}</strong> in {envName}.</div>}
          <div className="rg-actions">
            {confirm === proposal.id ? <>
              <button ref={approvalButton} className="btn rg-primary" data-tone={proposal.action === 'disable' ? 'danger' : undefined} disabled={blocked} onClick={() => decide(proposal, true)}>
                {proposal.action === 'disable' ? 'Confirm & disable flag' : 'Confirm & apply change'}
              </button>
              <button className="btn rg-quiet" disabled={blocked} onClick={() => setConfirm(null)}>Cancel confirmation</button>
            </> : <>
              <button className="btn rg-primary" disabled={blocked} onClick={() => setConfirm(proposal.id)}>{proposal.action === 'disable' ? 'Review rollback approval' : proposal.action === 'rollout' ? 'Review rollout approval' : 'Review change approval'}</button>
              <button className="btn rg-quiet" disabled={blocked} onClick={() => decide(proposal, false)}>Reject proposal</button>
            </>}
          </div>
        </>}

        {scoped && !proposal && stage >= 3 && flag && <>
          {!recovering && approved?.proposal.action === 'disable' && approved.proposal.name === flag.name && <div className="rg-callout" data-tone="warn">The flag is currently enabled. Check Flagsmith before claiming recovery.</div>}
          {recovering && <div className="rg-callout" data-tone="warn"><strong>{demo ? 'Sandbox flag is off' : 'Management read-back · Flag is off'}</strong><p>{demo ? 'Recheck the synthetic assignments to verify recovery.' : 'SDK recovery is checked separately. Re-run the canary to measure whether identities still receive treatment.'}</p></div>}
          <ReleaseGuardCanary key={`${source}-${targetProject}-${targetEnv}-${flag.name}`} demo={demo} project={targetProject} environment={targetEnv}
            flag={flag} blocked={blocked} recovering={recovering} baseline={beforeRollback} evidence={evidence}
            onBusy={running => {lock.current = running; setBusy(running ? 'Running canary checks' : ''); setNotice(''); setError('');}}
            onEvidence={row => setReports(rows => [row, ...rows].slice(0, 20))} onRollback={prepareRollback}/>
          <details className="rg-details"><summary>{demo ? 'Preview a simulated identity' : 'Evaluate one SDK identity'}</summary>
            {demo ? <label>Simulated identity bucket · {bucket}<input type="range" min={0} max={99} value={bucket} onChange={event => setBucket(Number(event.target.value))}/><span>{previewTreatment(flag, bucket) ? 'Treatment · Express checkout' : 'Control · Standard checkout'}</span></label> :
              <>
                <label>Synthetic identity<input value={identity} disabled={blocked} onChange={event => {setIdentity(event.target.value); setEvaluation(null);}}/></label>
                <button className="btn rg-quiet" disabled={blocked || !identity.trim()} onClick={() => void run('Evaluating identity', async () => {
                  setEvaluation(null);
                  setEvaluation(await invoke<Evaluation>('release_guard_evaluate', {project:targetProject, environment:targetEnv, name:flag.name, identity}));
                })}>Evaluate identity</button>
                {evaluation?.name === flag.name && <p role="status">{evaluation.found ? (evaluation.treatment ? 'Treatment · Express checkout' : 'Control · Standard checkout') : 'Flag absent from SDK response. The identity falls back to control.'}</p>}
              </>}
          </details>
        </>}
        {scoped && !demo && planResult && <details className="rg-details" open={!draft && planResult.calls.length === 0 ? true : undefined}>
          <summary>Codex response and usage</summary><p className="rg-reason">{planResult.reply}</p>
          <p className="rg-note">{(planResult.elapsedMs/1000).toFixed(1)}s planning · {planResult.usage ?
            `${planResult.usage.inputTokens.toLocaleString()} input / ${planResult.usage.outputTokens.toLocaleString()} output tokens (${planResult.usage.cachedInputTokens.toLocaleString()} cached input)` : 'Token usage unavailable'}</p>
        </details>}
      </main>

      <aside className="rg-rail" aria-label="Release tools">
        <section className="rg-panel rg-audit">
          <h2>Release evidence</h2>
          {hasEvidence ? <>
            <dl className="rg-evidence-counts">
              <div><dt>Decisions</dt><dd>{history.length}</dd></div>
              <div><dt>Canary runs</dt><dd>{scopedReports.length}</dd></div>
            </dl>
            <button className={`btn ${recovering && evidence?.assessment === 'recovered' ? 'rg-primary' : 'rg-quiet'}`} disabled={blocked} onClick={copyProof}>Copy evidence pack</button>
            <details className="rg-details"><summary>View raw evidence</summary>
              <ol className="rg-events">{history.map(row => <li key={row.id}>
                <strong>{row.proposal.name} · {row.status}</strong><p>{describe(row.proposal)} · {row.message}</p>
              </li>)}</ol>
              {scopedReports.map(row => <details className="rg-details" key={`${row.flag}-${row.startedAt}`}>
                <summary>{row.flag} · {new Date(row.startedAt).toLocaleTimeString()}</summary>
                <pre>{JSON.stringify({assessment:row.assessment, summary:row.summary, faultInjected:row.faultInjected, rows:row.rows}, null, 2)}</pre>
              </details>)}
            </details>
          </> : <p className="rg-note">No decisions or canary runs yet.</p>}
        </section>

        {scoped && <details className="rg-panel rg-settings"><summary>Flags and settings <span className="rg-flag-count">{flags.length}</span></summary>
          <p>{flags.length ? 'Choose a flag to plan a change or inspect its canary.' : 'This environment has no readable flags.'}</p>
          {!demo && <button className="btn rg-quiet" disabled={blocked} onClick={() => void run('Refreshing flag state', async () => {
            await readFlags(); await syncLive(); setNotice('Flags refreshed. Run a fresh canary after an external flag change.');
          })}>Refresh flags</button>}
          <div className="rg-flags">
            {flags.map(row => <div className="rg-flag" key={row.name}>
              <strong><code>{row.name}</code></strong>
              <p>{row.enabled ? 'Enabled' : 'Disabled'}{row.variants?.[0]?.weight != null && ` · ${row.variants[0].weight}% configured treatment`}{!!((row.segmentOverrides ?? 0) + (row.identityOverrides ?? 0)) && ' · Overrides present'}</p>
              <div className="rg-actions">
                <button className="btn rg-quiet" disabled={blocked || !!proposal} onClick={() => openDraft({name:row.name, action:row.variants?.length ? 'rollout' : row.enabled ? 'disable' : 'enable', percentage:row.variants?.length ? 10 : null, reason:''}, 'Manual draft')}>Draft change</button>
                <button className="btn rg-quiet" disabled={blocked || !!proposal} onClick={() => {
                  resetStage(); setInspectFlag(row.name);
                }}>Check canary</button>
              </div>
            </div>)}
          </div>
          <div className="rg-actions">
            {!demo && !flags.some(row => row.name === 'checkout_v2') && <button className="btn rg-quiet" disabled={blocked || !!proposal} onClick={() => openDraft({name:'checkout_v2', action:'create', percentage:null, reason:'Create a disabled flag with control and treatment for the synthetic checkout demo.'}, 'Demo flag draft')}>Prepare demo flag</button>}
            <button className="btn rg-quiet" disabled={blocked || !!proposal} onClick={() => openDraft({name:'', action:'create', percentage:null, reason:'Create a disabled, rollout-ready feature flag.'}, 'Manual draft')}>New flag</button>
            {stage >= 3 && !proposal && <button className="btn rg-quiet" disabled={blocked} onClick={() => {resetStage(); setPlanning(true);}}>Plan another change</button>}
          </div>
        </details>}
      </aside>
    </div>
  </div></div>;
}

export default function ReleaseGuard({projects}: {projects: ProjectRecord[]}) {
  const [view, setView] = useState<'release' | 'lab'>('release');

  return <div className="rg-product">
    <div className="rg-product-header">
      <div className="rg-product-nav" role="group" aria-label="Flagsmith tools">
        <button type="button" aria-pressed={view === 'release'} onClick={() => setView('release')}><ShieldCheckIcon size={16} />Release Guard</button>
        <button type="button" aria-pressed={view === 'lab'} onClick={() => setView('lab')}><FlaskIcon size={16} />Flagsmith Lab</button>
      </div>
    </div>
    <div className="rg-product-view" hidden={view !== 'release'}>
      <ReleaseWorkflow projects={projects} />
    </div>
    <div className="rg-product-view" hidden={view !== 'lab'}>
      <FlagsmithLab projects={projects} />
    </div>
  </div>;
}
