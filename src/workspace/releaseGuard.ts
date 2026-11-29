export type Action = 'create' | 'enable' | 'disable' | 'rollout';
export interface Flag {name:string; enabled:boolean; value:unknown; variants?: {id:number; value:unknown; weight:number}[]; segmentOverrides?:number; identityOverrides?:number}
export interface Draft {name:string; action:Action; percentage:number|null; reason:string}
export interface Proposal extends Draft {id:string; project:string; environment:string; before:boolean|null; beforePercentage?:number|null; createdAt:number}
export interface Outcome {id:string; proposal:Proposal; status:string; message:string; resolvedAt:number}
export const initialFlags:Flag[]=[{name:'checkout_v2',enabled:false,value:'control',variants:[{id:1,value:'treatment',weight:0}]},{name:'smart_search',enabled:true,value:'control',variants:[{id:2,value:'treatment',weight:25}]}];
export function applyDemo(flags:Flag[], draft:Draft):Flag[] {
 const current=flags.find(f=>f.name===draft.name);
 if (!/^[A-Za-z][A-Za-z0-9_-]{0,99}$/.test(draft.name)||!draft.reason.trim()) throw Error('Enter a valid flag name and reason.');
 if(draft.action==='create'){if(current)throw Error('Flag already exists.');return [...flags,{name:draft.name,enabled:false,value:'control',variants:[{id:flags.length+1,value:'treatment',weight:0}]}];}
 if(!current)throw Error('Flag not found.');
 if(draft.action==='rollout'&&(!Number.isInteger(draft.percentage)||draft.percentage!<0||draft.percentage!>100||current.variants?.length!==1))throw Error('Choose a valid treatment percentage for a multivariate flag.');
 return flags.map(f=>f.name!==draft.name?f:{...f,enabled:draft.action!=='disable',variants:draft.action==='rollout'?f.variants?.map(v=>({...v,weight:draft.percentage!})):f.variants});
}
export function previewTreatment(flag:Flag|undefined,bucket:number):boolean {return !!flag?.enabled && bucket<(flag.variants?.[0]?.weight??100);}
export function describe(d:Draft):string {return d.action==='create'?'Create disabled, project-wide':d.action==='rollout'?`Enable · ${d.percentage}% treatment`:d.action==='disable'?'Disable / rollback':'Enable environment default';}

export function canaryOutcome(summary: import('../../demo/flagsmith-release-guard/canary.mjs').CanarySummary, recovering: boolean) {
 if (summary.errors > 0) return 'incomplete';
 if (recovering && summary.treatment > 0) return 'propagation';
 if (summary.controlFailed > 0 || summary.control === 0) return 'hold';
 if (recovering && summary.control === summary.total) return 'recovered';
 return summary.verdict;
}
