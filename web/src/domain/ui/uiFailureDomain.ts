/** Safe diagnostic for a local browser console. Do not retain raw exception
 * text, request URLs, props, feature values or potentially sensitive stacks. */
export function safeUiFailure(error:unknown,componentStack:string|undefined|null){
 const message=error instanceof Error?error.message:'';
 const code=/maximum update depth|minified react error #185/i.test(message)?'react_maximum_update_depth':'ui_render_failure';
 const components=(componentStack??'').split('\n').flatMap(line=>{const m=line.match(/^\s*at\s+([A-Za-z_$][A-Za-z0-9_$]{0,80})(?:\s*\(|\s*$)/);return m?[m[1]]:[];}).slice(0,20);
 return {code,components};
}
