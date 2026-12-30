// Actual built Studio and native renderer: pan into a speculatively rendered
// tile and prove the ordinary visible request receives the server's PNG HIT.
import assert from 'node:assert/strict';
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const base=process.argv[2]??'http://127.0.0.1:8080';
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(n=>spawnSync('which',[n],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
assert.ok(chrome,'Chromium required');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
async function wait(fn,label,n=200){
 let last;for(let i=0;i<n;i++){try{const ok=await fn();if(ok)return ok;}catch(e){last=e;}await sleep(100);}
 throw Error('Timeout '+label+(last?': '+last.message:''));
}
const profile=await mkdtemp(join(tmpdir(),'studio-prefetch-'));
const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});
let stderr='',socket,diagnostic;child.stderr.on('data',d=>{stderr=(stderr+d.toString()).slice(-4000);});
try{
 const port=await wait(async()=>Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0]),'CDP');
 const page=(await (await fetch('http://127.0.0.1:'+port+'/json/list')).json()).find(x=>x.type==='page');
 socket=new WebSocket(page.webSocketDebuggerUrl);
 await new Promise((resolve,reject)=>{socket.addEventListener('open',resolve,{once:true});socket.addEventListener('error',reject,{once:true});});
 let seq=0;const calls=new Map(),errors=[];
 socket.addEventListener('message',e=>{
  const m=JSON.parse(e.data);if(m.method==='Runtime.exceptionThrown')errors.push(m.params.exceptionDetails?.exception?.description??m.params.exceptionDetails?.text);
  const c=calls.get(m.id);if(c){calls.delete(m.id);clearTimeout(c.timer);m.error?c.reject(Error(JSON.stringify(m.error))):c.resolve(m.result);}
 });
 const send=(method,params={})=>new Promise((resolve,reject)=>{const id=++seq,timer=setTimeout(()=>reject(Error(method+' timeout')),20000);calls.set(id,{resolve,reject,timer});socket.send(JSON.stringify({id,method,params}));});
 const evaluate=async expression=>{const r=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});if(r.exceptionDetails)throw Error(r.exceptionDetails.exception?.description??r.exceptionDetails.text);return r.result.value;};
 await send('Page.enable');await send('Runtime.enable');
 await send('Emulation.setDeviceMetricsOverride',{width:1440,height:900,deviceScaleFactor:1,mobile:false});
 await send('Page.addScriptToEvaluateOnNewDocument',{source:`window.__tiles=[];window.__prefetchTrace=[];window.addEventListener('rms-prefetch-debug',e=>{window.__prefetchTrace.push({...e.detail,time:performance.now()});if(window.__prefetchTrace.length>500)window.__prefetchTrace.shift();});window.__holdNextSpec=false;const nativeFetch=window.fetch;window.fetch=async function(input,init){
  if(!String(input).includes('/composite/'))return nativeFetch.apply(this,arguments);
  const entry={url:String(input),body:init?.body??null,prefetch:new Headers(init?.headers).get('x-map-prefetch')==='1',start:performance.now()};
  window.__tiles.push(entry);if(entry.prefetch&&window.__holdNextSpec){window.__holdNextSpec=false;entry.held=true;init.signal?.addEventListener('abort',()=>entry.aborted=true,{once:true});}
  try{const r=await nativeFetch.apply(this,arguments);if(entry.held)await new Promise((resolve,reject)=>{
    const timer=setTimeout(resolve,3000);const abort=()=>{clearTimeout(timer);reject(new DOMException('Aborted','AbortError'));};
    if(init.signal?.aborted)abort();else init.signal?.addEventListener('abort',abort,{once:true});
  });entry.status=r.status;entry.cache=r.headers.get('x-map-cache');entry.partial=r.headers.get('x-map-partial');return r;}
  catch(e){entry.status='cancel';throw e;}finally{entry.end=performance.now();}
 };`});
 await send('Page.navigate',{url:base+'/studio?lang=en'});
 const events=()=>evaluate('window.__tiles');
 const idle=()=>evaluate('window.__tiles.length>0&&window.__tiles.every(x=>x.end!==undefined)&&!document.querySelector("#tileStatus .spinning")');
 await wait(idle,'initial visible tiles');await sleep(4000);await wait(idle,'initial idle prediction');
 let first=await events();assert.ok(first.some(x=>!x.prefetch&&x.status===200));
 assert.ok(first.filter(x=>x.prefetch).length<=5,'bounded initialization after visible completion');
 for(const spec of first.filter(x=>x.prefetch))assert.ok(!first.some(v=>!v.prefetch&&v.start<spec.start&&(v.end??Infinity)>spec.start),'cold visible requests always precede speculation');
 diagnostic=()=>evaluate('({coords:document.querySelector("#coords")?.innerText,zoom:document.querySelector("#zoomLabel")?.innerText,status:document.querySelector("#tileStatus")?.innerText,hold:window.__holdNextSpec,trace:window.__prefetchTrace.slice(-100),tiles:window.__tiles.slice(-50)})');
 const drag=async delta=>{
  const r=await evaluate(`(()=>{const r=document.querySelector("#map").getBoundingClientRect();return {x:r.x+r.width*${delta>0?".35":".65"},y:r.y+r.height*.5,width:r.width};})()`);
  assert.ok(r.width>420,'map canvas width');
  await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:r.x,y:r.y});
  await send('Input.dispatchMouseEvent',{type:'mousePressed',x:r.x,y:r.y,button:'left',buttons:1,clickCount:1});
  for(let i=1;i<=12;i++){await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:r.x+delta*i/12,y:r.y,button:'left',buttons:1});await sleep(35);}
  // Avoid kinetic motion so the next viewport is predictable.
  await sleep(220);await send('Input.dispatchMouseEvent',{type:'mouseReleased',x:r.x+delta,y:r.y,button:'left',buttons:0,clickCount:1});
 };
 const initialCount=first.length;
 await drag(-300);
 await wait(async()=>{const e=await events();return e.slice(initialCount).some(x=>x.prefetch&&x.status===200&&x.partial!=='true');},'first successful directional tile');
 await wait(idle,'settled prefetch batch');await sleep(3500);
 const after=await events(),batch=after.slice(initialCount).filter(x=>x.prefetch&&x.status===200);
 assert.ok(batch.length>=1&&batch.length<=5,'max five successful speculative tiles');
 for(const spec of batch){
  assert.ok(!after.some(v=>!v.prefetch&&v.start<spec.start&&(v.end??Infinity)>spec.start),'visible requests precede speculation');
 }
 const sameKey=(a,b)=>a.url===b.url&&a.body===b.body;
 const beforePan=after.length;
 await drag(-300);
 const hit=await wait(async()=>{
  const e=await events();return e.slice(beforePan).find(v=>!v.prefetch&&v.status===200&&v.cache==='HIT'&&batch.some(p=>sameKey(p,v)));
 },'ordinary visible PNG HIT from predicted tile');
 // Verify a predicted zoom increase enters normal visible rendering.
 const coord=v=>{const m=v.url.match(/\/composite\/(\d+)\/(\d+)\/(\d+)\.png/);return m?m.slice(1).map(Number):[];};
 const zoom=await evaluate('Number(document.querySelector("#zoomLabel").textContent.slice(1))');
 const panBatch=after.slice(initialCount).filter(x=>x.prefetch&&x.status===200);
 assert.ok(panBatch.some(v=>coord(v)[0]===zoom+1),'focal adjacent zoom predicted');
 assert.ok(panBatch.filter(v=>coord(v)[0]===zoom).length>=2,'multiple same-zoom direction predictions');
 await sleep(3500);await wait(idle,'second pan idle');
 const beforeZoom=await events();
 const focal=beforeZoom.slice(beforePan).filter(v=>v.prefetch&&v.status===200&&coord(v)[0]===zoom+1);
 assert.ok(focal.length,'focal tile for second viewport');
 await evaluate(`document.querySelector('button[aria-label="Zoom in"]').click()`);
 const zoomHit=await wait(async()=>{const e=await events();return e.slice(beforeZoom.length).find(v=>!v.prefetch&&v.status===200&&v.cache==='HIT'&&focal.some(p=>sameKey(p,v)));},'visible PNG HIT from predicted zoom');
 await sleep(3500);await wait(idle,'zoom settled');
 // Hold the response of one real speculative HTTP request to guarantee
 // that a new real pan interrupts an unsettled browser fetch. Ordinary
 // visible responses are never artificially delayed by this test hook.
 // The scheduler intentionally remembers successful visible/speculative keys for
 // ten seconds. Revisiting the previous zoom/pan can otherwise require zero
 // speculative requests: wait out that real expiry before testing cancellation.
 await sleep(10500);await wait(idle,'recent-key expiry idle');
 await evaluate('window.__holdNextSpec=true');const beforeCancel=(await events()).length;
 console.log('PREFETCH BEFORE HOLD',JSON.stringify(await diagnostic()));await drag(300);console.log('PREFETCH AFTER HOLD DRAG',JSON.stringify(await diagnostic()));const held=await wait(async()=>{const e=await events();return e.slice(beforeCancel).find(v=>v.held&&v.end===undefined);},'unsettled speculative request');
 await drag(-300);
 await wait(async()=>{const e=await events();return e.find(v=>v.held&&v.start===held.start&&v.aborted&&v.status==='cancel');},'visible pan aborts speculation');
 await sleep(3500);await wait(idle,'canceled pan settled');
 const all=await events();for(const spec of all.filter(v=>v.prefetch))assert.ok(!all.some(v=>v.prefetch&&v!==spec&&v.start<spec.start&&(v.end??Infinity)>spec.start),'single speculative fetch');
 assert.equal(errors.length,0,errors.join('\n'));
 console.log('PREDICTIVE ZOOM HIT',zoomHit.url,'visible ms',(zoomHit.end-zoomHit.start).toFixed(2));
 const predicted=batch.find(p=>sameKey(p,hit));
 console.log('DIRECTIONAL BROWSER PASS: initial visible',first.filter(x=>!x.prefetch).length,'speculative',batch.length,'visible cache HIT',hit.url,'prefill ms',(predicted.end-predicted.start).toFixed(2),'visible ms',(hit.end-hit.start).toFixed(2));
}catch(e){if(diagnostic)try{console.error('PREFETCH ACTUAL DIAGNOSTIC',JSON.stringify(await diagnostic()));}catch{}console.error(stderr,e);throw e;}finally{socket?.close();child.kill();await sleep(150);await rm(profile,{recursive:true,force:true}).catch(()=>{});}
