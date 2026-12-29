// Real Chrome/React settings and native scoped cache API, no mock responses.
import assert from 'node:assert/strict';
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const [base,output,action]=process.argv.slice(2);assert.ok(base&&output&&action);
const project='/api/projects/ci-performance';
const endpoint=base+project+'/cache/mode';
const mode=async()=>{const r=await fetch(endpoint);assert.ok(r.ok,r.status);return r.json()};
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium'].map(n=>spawnSync('which',[n],{encoding:'utf8'}).stdout.trim()).find(Boolean);assert.ok(chrome,'Chrome required');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
async function wait(fn,label,ms=60000){let last;const end=Date.now()+ms;while(Date.now()<end){try{const v=await fn();if(v)return v}catch(e){last=e}await sleep(150)}throw Error('Timed out: '+label+' '+(last?.message??''));}
const profile=await mkdtemp(join(tmpdir(),'packed-settings-cdp-'));await mkdir(output,{recursive:true});
const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});let socket,stderr='';child.stderr.on('data',d=>{stderr=(stderr+d.toString()).slice(-4000)});
try{
 const port=await wait(async()=>Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0]),'CDP port');
 const pages=await (await fetch('http://127.0.0.1:'+port+'/json/list')).json();socket=new WebSocket(pages.find(p=>p.type==='page').webSocketDebuggerUrl);await new Promise((ok,no)=>{socket.addEventListener('open',ok,{once:true});socket.addEventListener('error',no,{once:true})});
 let seq=0;const pending=new Map(),exceptions=[];
 const send=(method,params={})=>new Promise((resolve,reject)=>{const id=++seq,timer=setTimeout(()=>{pending.delete(id);reject(Error('CDP timeout '+method))},20000);pending.set(id,{resolve,reject,timer});socket.send(JSON.stringify({id,method,params}))});
 socket.addEventListener('message',e=>{const m=JSON.parse(e.data);if(m.method==='Runtime.exceptionThrown')exceptions.push(m.params.exceptionDetails?.exception?.description??m.params.exceptionDetails?.text);if(m.method==='Page.javascriptDialogOpening'){exceptions.push('Unexpected dialog '+m.params.message);void send('Page.handleJavaScriptDialog',{accept:false});}const p=pending.get(m.id);if(p){clearTimeout(p.timer);pending.delete(m.id);m.error?p.reject(Error(JSON.stringify(m.error))):p.resolve(m.result)}});
 const ev=async expression=>{const r=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});if(r.exceptionDetails)throw Error(r.exceptionDetails.exception?.description??r.exceptionDetails.text);return r.result?.value;};
 const until=(expression,label)=>wait(()=>ev(expression),label);
 const selector='[data-testid="cache-mode-settings"] select';
 const select='document.querySelector('+JSON.stringify(selector)+')';
 await send('Page.enable');await send('Runtime.enable');
 await send('Page.addScriptToEvaluateOnNewDocument',{source:`window.__modePosts=[];const realFetch=window.fetch;window.fetch=async function(input,init){const result=await realFetch.call(this,input,init);if(String(input).endsWith('/cache/mode')&&init?.method==='POST')window.__modePosts.push({body:JSON.parse(init.body),status:result.status});return result}`});
 await send('Emulation.setDeviceMetricsOverride',{width:1440,height:900,deviceScaleFactor:1,mobile:false});
 await send('Page.navigate',{url:base+'/studio?project=ci-performance&workspace=settings&lang=ru'});
 await until(select+'&&!'+select+'.disabled','project settings select available');
 const before=await mode();assert.equal(await ev(select+'.value'),before.requested);assert.equal(await ev('window.__modePosts.length'),0);
 assert.equal(await ev(select+'.querySelector("option[value=compact]").disabled'),!before.available);
 if(action==='disabled'){
    assert.equal(before.available,false);assert.equal(before.managed,true);assert.equal(before.effective,'standard');
    const deny=await fetch(endpoint,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({mode:'compact'})});assert.equal(deny.status,409);
 }else if(action==='verify-standard'){
    assert.ok(before.available);assert.equal(before.requested,'standard');assert.equal(before.effective,'standard');
 }else{
    assert.ok(before.available);assert.notEqual(before.requested,action);
    await ev(`(()=>{const e=${select};e.value=${JSON.stringify(action)};e.dispatchEvent(new Event('change',{bubbles:true}));return true;})()`);
    await until(`window.__modePosts.length===1&&window.__modePosts[0].status===200&&${select}.value===${JSON.stringify(action)}&&!${select}.disabled`,'actual mode POST and controlled value');
    const after=await mode();assert.equal(after.requested,action);assert.equal(after.effective,action);
    assert.deepEqual(await ev('window.__modePosts'),[{body:{mode:action},status:200}]);
 }
 await ev('document.querySelector("[data-testid=cache-mode-settings]").scrollIntoView({block:"start"});true');
 await sleep(250);const img=await send('Page.captureScreenshot',{format:'png'});await writeFile(join(output,'cache-'+action+'-desktop.png'),Buffer.from(img.data,'base64'));
 await send('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true});await sleep(200);
 assert.equal(await ev('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1'),true);
 await ev('document.querySelector("[data-testid=cache-mode-settings]").scrollIntoView({block:"start"});true');const mobile=await send('Page.captureScreenshot',{format:'png'});await writeFile(join(output,'cache-'+action+'-mobile.png'),Buffer.from(mobile.data,'base64'));
 assert.deepEqual(exceptions,[]);console.log('CACHE_MODE_BROWSER_PASS',action,JSON.stringify(await mode()));
}finally{socket?.close();if(child.exitCode===null){child.kill();await new Promise(r=>child.once('exit',r));}await rm(profile,{recursive:true,force:true,maxRetries:12,retryDelay:200});}
