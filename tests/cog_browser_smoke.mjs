// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome){throw Error('Chromium required for COG browser gate');}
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


 await send('Runtime.enable');
 await send('Page.enable');
 await viewport(1280,800);
 await navigate('/studio?project=a&workspace=data&lang=ru');
 await until('!!document.querySelector(\".data-advanced-workflow>summary\")','advanced source controls available');
 if(!await evaluate('document.querySelector(\".data-advanced-workflow\").open'))await click('.data-advanced-workflow>summary');
 await until('!!document.querySelector("[data-source-row=source] .structure-node")','saved source row');
 await click('[data-source-row=source] .structure-node');
 const details='[data-source-row=source] details.data-disclosure';
 await until('Array.from(document.querySelectorAll('+JSON.stringify(details+' summary')+')).some(x=>x.textContent.includes("COG"))','COG source action');
 await clickText(details+' summary','COG');
 await evaluate(`(()=>{const d=Array.from(document.querySelectorAll(${JSON.stringify(details)})).find(x=>x.querySelector("summary")?.textContent.includes("COG"));const s=d.querySelector("select");s.value="categorical";s.dispatchEvent(new Event("change",{bubbles:true}));return true;})()`);
 await clickText(details+' button','Создать COG');
 await until('Array.from(document.querySelectorAll('+JSON.stringify(details+' [role=status]')+')).some(x=>x.textContent.includes("Готово"))','actual COG job complete');
 const active=await evaluate('fetch("/api/projects/a").then(r=>r.json()).then(r=>r.active)');
 assert.equal(active.sources.length,1);assert.equal(active.sources[0].id,'source');
 const assets=await evaluate('fetch("/api/projects/a/assets").then(r=>r.json()).then(r=>r.assets)');
 assert.equal(assets.length,3,'new library asset');
 await screenshot('cog-complete-ru');
 await navigate('/studio?project=a&workspace=data&lang=en');
 await until('!!document.querySelector(\".data-advanced-workflow>summary\")','advanced source controls available');
 if(!await evaluate('document.querySelector(\".data-advanced-workflow\").open'))await click('.data-advanced-workflow>summary');
 await viewport(390,844);
 await until('!!document.querySelector("[data-source-row=source] .structure-node")','mobile saved source');
 await click('[data-source-row=source] .structure-node');
 await until('Array.from(document.querySelectorAll('+JSON.stringify(details+' summary')+')).some(x=>x.textContent.includes("Prepare optimized COG"))','English COG action');
 await clickText(details+' summary','Prepare optimized COG');
 assert.ok(await evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1'),'mobile page overflow');
 await screenshot('cog-mobile-en');
 assert.equal(exceptions.length,0,exceptions.join("\n"));
 console.log('COG_BROWSER_PASS actual project job, preserved source, mobile EN and RU');
} finally {try{socket?.close();}catch{}child.kill();await rm(profile,{recursive:true,force:true,maxRetries:5,retryDelay:200});}
