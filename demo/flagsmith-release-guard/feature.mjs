// The actual application boundary: fail closed on missing, disabled or invalid flag.
export function isTreatment(flag){return flag?.enabled===true&&flag.feature_state_value==='treatment';}
export async function evaluate({key,flag='checkout_v2',identity='release-guard-demo-001',fetcher=fetch}){
 if(!key)return {source:'offline',found:false,treatment:false,detail:'No SDK key configured; stable experience.'};
 try{const url=new URL('https://edge.api.flagsmith.com/api/v1/identities/');url.searchParams.set('identifier',identity);const response=await fetcher(url,{headers:{'X-Environment-Key':key},redirect:'error',signal:AbortSignal.timeout(10000)});if(!response.ok)throw Error('SDK HTTP '+response.status);const result=await response.json();if(!Array.isArray(result.flags))throw Error('Invalid response');const state=result.flags.find(f=>f.feature?.name===flag);return {source:'live',found:!!state,treatment:isTreatment(state),detail:state?'Real Flagsmith identity evaluation':'Flag absent; stable experience'};}catch{return {source:'error',found:false,treatment:false,detail:'SDK evaluation failed; stable experience.'};}
}
