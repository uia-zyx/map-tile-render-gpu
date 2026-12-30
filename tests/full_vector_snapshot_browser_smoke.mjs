// Actual Chrome CDP against the native PostGIS snapshot fixture. No HTTP mocks.
import assert from 'node:assert/strict';
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm,access} from 'node:fs/promises';
import {tmpdir} from 'node:os';import {join} from 'node:path';
const [base,output,coord,revision]=process.argv.slice(2);assert.ok(base&&output&&coord&&revision);
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium'].map(n=>spawnSync('which',[n],{encoding:'utf8'}).stdout.trim()).find(Boolean);assert.ok(chrome,'Chrome required');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
async function wait(fn,label,ms=120000){let last;const end=Date.now()+ms;while(Date.now()<end){try{if(await fn())return;}catch(e){last=e;}await sleep(150);}throw Error(`Timed out: ${label}; ${last?.message??''}`)}
const profile=await mkdtemp(join(tmpdir(),'snapshot-cdp-'));await mkdir(output,{recursive:true});
const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});let socket,stderr='';child.stderr.on('data',d=>{stderr=(stderr+d.toString()).slice(-4000)});
try{
 let port;await wait(async()=>{port=Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0]);return port;},'CDP port',15000);
 const pages=await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();socket=new WebSocket(pages.find(p=>p.type==='page').webSocketDebuggerUrl);await new Promise((ok,no)=>{socket.addEventListener('open',ok,{once:true});socket.addEventListener('error',no,{once:true});});
 let seq=0;const pending=new Map(),exceptions=[];
 const send=(method,params={})=>new Promise((resolve,reject)=>{const id=++seq,timer=setTimeout(()=>{pending.delete(id);reject(Error('CDP timeout '+method+' '+JSON.stringify(params).slice(0,200)))},20000);pending.set(id,{resolve,reject,timer});socket.send(JSON.stringify({id,method,params}));});
 socket.addEventListener('message',e=>{const m=JSON.parse(e.data);if(m.method==='Runtime.exceptionThrown')exceptions.push(m.params.exceptionDetails?.exception?.description??m.params.exceptionDetails?.text);if(m.method==='Page.javascriptDialogOpening'){exceptions.push('Unexpected dialog '+m.params.message);void send('Page.handleJavaScriptDialog',{accept:false});}const p=pending.get(m.id);if(p){clearTimeout(p.timer);pending.delete(m.id);m.error?p.reject(Error(JSON.stringify(m.error))):p.resolve(m.result)}});
 const evaluate=async expression=>{const r=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});if(r.exceptionDetails)throw Error(r.exceptionDetails.exception?.description??r.exceptionDetails.text);return r.result?.value;};
 const until=(expression,label,ms)=>wait(()=>evaluate(expression),label,ms);
 const click=selector=>evaluate(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});if(!e||e.disabled)throw Error('missing/disabled '+${JSON.stringify(selector)});e.click();return true;})()`);
 const button=needle=>evaluate(`(()=>{const e=Array.from(document.querySelectorAll('.offline-vector-snapshot button')).find(e=>e.textContent.includes(${JSON.stringify(needle)}));if(!e||e.disabled)throw Error('missing/disabled '+${JSON.stringify(needle)});e.click();return true;})()`);
 const enabled=needle=>`Array.from(document.querySelectorAll('.offline-vector-snapshot button')).some(e=>e.textContent.includes(${JSON.stringify(needle)})&&!e.disabled)`;
 const viewport=(width,height,deviceScaleFactor=1)=>send('Emulation.setDeviceMetricsOverride',{width,height,deviceScaleFactor,mobile:width<600});
 const shot=async n=>{await sleep(180);const r=await send('Page.captureScreenshot',{format:'png'});await writeFile(join(output,n+'.png'),Buffer.from(r.data,'base64'));};
 await send('Page.enable');await send('Runtime.enable');await send('Page.addScriptToEvaluateOnNewDocument',{source:`window.__snapshotPosts=[];const nativeFetch=window.fetch;window.fetch=async function(input,init){const result=await nativeFetch.call(this,input,init);const url=String(input);if(url.includes('/vector-snapshot')&&init?.method==='POST'){let payload=null;try{payload=JSON.parse(init.body)}catch{}window.__snapshotPosts.push({url,payload,status:result.status})}return result}`});
 await viewport(1440,900);await send('Page.navigate',{url:base+'/studio?project=live&workspace=data&lang=ru'});
 await until(enabled('Проверить и оценить'),'snapshot selector ready');assert.equal(await evaluate('window.__snapshotPosts.length'),0,'no automatic archive operations');
 assert.equal(await evaluate("document.querySelectorAll('.offline-vector-snapshot').length"),1,'exactly one offline snapshot panel');
 assert.equal(await evaluate("document.querySelectorAll('.offline-vector-snapshot input[type=number]').length"),1,'only the archive budget, not the MBTiles coordinate inputs');
 await evaluate('document.querySelector(".offline-vector-snapshot").scrollIntoView({block:"start"});true');await click('.snapshot-layer-selection summary');
 assert.equal(await evaluate('document.querySelectorAll("[data-snapshot-layer]").length'),4);await button('Проверить и оценить');await until('document.querySelector(".offline-vector-snapshot [role=alert]")?.textContent.includes("Требуется 2D-геометрия")','plan explicitly rejects 3D source');assert.equal(await evaluate(enabled('Создать кэш всей доступной территории')),false);await shot('snapshot-unsupported-desktop');await click('[data-snapshot-layer="three-d"]');
 assert.deepEqual(await evaluate('Array.from(document.querySelectorAll("[data-snapshot-layer]:checked")).map(e=>e.dataset.snapshotLayer).sort()'),['areas','lines','places']);
 assert.equal(await evaluate("document.querySelector('.offline-vector-snapshot input[type=number]').value"),'8','default archive budget');
 await evaluate(`(()=>{const e=document.querySelector('.offline-vector-snapshot input[type=number]');e.focus();e.select();return true;})()`);
 await send('Input.insertText',{text:'1'});
 await until("document.querySelector('.offline-vector-snapshot input[type=number]')?.value==='1'",'actual archive budget input changes');
 await send('Input.dispatchKeyEvent',{type:'keyDown',key:'Tab',code:'Tab',windowsVirtualKeyCode:9});await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Tab',code:'Tab',windowsVirtualKeyCode:9});
 assert.equal(await evaluate("document.querySelector('.offline-vector-snapshot input[type=number]').value"),'1','visible budget after blur');
 await button('Проверить и оценить');await until(enabled('Создать кэш всей доступной территории'),'actual native plan completes');await shot('snapshot-plan-desktop');
 let posted=await evaluate('window.__snapshotPosts');assert.equal(posted.length,2);assert.equal(posted[0].status,200);assert.equal(posted[1].status,200);assert.equal(posted[1].payload.revision,revision);assert.equal(posted[1].payload.max_bytes,1024**3);assert.deepEqual(posted[1].payload.layer_ids.sort(),['areas','lines','places']);
 // The fixture holds a real DB relation lock after the estimate so the first
 // capture remains running. Cancellation is a native POST, not mocked timing.
 await writeFile(join(coord,'plan-ready'),'');await wait(async()=>{await access(join(coord,'lock-ready'));return true;},'real PostgreSQL lock ready',20000);
 await button('Создать кэш всей доступной территории');await until(enabled('Отменить'),'native job running, cancel available');await shot('snapshot-running-desktop');await button('Отменить');await until('window.__snapshotPosts.some(p=>p.url.endsWith("/cancel")&&p.status===200)','native cancellation accepted');await writeFile(join(coord,'cancel-requested'),'');await until('document.querySelector(".offline-vector-snapshot [role=status]")?.textContent.includes("Отменено")','native cancellation terminal');await shot('snapshot-cancelled-desktop');
 await button('Проверить и оценить');await until(enabled('Создать кэш всей доступной территории'),'second actual plan');await button('Создать кэш всей доступной территории');await until('document.querySelector(".offline-vector-snapshot [role=status] code")?.textContent.endsWith("/config.json")','native snapshot complete');
 assert.ok(await evaluate('document.querySelector(".offline-vector-snapshot [role=status]").textContent.includes("Готово")'));await shot('snapshot-ready-desktop');
 posted=await evaluate('window.__snapshotPosts');assert.equal(posted.length,6);assert.ok(posted.every(p=>p.status===200));const starts=posted.filter(p=>p.url.endsWith('/vector-snapshot'));assert.equal(starts.length,2);for(const start of starts){assert.equal(start.payload.max_bytes,1024**3);assert.equal(start.payload.revision,revision);assert.deepEqual(start.payload.layer_ids.sort(),['areas','lines','places']);}
 await viewport(390,844,2);await send('Page.navigate',{url:base+'/studio?project=live&workspace=data&lang=en'});await until('document.querySelector(".offline-vector-snapshot [role=status] code")?.textContent.endsWith("/config.json")','native completed status survives mobile reload');await evaluate('document.querySelector(".offline-vector-snapshot").scrollIntoView({block:"start"});true');assert.ok(await evaluate('document.documentElement.scrollWidth<=innerWidth+1 && document.querySelector(".offline-vector-snapshot").scrollWidth<=document.querySelector(".offline-vector-snapshot").clientWidth+1'));assert.ok(await evaluate('window.__snapshotPosts.length===0'));await shot('snapshot-ready-mobile');assert.deepEqual(exceptions,[]);
 console.log('ACTUAL OFFLINE DATA BROWSER PASS: saved project layer select, native estimate/start/cancel and complete, no automatic POST, mobile DPR2, completed status reload');
}catch(e){console.error(stderr,e);throw e;}finally{socket?.close();child.kill();await sleep(200);await rm(profile,{recursive:true,force:true});}
