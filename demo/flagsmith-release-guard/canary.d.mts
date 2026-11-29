export type Failure={fixture:string;expected:number;actual:number};
export type CanaryRow={identity:string;branch:'control'|'treatment'|'error';checks:number;failures:Failure[];ms:number;error?:string};
export type CanarySummary={total:number;control:number;treatment:number;errors:number;controlFailed:number;treatmentFailed:number;checks:number;failedChecks:number;verdict:'rollback'|'hold'|'no-exposure'|'review'};
export function checkout(fixture:{subtotal:number;discount:number;shipping:number},treatment:boolean,injectFault:boolean):number;
export function testCheckout(treatment:boolean,injectFault:boolean):{checks:number;failures:Failure[]};
export function summarizeCanary(rows:CanaryRow[]):CanarySummary;
