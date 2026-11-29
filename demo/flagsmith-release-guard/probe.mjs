import {evaluate} from './feature.mjs';
import {testCheckout,summarizeCanary} from './canary.mjs';
// Read-only SDK evidence. The environment key remains in process env, never report output.
const key=process.env.FLAGSMITH_ENVIRONMENT_KEY,flag=process.env.FLAGSMITH_FEATURE||'checkout_v2';
if(!key){console.error('Set the client-side FLAGSMITH_ENVIRONMENT_KEY. No live probe run.');process.exit(2);}
const count=Number(process.env.CANARY_COUNT||24),fault=process.argv.includes('--inject-fault');
if(![12,24,40].includes(count)||!/^[A-Za-z][A-Za-z0-9_-]{0,99}$/.test(flag)){console.error('Use CANARY_COUNT=12, 24 or 40 and a valid flag name.');process.exit(2);}
const start=performance.now(),rows=[];
for(let i=0;i<count;i+=4){rows.push(...await Promise.all(Array.from({length:Math.min(4,count-i)},async(_,j)=>{const identity=`release-guard-demo-${String(i+j+1).padStart(3,'0')}`,t=performance.now();const result=await evaluate({key,flag,identity});if(result.source!=='live'||!result.found)return {identity,branch:'error',checks:0,failures:[],ms:Math.round(performance.now()-t)};return {identity,branch:result.treatment?'treatment':'control',...testCheckout(result.treatment,fault),ms:Math.round(performance.now()-t)};})));}
const summary=summarizeCanary(rows);console.log(JSON.stringify({source:'live-sdk',flag,faultInjected:fault,elapsedMs:Math.round(performance.now()-start),summary,firstFailure:rows.find(r=>r.failures.length)||null,note:'Synthetic test identities; not customer telemetry. No management writes.'}));
if(summary.verdict==='rollback'||summary.verdict==='hold')process.exitCode=1;
