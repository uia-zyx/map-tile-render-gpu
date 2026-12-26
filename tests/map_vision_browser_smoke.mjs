import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';import {join} from 'node:path';import assert from 'node:assert/strict';
const base=process.argv[2],output=process.argv[3];
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(n=>spawnSync('which',[n],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
assert.ok(chrome,'Chromium required for native map vision browser test');
const profile=await mkdtemp(join(tmpdir(),'map-vision-'));const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--no-first-run','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});
let socket,diagnose;let stderr='';child.stderr.on('data',d=>stderr=(stderr+d.toString()).slice(-4000));
const pause=ms=>new Promise(r=>setTimeout(r,ms));
async function wait(f,label,n=200){for(let i=0;i<n;i++){try{const v=await f();if(v)return v;}catch{}await pause(150);}throw Error('timed out: '+label);}
try{
 const port=await wait(async()=>Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0]),'CDP');
 const page=(await (await fetch('http://127.0.0.1:'+port+'/json/list')).json()).find(p=>p.type==='page');socket=new WebSocket(page.webSocketDebuggerUrl);
 await new Promise((resolve,reject)=>{socket.addEventListener('open',resolve,{once:true});socket.addEventListener('error',reject,{once:true});});
 let seq=0;const pending=new Map();const exceptions=[];socket.addEventListener('message',e=>{const m=JSON.parse(e.data);if(m.method==='Runtime.exceptionThrown')exceptions.push(m.params.exceptionDetails.text);const p=pending.get(m.id);if(p){pending.delete(m.id);clearTimeout(p.timer);m.error?p.reject(Error(JSON.stringify(m.error))):p.resolve(m.result);}});
 function send(method,params={}){return new Promise((resolve,reject)=>{const id=++seq,timer=setTimeout(()=>{pending.delete(id);reject(Error('CDP timeout: '+method));},20000);pending.set(id,{resolve,reject,timer});socket.send(JSON.stringify({id,method,params}));});}
 async function evalJs(expression){const r=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});if(r.exceptionDetails)throw Error(r.exceptionDetails.text);return r.result.value;}
 const check=(expression,label,n)=>wait(()=>evalJs(expression),label,n);
 const click=s=>evalJs(`(()=>{const e=document.querySelector(${JSON.stringify(s)});if(!e)throw Error('missing');e.click();return true;})()`);
 const textButton=(name)=>`Array.from(document.querySelectorAll('.map-vision-panel button')).find(e=>e.textContent.includes(${JSON.stringify(name)}))`;
 const screenshot=async(name)=>{await mkdir(output,{recursive:true});const img=await send('Page.captureScreenshot',{format:'png'});await writeFile(join(output,name+'.png'),Buffer.from(img.data,'base64'));};
 diagnose=async()=>{console.error('Map vision state:',JSON.stringify(await evalJs('({zoom:document.querySelector("#zoomLabel")?.textContent,coords:document.querySelector("#coords")?.textContent,tiles:document.querySelector("#tileStatus")?.textContent,panel:document.querySelector(".map-vision-panel")?.innerText,requests:window.__visionRequests,images:Array.from(document.querySelectorAll(".map-vision-panel figure img")).map(i=>({width:i.naturalWidth,height:i.naturalHeight}))})')));await screenshot('map-vision-browser-failure');};
 await send('Page.enable');await send('Runtime.enable');await send('Emulation.setDeviceMetricsOverride',{width:1440,height:1000,deviceScaleFactor:1,mobile:false});
 await send('Page.navigate',{url:base+'/studio?project=vision-fixture&lang=en'});
 await check('document.querySelector(".project-ai-launch")?.disabled===false && !!document.querySelector(".map-main")','map ready');
 await check('document.querySelector("#zoomLabel")?.textContent==="z6" && document.querySelector("#coords")?.textContent.includes("55.70000") && document.querySelector("#coords")?.textContent.includes("37.60000")','actual fixture center and zoom');
 await evalJs(`(()=>{window.__visionRequests=[];const original=window.fetch;window.fetch=async (input,init)=>{const path=String(input);const isVision=path.includes('/ai/map-vision/');const body=isVision?JSON.parse(init?.body||'{}'):null;const entry=isVision?{kind:path.endsWith('/preview')?'preview':'analyze',body:{zoom:body.zoom,lon:body.lon,lat:body.lat,layerCount:body.layers?.length,consent:body.consent}}:null;if(entry)window.__visionRequests.push(entry);const response=await original(input,init);if(entry){entry.status=response.status;const parsed=await response.clone().json().catch(()=>({}));entry.frames=parsed.frames?.map(f=>({scope:f.scope,zoom:f.zoom,status:f.status,hasImage:!!f.data_url}));entry.sent=parsed.sent_scopes;entry.error=parsed.error;entry.done=true;}return response;};return true;})()`);
 await click('.project-ai-launch');
 await check('!!document.querySelector(".map-vision-panel summary")','actual map vision panel');await click('.map-vision-panel summary');
 await check(textButton('Prepare local map snapshots')+'?.disabled===false','saved map vision ready');await evalJs(textButton('Prepare local map snapshots')+'.click()');
 const wire=await check('window.__visionRequests.find(r=>r.kind==="preview"&&r.done)','actual browser preview API result',400);
 assert.equal(wire.status,200,JSON.stringify(wire));assert.equal(wire.body.zoom,6,JSON.stringify(wire));assert.ok(Math.abs(wire.body.lon-37.6)<1e-4&&Math.abs(wire.body.lat-55.7)<1e-4,JSON.stringify(wire));
 assert.deepEqual(wire.frames,[{scope:'current',zoom:6,status:'rendered',hasImage:true},{scope:'overview',zoom:5,status:'rendered',hasImage:true},{scope:'detail',zoom:7,status:'rendered',hasImage:true}],JSON.stringify(wire));
 await check('document.querySelectorAll(".map-vision-panel figure img").length===3 && Array.from(document.querySelectorAll(".map-vision-panel figure img")).every(i=>i.complete&&i.naturalWidth===512&&i.naturalHeight===512)','three actual native images decoded in browser',400);
 assert.equal(await evalJs(textButton('Compare zooms using AI')+'?.disabled'),true,'explicit consent required');
 await screenshot('map-vision-native-preview');await click('.map-vision-panel input[type=checkbox]');
 await check(textButton('Compare zooms using AI')+'?.disabled===false','consented action enabled');await evalJs(textButton('Compare zooms using AI')+'.click()');
 await check('document.querySelector(".map-vision-panel [aria-live=polite]")?.textContent.includes("Observed real supplied map images")','actual mock model response',300);
 assert.equal(await evalJs(textButton('Compare zooms using AI')+'?.disabled'),true,'token one-use');await screenshot('map-vision-native-result');
 assert.deepEqual(exceptions,[]);console.log('MAP VISION BROWSER PASS: three native previews, explicit consent, real mock response, one-use guard');
}catch(e){try{await diagnose?.();}catch{}console.error(stderr,e);throw e;}finally{socket?.close();child.kill();await pause(200);await rm(profile,{recursive:true,force:true});}
