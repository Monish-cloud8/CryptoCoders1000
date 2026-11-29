import {test} from 'node:test';import assert from 'node:assert/strict';import {applyDemo,initialFlags,previewTreatment} from './releaseGuard.ts';import {parseProductRoute,productRoutePath,restoredProductRoute} from './routing.ts';
test('release route round trips and restores',()=>{assert.deepEqual(parseProductRoute('/release'),{mode:'release'});assert.equal(productRoutePath({mode:'release'}),'/release');assert.deepEqual(restoredProductRoute('/','/release'),{mode:'release'});});
test('sandbox create, staged rollout, rollback',()=>{let flags=applyDemo(initialFlags,{name:'new_feature',action:'create',percentage:null,reason:'safe'});let f=flags.find(f=>f.name==='new_feature');assert.equal(f?.enabled,false);flags=applyDemo(flags,{name:'new_feature',action:'rollout',percentage:10,reason:'tested'});f=flags.find(f=>f.name==='new_feature');assert.equal(previewTreatment(f,9),true);assert.equal(previewTreatment(f,10),false);flags=applyDemo(flags,{name:'new_feature',action:'disable',percentage:null,reason:'rollback'});assert.equal(previewTreatment(flags.find(f=>f.name==='new_feature'),0),false);assert.equal(initialFlags.length,2);});
test('reject duplicate/invalid flag and invalid allocation',()=>{assert.throws(()=>applyDemo(initialFlags,{name:'checkout_v2',action:'create',percentage:null,reason:'x'}));assert.throws(()=>applyDemo(initialFlags,{name:'--yes',action:'create',percentage:null,reason:'x'}));assert.throws(()=>applyDemo(initialFlags,{name:'checkout_v2',action:'rollout',percentage:101,reason:'x'}));});

test('canary distinguishes rollout coverage, incomplete SDK checks, and recovery', async () => {
 const { canaryOutcome } = await import('./releaseGuard.ts');
 const { summarizeCanary, testCheckout } = await import('../../demo/flagsmith-release-guard/canary.mjs');
 const control = {identity:'control', branch:'control' as const, ms:0, ...testCheckout(false, true)};
 const treatment = {identity:'treatment', branch:'treatment' as const, ms:0, ...testCheckout(true, true)};
 const error = {identity:'error', branch:'error' as const, ms:0, checks:0, failures:[]};
 assert.equal(canaryOutcome(summarizeCanary([control, treatment]), false), 'rollback');
 assert.equal(canaryOutcome(summarizeCanary([control, treatment, error]), false), 'incomplete');
 assert.equal(canaryOutcome(summarizeCanary([control, error]), true), 'incomplete');
 assert.equal(canaryOutcome(summarizeCanary([control, treatment]), true), 'propagation');
 assert.equal(canaryOutcome(summarizeCanary([control]), false), 'no-exposure');
 assert.equal(canaryOutcome(summarizeCanary([control]), true), 'recovered');
 assert.equal(canaryOutcome(summarizeCanary([]), true), 'hold');
});
