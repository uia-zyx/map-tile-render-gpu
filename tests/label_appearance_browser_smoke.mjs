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
 await navigate('/studio?project=label-browser&workspace=map&lang=ru');
 await until('!!document.querySelector(\'[data-node-id="places"] .layer-name\')','file layer ready');
 await click('[data-node-id="places"] .layer-name');
 await until('!!document.querySelector(".label-appearance-options")','label editor');
 // Explicitly open all enclosing details; inspect the actual nested disclosure.
 await evaluate("(()=>{let e=document.querySelector('.label-appearance-options');while(e){if(e.tagName==='DETAILS')e.open=true;e=e.parentElement}return true})()");
 await clickText('.label-appearance-options button','+ Добавить строку');
 await until('!!document.querySelector(\'.label-appearance-options select[aria-label="Поле строки"]\')||!!document.querySelector(\'.label-appearance-options input[aria-label="Поле строки вручную"]\')','line field');
 if(await evaluate('!!document.querySelector(\'.label-appearance-options select[aria-label="Поле строки"] option[value="height"]\')')){
   await evaluate("(()=>{const e=document.querySelector('.label-appearance-options select[aria-label=\"Поле строки\"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,'height');e.dispatchEvent(new Event('change',{bubbles:true}));return true})()");
 }else{
   await evaluate("(()=>{const e=document.querySelector('.label-appearance-options select[aria-label=\"Поле строки\"]');if(e){Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,'');e.dispatchEvent(new Event('change',{bubbles:true}))}return true})()");
   await enter('.label-appearance-options input[aria-label="Поле строки вручную"]','height');
 }
 await clickText('.label-appearance-options label.checkbox-row','Фон подписи');
 const field=(title,value)=>evaluate('(()=>{const l=Array.from(document.querySelectorAll(".label-appearance-options label.field")).find(n=>n.textContent.includes('+JSON.stringify(title)+'));const el=l?.querySelector("input");if(!el)throw Error("missing "+'+JSON.stringify(title)+');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(el,'+JSON.stringify(value)+');el.dispatchEvent(new Event("input",{bubbles:true}));return true;})()');
 await field('Смещение X, px','8');
 await field('Поворот подписи','20');
 await field('Поле размера','size');
 await evaluate("document.querySelector('.label-appearance-options').scrollIntoView({block:'start'});true");
 await screenshot('label-enhanced-editor-ru');
 await clickText('.editor-actions button','Применить');
 // Applying a draft can expose the pending badge before styleDirty
 // clears and enables global Save. A disabled DOM button ignores click.
 // Observe the actual native PUT instead of assuming a click was sent.
 await until('document.querySelector(".studio-project-title .pending")!==null && document.querySelector(\'button[aria-label="Сохранить настройки проекта"]\')?.disabled===false','enhanced draft ready to save');
 await evaluate(`(()=>{window.__labelPut=null;const original=window.fetch;window.fetch=async (input,init)=>{const path=new URL(input instanceof Request?input.url:String(input),location.origin).pathname;const tracked=path==='/api/projects/label-browser'&&(init?.method??(input instanceof Request?input.method:'GET')).toUpperCase()==='PUT';const response=await original(input,init);if(tracked)window.__labelPut={status:response.status};return response;};return true;})()`);
 await click('button[aria-label="Сохранить настройки проекта"]');
 const put=await waitFor(()=>evaluate('window.__labelPut'),'actual label project PUT response');
 assert.equal(put.status,200,'native label project PUT rejected');
 await until('document.querySelector(".studio-project-title .pending")===null','enhanced style saved');
 const actual=await evaluate("fetch('/api/projects/label-browser').then(r=>r.json()).then(p=>p.active.nodes.find(n=>n.id==='places').style.label)");
 assert.equal(actual.extra_lines[0].field,'height');assert.equal(actual.background.padding,3);
 assert.deepEqual(actual.offset_px,[8,0]);assert.equal(actual.angle_deg,20);assert.equal(actual.size_field,'size');
 const painted=await evaluate("fetch('/api/projects/label-browser/tiles/places/2/2/2.png?renderer=cpu').then(r=>r.blob()).then(async blob=>{const img=await createImageBitmap(blob),canvas=new OffscreenCanvas(256,256),ctx=canvas.getContext('2d');ctx.drawImage(img,0,0);img.close();const a=ctx.getImageData(0,0,256,256).data;let count=0;for(let i=3;i<a.length;i+=4)if(a[i]>0)count++;return count;})");
 assert.ok(painted>1000,'real composed label + plate rendered');
 await navigate('/studio?project=label-browser&workspace=map&lang=en');
 await until('!!document.querySelector(\'[data-node-id="places"] .layer-name\')','reload');
 await click('[data-node-id="places"] .layer-name');await viewport(390,844);
 if(!await evaluate('!!document.querySelector(".workspace-map .right-dock.drawer-open")'))await click('button[aria-label="Inspector"]');
 await until('!!document.querySelector(".label-appearance-options")','mobile English label editor');
 await evaluate("(()=>{let e=document.querySelector('.label-appearance-options');while(e){if(e.tagName==='DETAILS')e.open=true;e=e.parentElement}document.querySelector('.label-appearance-options').scrollIntoView({block:'start'});return true})()");
 assert.ok(await evaluate('document.querySelector(".label-appearance-options summary").textContent.includes("Composed label and appearance")'));
 assert.ok(await evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1'));
 await screenshot('label-enhanced-editor-en-mobile');
 assert.deepEqual(exceptions,[]);console.log('LABEL APPEARANCE BROWSER PASS: edited multiline fields, background, numeric size and displacement, saved actual rendered PNG, desktop and mobile bilingual.');
}catch(e){console.error(stderr,e);throw e;}finally{socket?.close();child.kill();await delay(200);await rm(profile,{recursive:true,force:true}).catch(()=>{});}
