// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome)throw Error('Chromium is required for template refresh browser verification');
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
 await navigate('/studio?project=templatefixture&workspace=map&lang=ru');
 await until("document.querySelector('#health')?.dataset.status==='ok'&&document.querySelector('button[aria-label=\"Обновить стили из шаблона\"]')&&!document.querySelector('button[aria-label=\"Обновить стили из шаблона\"]').disabled",'native project ready');
 const before=await evaluate("fetch('/api/projects/templatefixture').then(r=>r.json())");
 await click('button[aria-label="Обновить стили из шаблона"]');
 await until("document.querySelector('.template-refresh-dialog select option[value=\"russian-topo\"]')",'templates loaded');
 await evaluate("(()=>{const e=document.querySelector('.template-refresh-dialog select');e.value='russian-topo';e.dispatchEvent(new Event('change',{bubbles:true}));return true;})()");
 await clickText('.template-refresh-toolbar button','Сравнить');
 const selector='input[data-template-layer="rural-settlement"][data-template-property="style.fill"]';
 await until("!!document.querySelector("+JSON.stringify(selector)+")",'exact stock fill difference');
 assert.deepEqual(await evaluate("fetch('/api/projects/templatefixture').then(r=>r.json())"),before,'preview is read-only');
 assert.ok(await evaluate("document.querySelector('.template-refresh-dialog footer button').disabled"),'no silent overwrite');
 await evaluate("(()=>{document.querySelector("+JSON.stringify(selector)+").closest('.template-refresh-layer').open=true;return true})()");
 await click(selector);
 await screenshot('template-refresh-ru');
 await clickText('.template-refresh-dialog footer button','Применить выбранное');
 await until("!document.querySelector('.template-refresh-dialog')",'apply completes');
 const after=await evaluate("fetch('/api/projects/templatefixture').then(r=>r.json())");
 assert.notEqual(after.revision,before.revision);
 const expected=structuredClone(before.active);
 const actual=after.active.nodes.find(n=>n.id==='rural-settlement');
 expected.nodes.find(n=>n.id==='rural-settlement').style.fill=actual.style.fill;
 assert.notDeepEqual(before.active,after.active);assert.deepEqual(after.active,expected,'selective style-only refresh');
 await viewport(390,844);
 await navigate('/studio?project=templatefixture&workspace=data&lang=en');
 await until("Array.from(document.querySelectorAll('.data-project-actions button')).some(b=>b.textContent.includes('Update styles from template')&&!b.disabled)",'English data action');
 await clickText('.data-project-actions button','Update styles from template');
 await until("document.querySelector('.template-refresh-dialog select option[value=\"russian-topo\"]')",'mobile template selection');
 await evaluate("(()=>{const e=document.querySelector('.template-refresh-dialog select');e.value='russian-topo';e.dispatchEvent(new Event('change',{bubbles:true}));return true;})()");
 await clickText('.template-refresh-toolbar button','Compare');
 await until("!!document.querySelector('.template-refresh-layer')",'mobile preview');
 assert.ok(await evaluate("document.querySelector('.template-refresh-dialog footer button').disabled"));
 assert.ok(await evaluate("(()=>{const b=document.querySelector('.template-refresh-dialog').getBoundingClientRect();return b.left>=0&&b.right<=innerWidth+1&&document.documentElement.scrollWidth<=document.documentElement.clientWidth+1})()"));
 await screenshot('template-refresh-en-mobile');
 await click('button[aria-label="Close style update"]');
 assert.deepEqual(await evaluate("fetch('/api/projects/templatefixture').then(r=>r.json())"),after,'cancel makes no changes');
 assert.deepEqual(exceptions,[]);
 console.log('TEMPLATE REFRESH BROWSER PASS: preview, explicit one property, revision, existing project preserved, EN mobile.');
}finally{
 if(socket)socket.close();child.kill();await delay(400);await rm(profile,{recursive:true,force:true});
}
