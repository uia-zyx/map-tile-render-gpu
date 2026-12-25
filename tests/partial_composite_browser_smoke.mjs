// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome)throw Error('Chromium is required for partial diagnostics browser verification');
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

 diagnose=async()=>{console.error('Visible diagnostic fixture:',await evaluate('({status:document.querySelector("#tileStatus")?.textContent,summary:document.querySelector(".render-diagnostics")?.textContent?.slice(0,800),badges:document.querySelectorAll(".layer-diagnostic-badge").length})'));await screenshot('diagnostics-browser-failure');};
 const start=process.argv[4],ready=process.argv[5];
 await send('Page.enable');await send('Runtime.enable');await viewport(1440,900);await navigate('/studio?project=diagnostics-browser&lang=ru');
 await until(`document.querySelector('.render-diagnostics')?.textContent.includes('Карта отрисована частично') && document.querySelector('[data-node-id="offline"] .layer-diagnostic-badge') && document.querySelector('[data-node-id="masked"] .layer-diagnostic-badge')`,'actual Russian partial map + two inline badges');
 await click('.render-diagnostics details summary');await until(`document.querySelector('.render-diagnostics')?.textContent.includes('offline-db') && document.querySelector('.render-diagnostics')?.textContent.includes('Слой скрыт целиком.')`,'safe source and mask dependency detail');await screenshot('diagnostics-ru-partial');
 await navigate('/studio?project=diagnostics-browser&lang=en');
 await until(`document.querySelector('.render-diagnostics')?.textContent.includes('Map partially rendered') && document.querySelector('[data-node-id="offline"] .layer-diagnostic-badge')`,'actual English partial map');
 await click('.render-diagnostics details summary');await until(`document.querySelector('.render-diagnostics')?.textContent.includes('offline-db') && document.querySelector('.render-diagnostics')?.textContent.includes('The entire layer is omitted.')`,'English source and dependency');await screenshot('diagnostics-en-partial');
 await writeFile(start,'recover');await waitFor(async()=>{try{return (await readFile(ready,'utf8'))==='ready'}catch{return false}},'actual fixture connection recovery');
 await evaluate(`(()=>{window.__retryBodies=[];const old=window.fetch;window.fetch=function(url,opts){if(String(url).includes('/composite/')&&opts?.body){try{window.__retryBodies.push(JSON.parse(opts.body));}catch{}}return old.apply(this,arguments);};return true;})()`);
 await clickText('.render-diagnostics button','Retry request');await until(`window.__retryBodies.some(x=>x.recover_sources===true&&x.fresh===true)`,'explicit retry bypasses both caches');await until(`!document.querySelector('.render-diagnostics') && !document.querySelector('.layer-diagnostic-badge') && /PNG · [1-9][0-9]* received/.test(document.querySelector('#tileStatus')?.textContent??'')`,'recovered tile after explicit retry');await screenshot('diagnostics-en-recovered');
 assert.equal(exceptions.length,0,exceptions.join('\n'));console.log('PARTIAL COMPOSITE BROWSER PASS: actual RU/EN partial-map layer and source/mask diagnostics, exact retry recovers restored PostGIS connection');
}catch(e){console.error(stderr,e);try{await diagnose?.();}catch{}throw e;}finally{socket?.close();child.kill();await delay(200);await rm(profile,{recursive:true,force:true}).catch(()=>{});}
