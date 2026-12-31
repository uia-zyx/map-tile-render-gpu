// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome)throw Error('Chromium is required for render update depth browser verification');
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function waitFor(fn,label,attempts=180){
 let last;
 for(let i=0;i<attempts;i++){
  try{const result=await fn();if(result)return result;}catch(error){last=error;}
  await delay(150);
 }
 throw Error('Timed out: '+label+(last?' ('+last.message+')':''));
}

const profile=await mkdtemp(join(tmpdir(),'studio-guide-chrome-'));
const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader','--no-first-run','--no-default-browser-check','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});
let stderr='';
child.stderr.on('data',data=>{stderr=(stderr+data.toString()).slice(-8000);});
let socket,diagnose;
try{
 const port=await waitFor(async()=>{
  if(child.exitCode!==null)throw Error('Chromium exited '+child.exitCode);
  return Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0]);
 // Cold hosted CI workers can spend more than 27 seconds launching Chromium.
 },'Chromium CDP port',400);
 const pages=await (await fetch('http://127.0.0.1:'+port+'/json/list')).json();
 const page=pages.find(item=>item.type==='page');
 assert.ok(page?.webSocketDebuggerUrl,'Chromium page target');
 socket=new WebSocket(page.webSocketDebuggerUrl);
 await new Promise((resolve,reject)=>{socket.addEventListener('open',resolve,{once:true});socket.addEventListener('error',reject,{once:true});});
 let seq=0,dragData=null;const pending=new Map(),exceptions=[],dialogMessages=[],browserErrors=[],freshRequests=new Set(),freshResponses=new Set(),freshComplete=new Set();
 socket.addEventListener('message',event=>{
  const message=JSON.parse(event.data);
  if(message.method==='Network.requestWillBeSent'&&/\/composite\/\d+\/\d+\/\d+\.png(?:\?|$)/.test(message.params?.request?.url??'')&&message.params.request.method==='POST'){
   try{if(JSON.parse(message.params.request.postData??'{}').fresh===true)freshRequests.add(message.params.requestId);}catch{}
  }
  if(message.method==='Network.responseReceived'&&freshRequests.has(message.params.requestId)){
   const response=message.params.response,partial=Object.entries(response.headers??{}).some(([k,v])=>k.toLowerCase()==='x-map-partial'&&String(v).toLowerCase()==='true');
   if(response.status===200&&!partial&&response.mimeType==='image/png')freshResponses.add(message.params.requestId);
  }
  if(message.method==='Network.loadingFinished'&&freshResponses.has(message.params.requestId))freshComplete.add(message.params.requestId);
  if(message.method==='Input.dragIntercepted')dragData=message.params.data;
  if(message.method==='Page.javascriptDialogOpening'){dialogMessages.push(message.params?.message??'');socket.send(JSON.stringify({id:++seq,method:'Page.handleJavaScriptDialog',params:{accept:true}}));}
  if(message.method==='Runtime.consoleAPICalled'&&['error','warning'].includes(message.params.type)){const info=message.params.args.map(a=>a.value||a.description).join(' ');if(browserErrors.length<32)browserErrors.push(info.slice(0,400));if(/Maximum update depth|Minified React error #185|\[RustMap\] UI failure/.test(info))exceptions.push(info);}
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
 const until=(expression,label)=>waitFor(()=>evaluate('Boolean('+expression+')'),label);
 const click=selector=>evaluate('(()=>{const el=document.querySelector('+JSON.stringify(selector)+');if(!el)throw Error("missing "+'+JSON.stringify(selector)+');el.click();return true;})()');
 const clickText=(selector,needle)=>evaluate('(()=>{const el=Array.from(document.querySelectorAll('+JSON.stringify(selector)+')).find(node=>node.textContent.includes('+JSON.stringify(needle)+'));if(!el)throw Error("missing text "+'+JSON.stringify(needle)+');el.click();return true;})()');
 function enter(selector,value){
  return evaluate('(()=>{const el=document.querySelector('+JSON.stringify(selector)+');if(!el)throw Error("missing search");Object.getOwnPropertyDescriptor(el instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:HTMLInputElement.prototype,"value").set.call(el,'+JSON.stringify(value)+');el.dispatchEvent(new Event("input",{bubbles:true}));return true;})()');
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


 diagnose=async()=>{const info=await evaluate(`(()=>({health:document.querySelector('#health')?.dataset.status,selected:!!document.querySelector('.selected-title h2'),diagnostics:!!document.querySelector('.render-diagnostics'),canvas:!!document.querySelector('#map canvas.maplibregl-canvas'),tile:document.querySelector('#tileStatus')?.innerText,mapWarning:document.querySelector('.map-empty')?.innerText,notice:document.querySelector('.map-tile-error')?.innerText,resources:performance.getEntriesByType('resource').filter(r=>r.name.includes('/composite/')||r.name.includes('/diagnostics/')).map(r=>({name:r.name.replace(/https?:\\/\\/[^/]+/,'').slice(0,120),status:r.responseStatus}))}))()`);console.error('REACT_PARTIAL_DIAGNOSTIC',JSON.stringify({info,exceptions,browserErrors,freshRequests:freshRequests.size,freshResponses:freshResponses.size,freshComplete:freshComplete.size}));await screenshot('react185-failure');};

 await send('Page.enable');await send('Runtime.enable');await send('Network.enable',{maxPostDataSize:1048576});await viewport(1440,900);await navigate('/studio?project=react-fixture&lang=en');
 await until("document.querySelector('#health')?.dataset.status==='ok'&&document.querySelector('.render-diagnostics')&&document.querySelector('.selected-title h2')",'project and partial map ready');
 await evaluate(`(()=>{window.__reqs=0;const old=window.fetch;window.fetch=function(url,opts){if(String(url).includes('/composite/'))window.__reqs++;return old.apply(this,arguments)};return true})()`);
 const ids=['minor-roads','major-roads','water','forest','buildings','minor-roads'];
 for(let j=0;j<4;j++)for(const id of ids){const selector='[data-node-id="'+id+'"] .layer-name';if(await evaluate('!!document.querySelector('+JSON.stringify(selector)+')')){await click(selector);await delay(60);}}
 await until("document.querySelector('.selected-title h2')&&document.querySelector('.style-editor')",'hybrid style inspector remains');
 // A deliberate retry must complete once before camera events clear its
 // transient fresh epoch. Keep the rapid retry/zoom stress separately.
 await until("!!document.querySelector('.render-diagnostics-heading button:not([disabled])')",'enabled partial render retry');
 const beforeFresh=freshComplete.size;
 await click('.render-diagnostics-heading button');
 await waitFor(()=>freshComplete.size>beforeFresh,'actual fresh:true PNG POST completed with HTTP200 and no partial receipt');
 console.log('ACTUAL RECOVERY FRESH PNG PASS',freshRequests.size,freshComplete.size);
 for(let j=0;j<12;j++){
  const retry=await evaluate("!!document.querySelector('.render-diagnostics button')");if(retry)await click('.render-diagnostics button');
  await click('button[aria-label="Zoom in"]');await delay(100);await click('button[aria-label="Zoom out"]');await delay(100);
 }
 await delay(800);assert.equal(exceptions.length,0,exceptions.join('\n'));
 assert.ok(await evaluate("!!document.querySelector('#map')&&!!document.querySelector('.selected-title h2')"));
 const requests=await evaluate('window.__reqs');assert.ok(requests>=20&&requests<500,'bounded tile requests '+requests);console.log('REACT SOURCE GENERATION BROWSER PASS: repeated partial/HTTP500, hybrid inspector and retry/zoom, requests',requests);
 await screenshot('react185-stress');
}catch(e){try{await diagnose?.();}catch(diagnosticError){console.error('Diagnostic unavailable',diagnosticError.message);}console.error(stderr,e);throw e;}finally{socket?.close();child.kill();await delay(200);await rm(profile,{recursive:true,force:true}).catch(()=>{});}
