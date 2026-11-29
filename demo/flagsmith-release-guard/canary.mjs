// Real executable checkout contract, applied to deterministic synthetic orders.
// Only SDK assignment is live; the fault is deliberately injected for the demo.
const fixtures = Object.freeze([
 {name:'ordinary order',subtotal:2500,discount:0,shipping:499,expected:2999},
 {name:'coupon order',subtotal:5000,discount:1000,shipping:0,expected:4000},
 {name:'small order',subtotal:199,discount:50,shipping:100,expected:249},
 {name:'free shipping',subtotal:10000,discount:0,shipping:0,expected:10000},
]);
export function checkout(fixture,treatment,injectFault){
 const {subtotal,discount,shipping}=fixture;
 // Regression: the new path accidentally applies a coupon twice.
 return subtotal-discount+shipping-(treatment&&injectFault?discount:0);
}
export function testCheckout(treatment,injectFault){
 const failures=fixtures.flatMap(f=>{const actual=checkout(f,treatment,injectFault);return actual===f.expected?[]:[{fixture:f.name,expected:f.expected,actual}];});
 return {checks:fixtures.length,failures};
}
export function summarizeCanary(rows){
 const good=rows.filter(r=>r.branch==='control'||r.branch==='treatment');
 const control=good.filter(r=>r.branch==='control'),treatment=good.filter(r=>r.branch==='treatment');
 const errors=rows.filter(r=>r.branch==='error').length;
 const failed=group=>group.filter(r=>r.failures.length>0).length;
 const controlFailed=failed(control),treatmentFailed=failed(treatment);
 const verdict=treatmentFailed>0&&control.length>0&&controlFailed===0?'rollback':errors>0||controlFailed>0?'hold':treatment.length===0?'no-exposure':control.length===0?'hold':'review';
 return {total:rows.length,control:control.length,treatment:treatment.length,errors,controlFailed,treatmentFailed,checks:good.reduce((a,r)=>a+r.checks,0),failedChecks:good.reduce((a,r)=>a+r.failures.length,0),verdict};
}
