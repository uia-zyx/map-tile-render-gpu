// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome){console.log('STUDIO METATILE BROWSER FAILED: no system Chromium/Chrome');process.exit(1);}
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function waitFor(fn,label,attempts=500){
 let last;
 for(let i=0;i<attempts;i++){
  try{const result=await fn();if(result)return result;}catch(error){last=error;}
  await delay(150);
 }
 throw Error('Timed out: '+label+(last?' ('+last.message+')':''));
}

const profile=await mkdtemp(join(tmpdir(),'studio-metatile-chrome-'));
const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--no-first-run','--no-default-browser-check','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});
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
 let seq=0;const pending=new Map(),exceptions=[];
 socket.addEventListener('message',event=>{
  const message=JSON.parse(event.data);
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

 await send('Page.enable');await send('Runtime.enable');
 await send('Page.addScriptToEvaluateOnNewDocument',{source:`window.__tileRequests=[];const original=window.fetch;window.fetch=async(...args)=>{const u=new URL(String(args[0]),location.href);const tracked=/\\/(metatiles|composite)\\/\\d+\\/\\d+\\/\\d+\\.png$/.test(u.pathname);const record=tracked?{url:u.href,status:null,method:args[1]?.method??'GET',body:args[1]?.body??null,partial:null}:null;if(record)window.__tileRequests.push(record);try{const r=await original(...args);if(record){record.status=r.status;record.partial=r.headers.get('x-map-partial');}return r;}catch(e){if(record)record.status=-1;throw e;}};`});
 await viewport(1440,900);
 await navigate('/?lang=ru&workspace=data');
 const selector='select[aria-label="Размер группы тайлов"]';
 const openSettings=async()=>{
  await until('!!document.querySelector(".data-project-card .data-advanced")','data settings');
  await evaluate('document.querySelector(".data-project-card .data-advanced").open=true');
  await until('!!document.querySelector('+JSON.stringify(selector)+')','metatile control');
 };
 const select=async(sel,value)=>evaluate('(()=>{const el=document.querySelector('+JSON.stringify(sel)+');if(!el)throw Error("missing "+'+JSON.stringify(sel)+');el.value='+JSON.stringify(value)+';el.dispatchEvent(new Event("change",{bubbles:true}));return true;})()');
 await openSettings();
 await until('!document.querySelector('+JSON.stringify(selector+' option[value="2"]')+').disabled','metatile capability');
 assert.equal(await evaluate('document.querySelector('+JSON.stringify(selector)+').value'),'1');
 await select(selector,'2');
 await until('document.querySelector(".shared-overlap").textContent.includes("выберите CPU")','explicit CPU requirement');
 await select('#renderer','cpu');
 await until('document.querySelector(".shared-overlap").textContent.includes("Одна общая карта группы")','compatible saved mode');
 await screenshot('metatile-settings');
 async function showMap(span){
  await evaluate('window.__tileRequests=[]');
  await clickText('.workspace-nav button','Карта и стили');
  await until('Array.from(document.querySelectorAll(".map-chip")).some(x=>x.textContent.includes("Метатайлы '+span+'×'+span+'"))','active metatile chip');
  await until('(()=>{const text=document.querySelector("#tileStatus")?.textContent||"";return /PNG · [1-9][0-9]* получено/.test(text)&&!document.querySelector(".map-tile-error")&&window.__tileRequests.length>0&&window.__tileRequests.every(x=>x.status!==null)})()','actual child PNG rendering');
  await delay(350);
  await until('(()=>{const text=document.querySelector("#tileStatus")?.textContent||"";return /PNG · [1-9][0-9]* получено/.test(text)&&!document.querySelector(".map-tile-error")&&window.__tileRequests.every(x=>x.status!==null)})()','settled child PNGs');
  const records=await evaluate('window.__tileRequests');
  const actual=records.filter(r=>r.status===200);
  assert.ok(actual.length>0,records);
  assert.ok(records.every(r=>new URL(r.url).pathname.includes('/metatiles/')),'no ordinary composite fallback');
  assert.equal(new Set(actual.map(r=>r.url)).size,actual.length,'each completed expanded group fetched once');
  for(const record of actual){
   const url=new URL(record.url),nums=url.pathname.match(/(\d+)\/(\d+)\/(\d+)\.png$/);
   assert.ok(nums&&Number(nums[2])%span===0&&Number(nums[3])%span===0,record);
   assert.equal(url.searchParams.get('span'),String(span));assert.equal(url.searchParams.get('renderer'),'cpu');
   assert.equal(url.searchParams.has('crop_x'),false);
   assert.equal(record.method,'GET');assert.notEqual(record.partial,'true');
  }
  const status=await evaluate('document.querySelector("#tileStatus").textContent');
  const childCount=Number(status.match(/PNG · (\d+) получено/)?.[1]);
  assert.ok(childCount>actual.length,{status,actual});
  await screenshot('metatile-'+span+'x'+span);
  console.log('STUDIO METATILE',span,'child PNG',childCount,'expanded groups',actual.length);
  await clickText('.workspace-nav button','Данные');
  await openSettings();
 }
 await showMap(2);
 await select(selector,'4');
 await until('document.querySelector(".shared-overlap").textContent.includes("Одна общая карта группы")','compatible 4×4');
 await showMap(4);
 // The unchanged standard mode stays available, without a group route.
 await select(selector,'1');
 await evaluate('window.__tileRequests=[]');
 await clickText('.workspace-nav button','Карта и стили');
 await until('!!document.querySelector("#tileStatus")?.textContent.match(/PNG · [1-9][0-9]* получено/)','ordinary composite PNG');
 const ordinary=await evaluate('window.__tileRequests');
 assert.ok(ordinary.some(r=>r.status===200&&r.url.includes('/composite/')));
 const health=await (await fetch(base+'/healthz')).json();
 if(health.style_features?.partial_composite===true){assert.ok(ordinary.some(r=>r.status===200&&r.method==='POST'&&JSON.parse(r.body??'{}').recover_sources===true),'ordinary Studio retains explicit partial recovery');}
 assert.ok(ordinary.every(r=>!r.url.includes('/metatiles/')));
 assert.deepEqual(exceptions,[],'no unhandled browser exceptions');
 console.log('STUDIO METATILE BROWSER PASS: real native group GET, aligned dedup/crop, explicit CPU and ordinary mode');
} catch(error){console.error(stderr);throw error;}
finally{
 socket?.close();child.kill('SIGTERM');
 if(child.exitCode===null)await Promise.race([new Promise(resolve=>child.once('exit',resolve)),delay(2000)]);
 if(child.exitCode===null)child.kill('SIGKILL');
 await rm(profile,{recursive:true,force:true}).catch(()=>{});
}
