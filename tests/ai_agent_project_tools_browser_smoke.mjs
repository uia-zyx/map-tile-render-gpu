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
 // A status/provider refresh can replace the controls between a separate
 // visibility poll and a CDP click; wait and click in the same page evaluation.
 const clickText=(selector,needle)=>until('(()=>{const el=Array.from(document.querySelectorAll('+JSON.stringify(selector)+')).find(node=>!node.disabled&&node.textContent.includes('+JSON.stringify(needle)+'));if(!el)return false;el.click();return true;})()','click '+needle);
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
 await navigate('/studio?project=tool-browser&workspace=map&lang=ru');
 await until('!!document.querySelector(\'[data-node-id="places"] .layer-name\')','file layer ready');
 await click('button[aria-label="ИИ · оформление всей карты"]');
 await until('!!document.querySelector(".project-ai-dialog[open] .agent-panel")','agent panel ready');
 await click('.agent-panel>summary');
 await until('Array.from(document.querySelectorAll(".agent-panel button")).some(b=>b.textContent.includes("Весь активный проект")&&!b.disabled)','agent enabled');
 await clickText('.agent-panel button','Весь активный проект');
 await until('Array.from(document.querySelectorAll(".agent-panel label.checkbox-row")).some(e=>e.textContent.includes("Разрешаю передачу выбранной структуры"))','explicit consent');
 await clickText('.agent-panel label.checkbox-row','Разрешаю передачу выбранной структуры');
 if(process.env.MAP_AI_TEST_SECURE_ONLY==='1'){
  await evaluate("(()=>{const l=Array.from(document.querySelectorAll('.agent-panel label.field')).find(n=>n.textContent.includes('Задание агенту'));const el=l?.querySelector('textarea');if(!el)throw Error('missing prompt');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(el,'Browser symbol proposal');el.dispatchEvent(new Event('input',{bubbles:true}));return true})()");
  await until('Array.from(document.querySelectorAll(".agent-panel button.primary")).some(b=>b.textContent.includes("Отправить")&&!b.disabled)','symbol send enabled');
  await clickText('.agent-panel button.primary','Отправить');
  await until('document.querySelector(".agent-symbol-proposal img")?.complete && document.querySelector(".agent-symbol-proposal img")?.naturalWidth===256','actual native PNG symbol preview');
  assert.ok(await evaluate('document.querySelector(".agent-symbol-proposal button")?.textContent.includes("Скачать SVG")'));
  assert.ok(await evaluate('!Array.from(document.querySelectorAll(".agent-symbol-proposal svg")).some(el=>!el.closest("button"))'),'no raw SVG insertion');
  await evaluate("document.querySelector('.agent-symbol-proposal').scrollIntoView({block:'center'});true");
  await screenshot('gis-agent-native-symbol-preview');
  await clickText('.agent-panel label.checkbox-row','Разрешаю передачу выбранной структуры');
 }
 const field=()=>evaluate("(()=>{const l=Array.from(document.querySelectorAll('.agent-panel label.field')).find(n=>n.textContent.includes('Задание агенту'));const el=l?.querySelector('textarea');if(!el)throw Error('missing prompt');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(el,'Browser style proposal');el.dispatchEvent(new Event('input',{bubbles:true}));return true})()");
 await field();
 await until('Array.from(document.querySelectorAll(".agent-panel button.primary")).some(b=>b.textContent.includes("Отправить")&&!b.disabled)','send enabled');
 await clickText('.agent-panel button.primary','Отправить');
 await until('!!document.querySelector(".agent-proposal")','review card');
 const before=await evaluate("fetch('/api/projects/tool-browser').then(r=>r.json()).then(p=>p.active.nodes[0].children[0].style)");
 assert.deepEqual(before.point,[0,0,1,1]);
 assert.equal(before.label.field,'id');assert.equal(before.point_outline.width,1);
 assert.ok(await evaluate('document.querySelector(".agent-proposal details summary")?.textContent.includes("Изменения стиля")'));await click('.agent-proposal details summary');
 await evaluate("document.querySelector('.agent-proposal').scrollIntoView({block:'center'});true");
 await screenshot('gis-agent-review-ru');
 await clickText('.agent-proposal button','Применить к черновику');
 await until('document.querySelector(".agent-proposal button")?.textContent.includes("Применено к черновику")','manual draft only');
 const still=await evaluate("fetch('/api/projects/tool-browser').then(r=>r.json()).then(p=>p.active.nodes[0].children[0].style)");
 assert.deepEqual(still,before,'proposal must not save automatically');
 await click('button[aria-label="Закрыть ИИ"]');
 await until('!document.querySelector(".project-ai-dialog")','dialog closed');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until("fetch('/api/projects/tool-browser').then(r=>r.json()).then(p=>p.active.nodes[0].children[0].style.point[0]===1)",'user explicitly saved draft');
 const saved=await evaluate("fetch('/api/projects/tool-browser').then(r=>r.json()).then(p=>p.active.nodes[0].children[0].style)");
 assert.deepEqual(saved.point,[1,0,0,1]);assert.deepEqual(saved.label,{...before.label,size:20,extra_lines:[{field:'id',suffix:'!'}],background:{color:[1,1,1,0.5],padding:2},offset_px:[0,-24]});assert.deepEqual(saved.point_outline,{...before.point_outline,width:2});assert.equal(before.expressions.radius.op,"rules");assert.deepEqual(saved.expressions,before.expressions);
 const pixel=await evaluate("fetch('/api/projects/tool-browser/tiles/places/2/2/2.png?renderer=cpu').then(r=>r.blob()).then(async blob=>{const img=await createImageBitmap(blob),canvas=new OffscreenCanvas(256,256),ctx=canvas.getContext('2d');ctx.drawImage(img,0,0);img.close();return Array.from(ctx.getImageData(35,100,1,1).data);})");
 assert.deepEqual(pixel,[255,0,0,255]);
 await navigate('/studio?project=tool-browser&workspace=map&lang=en');
 await until('!!document.querySelector(\'[data-node-id="places"] .layer-name\')','reloaded');
 await click('button[aria-label="AI · style the entire map"]');
 await until('!!document.querySelector(".project-ai-dialog[open] .agent-panel")','English agent panel');
 await click('.agent-panel>summary');
 await until('Array.from(document.querySelectorAll(".agent-panel button")).some(b=>b.textContent.includes("Entire active project"))','English action');
 await viewport(390,844);
 assert.ok(await evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1'));
 await screenshot('gis-agent-access-en-mobile');
 assert.deepEqual(exceptions,[]);console.log('GIS AGENT BROWSER PASS: explicit scope, consent, real mock provider tool result, review-only card, manual draft, explicit save of nested typed label/outline patch preserving unspecified members, native red marker.');
}catch(e){console.error(stderr,e);throw e;}finally{socket?.close();child.kill();await delay(200);await rm(profile,{recursive:true,force:true}).catch(()=>{});}
