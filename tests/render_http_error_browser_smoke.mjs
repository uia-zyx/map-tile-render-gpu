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
const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--no-first-run','--no-default-browser-check','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});
let stderr='';
child.stderr.on('data',data=>{stderr=(stderr+data.toString()).slice(-8000);});
let socket,diagnose;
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
 let seq=0,dragData=null;const pending=new Map(),exceptions=[],dialogMessages=[];
 socket.addEventListener('message',event=>{
  const message=JSON.parse(event.data);
  if(message.method==='Input.dragIntercepted')dragData=message.params.data;
  if(message.method==='Page.javascriptDialogOpening'){dialogMessages.push(message.params?.message??'');socket.send(JSON.stringify({id:++seq,method:'Page.handleJavaScriptDialog',params:{accept:true}}));}
  if(message.method==='Runtime.consoleAPICalled'&&['error','warning'].includes(message.params.type)){const info=message.params.args.map(a=>a.value||a.description).join(' ');if(/Maximum update depth|Minified React error #185|\[RustMap\] UI failure/.test(info))exceptions.push(info);}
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
 async function retireScenario(){
  // Unload between scenarios. The mock independently attributes every
  // request to its originating document, even if a late request arrives.
  await send('Page.navigate',{url:'about:blank'});
  await until("location.href==='about:blank'&&document.readyState==='complete'",'retire previous fixture page');
 }
 async function screenshot(name){
  if(!output)return;
  await mkdir(output,{recursive:true});await delay(200);
  const image=await send('Page.captureScreenshot',{format:'png'});
  await writeFile(join(output,name+'.png'),Buffer.from(image.data,'base64'));
 }


 await send('Page.enable');await send('Runtime.enable');await viewport(1440,900);
 const scenarios=[['filter',422,'invalid_filter','validate_style','en','The filter no longer matches'],['timeout',504,'query_timeout','vector_source','ru','Источник не ответил'],['connection',503,'connection_unavailable','source','en','Data source unavailable'],['fatal',500,'internal_error','geometry','ru','Внутренняя ошибка рендера'],['unknown',500,null,null,'en','Tile rendering failed']];
 for(const [mode,status,code,stage,lang,message] of scenarios){
  await retireScenario();await viewport(mode==='timeout'?390:1440,900);
  await navigate('/studio?project=react-fixture&lang='+lang+'&fixture='+mode);
  await until(`document.querySelector('.render-http-notice')?.textContent.includes('HTTP ${status}')`,'HTTP '+status+' '+mode);
  await until('document.querySelector("#tileStatus")?.textContent.includes("ошибок")||document.querySelector("#tileStatus")?.textContent.includes("errors")','tile error counter');
  await delay(500);await click('.render-http-notice summary');
  const text=await evaluate("document.querySelector('.render-http-notice').innerText");
  assert.ok(text.includes(message),text);assert.ok(text.includes(String(42242+status)),text);
  if(code){assert.ok(text.includes(code),text);assert.ok(text.includes(stage),text);assert.ok(text.includes('minor-roads'),text);}else{assert.ok(!text.includes('unknown_private_code')&&!text.includes('raw_sql_stage'),text);}
  assert.ok(text.includes('major-roads'),text);assert.ok(!text.includes('SELECT')&&!text.includes('password')&&!text.includes('postgres://')&&!text.includes('secret')&&!text.includes('shared renderer busy; retry'),text);
  assert.ok(await evaluate("(()=>{const n=document.querySelector('.render-http-notice');const r=n.getBoundingClientRect();return r.left>=0&&r.right<=innerWidth&&r.top>=0&&r.bottom<=innerHeight&&n.scrollWidth<=n.clientWidth+1;})()"));
  await screenshot('typed-'+mode);
  if(mode==='filter'){
   await click('.render-http-notice .error-layer-link');
   await until("document.querySelector('[data-node-id=\"minor-roads\"]')?.classList.contains('selected')||document.querySelector('.selected-title h2')?.textContent.includes('Жилые улицы')",'select failed layer');
  }
  if(mode==='timeout'){
   await until("document.querySelector('.render-http-retry')&&!document.querySelector('.render-http-retry').disabled",'manual retry ready');
   assert.equal((await (await fetch(base+'/test-timeout-recovery')).json()).fresh,0,'no automatic fresh retry before manual action');
   await click('.render-http-retry');
   await waitFor(async()=>(await (await fetch(base+'/test-timeout-recovery')).json()).fresh>0,'fresh HTTP request after manual retry');
   await until("!document.querySelector('.render-http-notice')&&!document.querySelector('#tileStatus .spinning')&&/ [1-9]\\d* получено/.test(document.querySelector('#tileStatus')?.textContent??'')",'manual typed retry recovery');
  }
 }
 await retireScenario();await viewport(1440,900);await navigate('/studio?project=react-fixture&lang=en&fixture=partial');
 await until("document.querySelector('.render-diagnostics')?.textContent.includes('Map partially rendered')",'true partial PNG receipt');
 await click('.render-diagnostics button');await until("!document.querySelector('.render-diagnostics')&&!document.querySelector('.render-http-notice')",'manual fresh recovery');
 await retireScenario();await navigate('/studio?project=react-fixture&lang=ru&fixture=admission');
 const zoom=z=>until(`document.querySelector('#zoomLabel')?.textContent==='z${z}'`,'native zoom '+z);
 const loading=()=>evaluate("Boolean(document.querySelector('#tileStatus .spinning'))");
 const settled=()=>until("!document.querySelector('#tileStatus .spinning')&&/ [1-9]\\d* получено/.test(document.querySelector('#tileStatus')?.textContent??'')",'exact tiles settled');
 const admissionCounts=async()=>await (await fetch(base+'/test-admission')).json();
 await zoom(14);await settled();
 await click('#map + .map-top + .map-controls button[aria-label="Приблизить"]');await zoom(15);
 await waitFor(async()=>(await admissionCounts())[15]>0&&await loading(),'typed timeout with ancestor still visible');
 await screenshot('zoom-fallback');
 await settled();
 assert.ok(!(await evaluate("Boolean(document.querySelector('.render-http-notice,.tile-error-icon'))")));
 await screenshot('zoom-exact');
 await click('.map-controls button[aria-label="Приблизить"]');await zoom(16);
 await waitFor(async()=>(await admissionCounts())[16]>0,'obsolete viewport admitted to client backoff');
 await click('.map-controls button[aria-label="Исходный вид"]');await zoom(14);
 await delay(2400);
 assert.ok(!(await loading()),'obsolete viewport requests were cancelled');
 assert.equal(exceptions.length,0,exceptions.join('\n'));console.log('TYPED HTTP UI PASS: 422,504,503,500, unknown fallback, no private text, mobile, true partial and manual fresh recovery');
}catch(e){console.error(stderr,e);throw e;}finally{socket?.close();child.kill();await delay(200);await rm(profile,{recursive:true,force:true}).catch(()=>{});}
