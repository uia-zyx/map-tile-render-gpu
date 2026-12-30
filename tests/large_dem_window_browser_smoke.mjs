// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm,readdir} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3];
const config=JSON.parse(await readFile(process.argv[4],'utf8'));
assert.ok(output,'screenshot/download directory required');
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome)throw Error('Chromium/Chrome required for native DEM window browser proof');
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function waitFor(fn,label,attempts=180){
 let last;
 for(let i=0;i<attempts;i++){
  try{const result=await fn();if(result)return result;}catch(error){last=error;}
  await delay(150);
 }
 throw Error('Timed out: '+label+(last?' ('+last.message+')':''));
}

const profile=await mkdtemp(join(tmpdir(),'dem-window-chrome-'));
const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader','--no-first-run','--no-default-browser-check','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});
let stderr='';
child.stderr.on('data',data=>{stderr=(stderr+data.toString()).slice(-8000);});
let socket;
try{
 const port=await waitFor(async()=>{
  if(child.exitCode!==null)throw Error('Chromium exited '+child.exitCode);
  return Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0]);
 },'Chromium CDP port');
 const pages=await (await fetch('http://127.0.0.1:'+port+'/json/list')).json();
 const page=pages.find(item=>item.type==='page');
 assert.ok(page?.webSocketDebuggerUrl,'Chromium page target');
 socket=new WebSocket(page.webSocketDebuggerUrl);
 await new Promise((resolve,reject)=>{socket.addEventListener('open',resolve,{once:true});socket.addEventListener('error',reject,{once:true});});
 let seq=0;const pending=new Map(),exceptions=[],posts=[],responses=[];
 socket.addEventListener('message',event=>{
  const message=JSON.parse(event.data);
  if(message.method==='Network.requestWillBeSent'&&message.params?.request?.url.endsWith('/terrain/derive')){posts.push(JSON.parse(message.params.request.postData||'{}'));}
  if(message.method==='Network.responseReceived'&&message.params?.response?.url.endsWith('/terrain/derive'))responses.push(message.params.response.status);
  if(message.method==='Runtime.exceptionThrown')exceptions.push(message.params?.exceptionDetails?.exception?.description??message.params?.exceptionDetails?.text??'unknown exception');
  const promise=pending.get(message.id);
  if(promise){pending.delete(message.id);clearTimeout(promise.timer);message.error?promise.reject(Error(JSON.stringify(message.error))):promise.resolve(message.result);}
 });
 function send(method,params={}){
  return new Promise((resolve,reject)=>{
   const id=++seq,timer=setTimeout(()=>{pending.delete(id);reject(Error('CDP timeout: '+method));},20000);
   pending.set(id,{resolve,reject,timer});socket.send(JSON.stringify({id,method,params}));
  });
 }
 async function evaluate(expression){
  const result=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});
  if(result.exceptionDetails)throw Error(result.exceptionDetails.exception?.description??result.exceptionDetails.text);
  return result.result?.value;
 }
 const until=(expression,label)=>waitFor(()=>evaluate(expression),label);
 const click=selector=>evaluate('(()=>{const el=document.querySelector('+JSON.stringify(selector)+');if(!el)throw Error("missing "+'+JSON.stringify(selector)+');el.click();return true;})()');
 const clickText=(selector,needle)=>evaluate('(()=>{const el=Array.from(document.querySelectorAll('+JSON.stringify(selector)+')).find(node=>node.textContent.includes('+JSON.stringify(needle)+'));if(!el)throw Error("missing text "+'+JSON.stringify(needle)+');el.click();return true;})()');
 function enter(selector,value){
  return evaluate('(()=>{const el=document.querySelector('+JSON.stringify(selector)+');if(!el)throw Error("missing search");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(el,'+JSON.stringify(value)+');el.dispatchEvent(new Event("input",{bubbles:true}));return true;})()');
 }
 async function viewport(width,height,deviceScaleFactor=1){
  await send('Emulation.setDeviceMetricsOverride',{width,height,deviceScaleFactor,mobile:width<600});
 }
 async function navigate(path){
  const url=base.replace(/\/$/,'')+path;await send('Page.navigate',{url});
  await until('location.href==='+JSON.stringify(url)+' && document.readyState==="complete"','navigation '+path);
 }
 async function screenshot(name){
  if(!output)return;
  await mkdir(output,{recursive:true});await delay(200);
  const image=await send('Page.captureScreenshot',{format:'png'});
  await writeFile(join(output,name+'.png'),Buffer.from(image.data,'base64'));
 }

 const select=(id,value)=>evaluate('(()=>{const el=document.querySelector('+JSON.stringify(id)+');if(!el)throw Error("missing "+'+JSON.stringify(id)+');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,"value").set.call(el,'+JSON.stringify(value)+');el.dispatchEvent(new Event("change",{bubbles:true}));return true;})()');
 const openTerrain=()=>click('button[aria-label="Рельеф карты"]');
 await send('Page.enable');await send('Runtime.enable');await send('Network.enable');
 await mkdir(output,{recursive:true});
 await send('Browser.setDownloadBehavior',{behavior:'allow',downloadPath:output,eventsEnabled:true});
 await send('Page.addScriptToEvaluateOnNewDocument',{source:"try{if(!localStorage.getItem('map-tile-gpu.language'))localStorage.setItem('map-tile-gpu.language','ru')}catch{}"});
 await viewport(1440,900);
 await navigate('/studio');
 await until('!!document.querySelector("button[aria-label=\\"Рельеф карты\\"]")','terrain map tool');
 await openTerrain();
 await until('!!document.querySelector("#terrain-source option[value=large]")','actual COG source');
 await select('#terrain-source','large');
 await until('document.querySelector("#terrain-window")?.checked===true','large source capability');
 await select('#terrain-tool','subset');
 await until('document.querySelector("#terrain-tool")?.value==="subset"','numeric subset tool');
 assert.equal(await evaluate('Array.from(document.querySelectorAll("dialog button")).find(b=>b.textContent.includes("Рассчитать и скачать")).disabled'),true);
 // The unified PNG map is now WebGL; use the same headless software GL
 // configuration as the real MapLibre browser gate. A programmatic click
 // on a disabled button is a silent no-op, so wait for the real camera.
 try{
  await until(`document.querySelectorAll('#map canvas.maplibregl-canvas').length===1 && Array.from(document.querySelectorAll('dialog button')).some(b=>b.textContent.includes('Текущая область карты')&&!b.disabled)`,'configured MapLibre camera and enabled map AOI action');
  await clickText('dialog button','Текущая область карты');
  await until(`(()=>{const f=Array.from(document.querySelectorAll('[id^=terrain-bound-]'));return f.length===4&&f.every(e=>e.value.trim()!==''&&Number.isFinite(Number(e.value)));})()`,'map AOI populated');
 }catch(error){
  console.error('Map AOI browser state',await evaluate(`({canvas:document.querySelectorAll('canvas.maplibregl-canvas').length,buttons:Array.from(document.querySelectorAll('dialog button')).map(b=>({text:b.textContent,disabled:b.disabled})),fields:Array.from(document.querySelectorAll('[id^=terrain-bound-]')).map(e=>e.value),alerts:Array.from(document.querySelectorAll('[role=alert]')).map(e=>e.textContent)})`));
  await screenshot('large-dem-map-aoi-failure').catch(()=>{});throw error;
 }
 const mapped=await evaluate('Array.from(document.querySelectorAll("[id^=terrain-bound-]")).map(e=>Number(e.value))');
 assert.ok(mapped[0]<mapped[2]&&mapped[1]<mapped[3]);
 for(let i=0;i<4;i++)await enter('#terrain-bound-'+i,String(config.high[i]));
 await enter('#terrain-resolution','0');
 assert.equal(await evaluate('Array.from(document.querySelectorAll("dialog button")).find(b=>b.textContent.includes("Рассчитать и скачать")).disabled'),true);
 await enter('#terrain-resolution',String(config.high_res));
 await until('!Array.from(document.querySelectorAll("dialog button")).find(b=>b.textContent.includes("Рассчитать и скачать")).disabled','valid AOI');
 await screenshot('large-dem-window-desktop');
 await clickText('dialog button','Рассчитать и скачать');
 await waitFor(()=>posts.length===1&&responses.includes(200),'actual subset POST');
 assert.equal(posts[0].dem_id,'large');assert.equal(posts[0].tool,'subset');
 assert.deepEqual(posts[0].bounds_wgs84,config.high);assert.equal(posts[0].resolution_m,config.high_res);
 const file=await waitFor(async()=>{const names=await readdir(output);return names.find(n=>n==='large-subset.tif');},'actual numeric TIFF download');
 const bytes=await readFile(join(output,file));assert.ok(bytes.length>100&&bytes.length<=32*1048576);
 assert.ok(bytes.subarray(0,4).equals(Buffer.from([73,73,42,0]))||bytes.subarray(0,4).equals(Buffer.from([77,77,0,42])));
 await viewport(390,844);
 assert.ok(await evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1'));
 assert.ok(await evaluate('document.querySelector("dialog").scrollWidth<=document.querySelector("dialog").clientWidth+1'));
 await screenshot('large-dem-window-mobile');
 // Capability gating: legacy source never submits window fields or subset.
 await select('#terrain-source','legacy');
 await until('!document.querySelector("#terrain-window")&&document.querySelector("#terrain-tool")?.value==="contours"','legacy source');
 assert.ok(await evaluate('!document.querySelector("#terrain-tool option[value=subset]")'));
 await evaluate(`localStorage.setItem('map-tile-gpu.language','en');true`);await navigate('/studio');
 await until(`Array.from(document.querySelectorAll('button')).some(b=>b.getClientRects().length&&/terrain/i.test(b.getAttribute('aria-label')||''))`,'English terrain button');
 await evaluate(`(()=>{const el=Array.from(document.querySelectorAll('button')).find(b=>b.getClientRects().length&&/terrain/i.test(b.getAttribute('aria-label')||''));if(!el)throw Error('English terrain button missing');el.click();return true;})()`);
 await until('!!document.querySelector("#terrain-source option[value=large]")','English source selector');await select('#terrain-source','large');await until('document.querySelector("#terrain-window")?.checked===true','English window');
 assert.ok(await evaluate('document.querySelector("dialog").textContent.includes("Process only the selected area")&&document.querySelector("dialog").textContent.includes("Cell size, m")'));
 assert.deepEqual(exceptions,[]);
 console.log('ACTUAL STUDIO large COG AOI + numeric GeoTIFF download PASS',posts[0],bytes.length);
}finally{
 socket?.close();child.kill();await new Promise(r=>setTimeout(r,200));await rm(profile,{recursive:true,force:true});
}
