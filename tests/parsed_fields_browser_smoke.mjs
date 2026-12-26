// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome)throw Error('Chromium is required for symbol-pass browser verification');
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

 await send('Page.enable');await send('Runtime.enable');await viewport(1440,900);
 await navigate('/studio?project=parsed-browser&workspace=map&lang=ru');
 await until(`!!document.querySelector('[data-node-id="file"] .layer-name')`,'file layer ready');
 await click('[data-node-id="file"] .layer-name');
 await until('!!document.querySelector(".feature-filter-trigger")','display filter entry');
 assert.ok(await evaluate('!document.querySelector(".feature-filter-dialog")'),'closed parser dialog must not remain mounted');
 await click('.feature-filter-trigger');
 await until('!!document.querySelector(".feature-filter-dialog[open]")','display filter open');
 assert.equal(await evaluate(`document.querySelector('.feature-filter-dialog select[aria-label="Источник условия 1"]').value`),'parsed_field');
 assert.equal(await evaluate(`document.querySelector('.feature-filter-dialog select[aria-label="Поле выражения"]').value`),'enabled');
 const select=(selector,value)=>evaluate('(()=>{const e=document.querySelector('+JSON.stringify(selector)+');if(!e)throw Error("missing "+'+JSON.stringify(selector)+');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,"value").set.call(e,'+JSON.stringify(value)+');e.dispatchEvent(new Event("change",{bubbles:true}));return true;})()');
 await select('.feature-filter-dialog select[aria-label="Значение условия 1"]','false');
 await screenshot('parsed-field-editor-ru');
 await clickText('.feature-filter-dialog button','Готово');
 await until('!document.querySelector(".feature-filter-dialog")','dialog closed and unmounted');
 await clickText('.editor-actions button','Применить');
 await until('document.querySelector(".studio-project-title .pending")!==null','filter draft applied');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','filter saved');
 const actual=await evaluate("fetch('/api/projects/parsed-browser').then(r=>r.json()).then(p=>p.active.nodes.find(n=>n.id==='file').style.feature_filter)");
 assert.equal(actual.conditions[0].value,false);
 const pixel=await evaluate("fetch('/api/projects/parsed-browser/tiles/file/2/2/2.png?renderer=cpu').then(r=>r.blob()).then(async blob=>{const img=await createImageBitmap(blob),canvas=new OffscreenCanvas(256,256),ctx=canvas.getContext('2d');ctx.drawImage(img,0,0);img.close();return [Array.from(ctx.getImageData(35,100,1,1).data),Array.from(ctx.getImageData(215,100,1,1).data)];})");
 assert.equal(pixel[0][3],0);assert.deepEqual(pixel[1],[0,255,0,255]);
 await navigate('/studio?project=parsed-browser&workspace=map&lang=en');
 await until(`!!document.querySelector('[data-node-id="file"] .layer-name')`,'saved reload');
 await click('[data-node-id="file"] .layer-name');await viewport(390,844);
 if(!await evaluate('!!document.querySelector(".workspace-map .right-dock.drawer-open")'))await click('button[aria-label="Inspector"]');
 await until('!!document.querySelector(".feature-filter-trigger")','mobile English filter entry');
 await click('.feature-filter-trigger');
 await until('document.querySelector(".feature-filter-dialog[open] h2")?.textContent.includes("Display filter")','mobile English dialog');
 assert.ok(await evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1&&document.querySelector(".feature-filter-dialog").scrollWidth<=document.querySelector(".feature-filter-dialog").clientWidth+1'));
 await screenshot('parsed-field-editor-en-mobile');
 assert.deepEqual(exceptions,[]);console.log('PARSED FIELD BROWSER PASS: selected source schema, parsed boolean filter, persisted exact native pixel, desktop and mobile bilingual modal.');
}catch(e){console.error(stderr,e);throw e;}finally{socket?.close();child.kill();await delay(200);await rm(profile,{recursive:true,force:true}).catch(()=>{});}
