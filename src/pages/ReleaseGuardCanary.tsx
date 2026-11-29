import {useState} from 'react';
import {invoke} from '@tauri-apps/api/core';
import {summarizeCanary, testCheckout, type CanaryRow, type CanarySummary} from '../../demo/flagsmith-release-guard/canary.mjs';
import {canaryOutcome, previewTreatment, type Flag} from '../workspace/releaseGuard';

export interface CanaryEvidence {
  source:'live-sdk'|'sandbox';
  flag:string;
  project:string;
  environment:string;
  faultInjected:boolean;
  startedAt:number;
  elapsedMs:number;
  rows:CanaryRow[];
  summary:CanarySummary;
  assessment:ReturnType<typeof canaryOutcome>;
}

interface Props {
  demo:boolean;
  project:string;
  environment:string;
  flag:Flag;
  blocked:boolean;
  recovering:boolean;
  baseline?:CanaryEvidence;
  evidence?:CanaryEvidence;
  onBusy:(value:boolean)=>void;
  onEvidence:(e:CanaryEvidence)=>void;
  onRollback:(e:CanaryEvidence)=>void;
}

const results = {
  rollback: {title:'Rollback recommended', tone:'error', text:'Control passed and treatment failed the checkout contract. Prepare a separate disable proposal.'},
  hold: {title:'Hold release', tone:'warn', text:'Control failed or the sample lacked control coverage. Review the results before expanding exposure.'},
  incomplete: {title:'Evaluation incomplete', tone:'warn', text:'Some identities returned evaluation errors. Review the raw results and rerun the sample before drawing a conclusion.'},
  'no-exposure': {title:'No treatment observed', tone:'warn', text:'This sample covered only control. For a rollout, try more identities to get treatment coverage.'},
  review: {title:'Both cohorts passed', tone:'ok', text:'The sampled control and treatment identities passed the synthetic checkout checks. This is a limited release signal.'},
  propagation: {title:'Treatment still observed', tone:'warn', text:'The management flag is off, but this sample still received treatment. Rerun the same check before claiming recovery.'},
  recovered: {title:'Sample recovery verified', tone:'ok', text:'Every sampled identity returned control and passed checkout, with zero evaluation errors.'},
} as const;

export default function ReleaseGuardCanary({demo, project, environment, flag, blocked, recovering, baseline, evidence, onBusy, onEvidence, onRollback}:Props) {
  const [fault, setFault] = useState(true);
  const [count, setCount] = useState(24);
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState(0);
  const replay = recovering ? baseline ?? evidence : undefined;
  const size = replay?.rows.length ?? count;
  const injectFault = replay?.faultInjected ?? fault;
  const visible = running ? undefined : evidence;
  const result = visible ? canaryOutcome(visible.summary, recovering) : null;
  const outcome = result ? results[result] : null;

  async function probe() {
    if (running || blocked) return;
    setRunning(true);
    onBusy(true);
    setProgress(0);
    const startedAt = Date.now();
    const identities = replay?.rows.map(row => row.identity) ?? Array.from({length:size}, (_, index) => `release-guard-demo-${String(index+1).padStart(3,'0')}`);
    const rows:CanaryRow[] = [];
    try {
      for (let i = 0; i < identities.length; i += 4) {
        const batch = await Promise.all(identities.slice(i, i+4).map(async (identity, index):Promise<CanaryRow> => {
          const start = performance.now();
          try {
            let treatment: boolean;
            if (demo) {
              treatment = previewTreatment(flag, Math.floor((i+index)*100/size));
            } else {
              const assignment = await invoke<{treatment:boolean; found:boolean}>('release_guard_evaluate', {project, environment, name:flag.name, identity});
              if (!assignment.found && flag.enabled) throw Error('Enabled flag missing from SDK response.');
              treatment = assignment.treatment;
            }
            return {identity, branch:treatment?'treatment':'control', ms:Math.round(performance.now()-start), ...testCheckout(treatment, injectFault)};
          } catch {
            return {identity, branch:'error', checks:0, failures:[], ms:Math.round(performance.now()-start), error:'SDK evaluation failed or enabled flag missing'};
          }
        }));
        rows.push(...batch);
        setProgress(rows.length);
      }
      const summary = summarizeCanary(rows);
      onEvidence({source:demo?'sandbox':'live-sdk', flag:flag.name, project, environment, faultInjected:injectFault,
        startedAt, elapsedMs:Date.now()-startedAt, rows, summary, assessment:canaryOutcome(summary, recovering)});
    } finally {
      setRunning(false);
      onBusy(false);
    }
  }

  return <section className="rg-canary" aria-label="Canary checks">
    <p><code>{flag.name}</code> · {demo ? 'Simulated assignments' : 'Live SDK assignments'} · {size} synthetic identities</p>
    <p className="rg-note">{replay ? 'Replaying the same identities and fault setting.' : injectFault ? 'The demo injects a coupon error only in treatment.' : 'Fault injection is off.'} Four checkout assertions per identity.</p>
    {running && <div className="rg-progress" role="status"><progress max={size} value={progress}/><span>{progress} of {size} identities checked</span></div>}
    {visible && outcome && <div aria-live="polite">
      <div className="rg-callout" data-tone={outcome.tone}>
        <strong>{outcome.title}</strong><p>{outcome.text}{result === 'incomplete' && recovering ? ' Recovery remains unverified.' : ''}</p>
      </div>
      <dl className="rg-facts rg-cohorts">
        <div><dt>Control</dt><dd>{visible.summary.control}<small>{visible.summary.controlFailed} failed</small></dd></div>
        <div><dt>Treatment</dt><dd>{visible.summary.treatment}<small>{visible.summary.treatmentFailed} failed</small></dd></div>
        <div><dt>Evaluation errors</dt><dd>{visible.summary.errors}</dd></div>
      </dl>
      <p className="rg-note">{visible.summary.checks} assertions · {visible.summary.failedChecks} failed · {visible.elapsedMs} ms</p>
    </div>}
    <div className="rg-actions">
      {result === 'rollback' && visible && <button className="btn rg-primary" disabled={blocked} onClick={() => onRollback(visible)}>Prepare rollback approval</button>}
      <button className={`btn ${result === 'rollback' || result === 'recovered' ? 'rg-quiet' : 'rg-primary'}`} disabled={blocked || running} onClick={() => void probe()}>
        {recovering ? (evidence ? 'Recheck recovery' : 'Run recovery check') : evidence ? 'Rerun canary' : 'Run canary checks'}
      </button>
    </div>
    {!replay && <details className="rg-details"><summary>Canary settings</summary>
      <label>Sample size<select value={count} disabled={blocked} onChange={event => setCount(Number(event.target.value))}>
        <option value={12}>12 identities</option><option value={24}>24 identities</option><option value={40}>40 identities</option>
      </select></label>
      <label className="rg-checkbox"><input type="checkbox" checked={fault} disabled={blocked} onChange={event => setFault(event.target.checked)}/> Inject a treatment-only coupon error</label>
    </details>}
  </section>;
}
