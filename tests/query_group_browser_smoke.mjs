// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome)throw Error('Chromium is required for query-group browser verification');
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
 let seq=0,dragData=null,pausedValidation=null;const pending=new Map(),exceptions=[],dialogMessages=[];
 socket.addEventListener('message',event=>{
  const message=JSON.parse(event.data);
  if(message.method==='Input.dragIntercepted')dragData=message.params.data;
  if(message.method==='Fetch.requestPaused')pausedValidation=message.params;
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

 const modal='dialog.focused-node-modal[open]';
 const choose=(label,value)=>evaluate(`(()=>{const e=Array.from(document.querySelectorAll('select')).find(e=>e.getAttribute('aria-label')===${JSON.stringify(label)});if(!e)throw Error('missing select '+${JSON.stringify(label)});e.value=${JSON.stringify(value)};e.dispatchEvent(new Event('change',{bubbles:true}));return true;})()`);
 const read=()=>evaluate("fetch('/api/projects/query-browser').then(r=>r.json()).then(r=>r.active)");
 const ready=()=>until('document.querySelector('+JSON.stringify(modal+' .structure-footer button.primary')+')?.disabled===false','save enabled');
 const close=()=>until('!document.querySelector('+JSON.stringify(modal)+')','dialog saved');
 const menu=async (label)=>{const selector='button[aria-label='+JSON.stringify(label)+']';await until('!!document.querySelector('+JSON.stringify(selector)+')','layer after native reload');await click(selector);await until('!!document.querySelector(".tree-context-menu")','context menu');await clickText('.tree-context-menu button','Переименовать');await until('!!document.querySelector('+JSON.stringify(modal)+')','properties');};
 async function filter(column,value){
  await until('!!document.querySelector(".filter-tree-condition")','actual filter metadata');
  await choose('Атрибут фильтра',column);
  if(column==='enabled')await choose('Значение фильтра',value);else await enter('input[aria-label="Значение фильтра"]',value);
  await until('Array.from(document.querySelectorAll('+JSON.stringify(modal+' button')+')).some(e=>e.textContent.includes("Применить фильтр к карте")&&!e.disabled)','filter apply enabled');
  if(column==='enabled')await screenshot('query-group-shared-filter-ru');
  await clickText(modal+' button','Применить фильтр к карте');await close();
 }
 await send('Page.enable');await send('Runtime.enable');await viewport(1440,900);
 await navigate('/studio?project=query-browser&workspace=map&lang=ru');
 await until('!!document.querySelector(".tree-create")','project layer tree');
 await clickText('.tree-create button','Группа');await until('!!document.querySelector('+JSON.stringify(modal)+')','create group');
 await until('!!document.querySelector('+JSON.stringify('select[aria-label="Общий источник запроса"] option[value="source"]')+')','catalog source loaded');
 await enter('input[aria-label="Название узла"]','Совместный запрос');await choose('Общий источник запроса','source');
 await screenshot('query-group-create-ru');await ready();await clickText(modal+' .structure-footer button','Создать группу');await close();
 await until('!!document.querySelector("[data-node-id=group]")','actual persisted group');
 assert.equal((await read()).nodes[0].query_source_id,'source');
 await menu('Настройки группы Совместный запрос');await clickText(modal+' summary','Общий запрос');await filter('enabled','true');
 assert.deepEqual((await read()).nodes[0].filter,{op:'eq',column:'enabled',value:true});
 for(const title of ['Класс A','Класс B']){
   await click('button[aria-label="Добавить слой в Совместный запрос"]');await until('!!document.querySelector('+JSON.stringify(modal)+')','add inherited layer');
   assert.ok(await evaluate('!document.querySelector('+JSON.stringify('select[aria-label="Источник слоя"]')+') && document.querySelector('+JSON.stringify(modal)+')?.textContent.includes("Наследуется источник группы")'));
   await enter('input[aria-label="Название узла"]',title);await ready();await screenshot('query-group-inherited-ru');await clickText(modal+' .structure-footer button','Добавить слой');await close();
   await until('Array.from(document.querySelectorAll(".layer-name")).some(e=>e.textContent.includes('+JSON.stringify(title)+'))','child visible');
 }
 const children=(await read()).nodes[0].children;assert.deepEqual(children.map(c=>c.source_id),['source','source']);
 for(const [child,category] of [[children[0],'red'],[children[1],'blue']]){
   await menu('Настройки слоя '+child.title);await clickText(modal+' summary','Фильтр объектов');await filter('category',category);
 }
 assert.deepEqual((await read()).nodes[0].children.map(c=>c.filter.value),['red','blue']);
 // Manual text editing is opt-in. A typed, parameterized filter replaces
 // the saved AST only after the actual metadata validation and Apply.
 await menu('Настройки группы Совместный запрос');await clickText(modal+' summary','Общий запрос');
 await until('Array.from(document.querySelectorAll('+JSON.stringify(modal+' button')+')).some(e=>e.textContent.includes("SQL-WHERE вручную"))','manual editor available');
 await clickText(modal+' button','SQL-WHERE вручную');
 const beforeManual=await read();
 await clickText('.manual-query-source summary','Контракт источника и поля');
 await until('document.querySelector(".manual-query-source")?.textContent.includes("map_tile_test.query_group") && document.querySelector(".manual-query-source")?.textContent.includes("EPSG:3857")','actual registered geometry/CRS and typed fields');
 assert.ok(await evaluate('Array.from(document.querySelectorAll(".manual-query-source .source-attributes li")).some(li=>li.textContent.includes("enabled")&&li.textContent.includes("boolean"))'));
 await click('button[aria-label="Вставить имя поля id"]');
 assert.ok(await evaluate(`document.querySelector(".manual-query-editor textarea").value.includes('"id"')`));
 await enter('textarea[aria-label="SQL-WHERE вручную"]',"SELECT * FROM map_tile_test.query_group q JOIN map_tile_test.query_group q2 ON q.id=q2.id");
 await clickText(modal+' button','Проверить SQL-WHERE');
 await until('!!document.querySelector('+JSON.stringify(modal+' [role="alert"]')+')','unsupported raw JOIN visibly rejected');
 assert.deepEqual(await read(),beforeManual,'rejected SQL must not mutate saved styles or filters');
 await enter('textarea[aria-label="SQL-WHERE вручную"]',"WITH q AS (SELECT * FROM map_tile_test.query_group WHERE enabled = true) SELECT * FROM q WHERE id IN ('a','b')");
 // Hold the real HTTP request at the browser transport, without replacing
 // its request or response. While validation is in flight, input and apply
 // must be blocked. On release the real server performs metadata validation.
 await send('Fetch.enable',{patterns:[{urlPattern:'*/manual-query/validate',requestStage:'Request'}]});
 await clickText(modal+' button','Проверить SQL-WHERE');
 const held=await waitFor(()=>pausedValidation,'actual validation HTTP request in flight');
 assert.equal(held.request.method,'POST');
 assert.equal(JSON.parse(held.request.postData).source_alias,'source');
 assert.equal(await evaluate('document.querySelector(".manual-query-editor textarea").disabled'),true);
 assert.equal(await evaluate('document.querySelector(".manual-query-editor button.primary").disabled'),true);
 assert.deepEqual(await read(),beforeManual,'pending validation cannot mutate saved draft');
 await send('Fetch.continueRequest',{requestId:held.requestId});
 await send('Fetch.disable');
 await until('document.querySelector(".manual-query-editor")?.textContent.includes("Проверено. Исходный SQL не выполнялся.")','backend SQL-WHERE validation');
 // A valid result may never authorize a subsequently edited SQL text.
 await enter('textarea[aria-label="SQL-WHERE вручную"]',"SELECT * FROM map_tile_test.query_group WHERE score >= 1");
 assert.equal(await evaluate('document.querySelector(".manual-query-editor button.primary").disabled'),true);
 assert.ok(!(await evaluate('document.querySelector(".manual-query-editor")?.textContent.includes("Проверено. Исходный SQL не выполнялся.")')));
 assert.deepEqual(await read(),beforeManual,'editing a validated result cannot mutate saved style');
 await enter('textarea[aria-label="SQL-WHERE вручную"]',"WITH q AS (SELECT * FROM map_tile_test.query_group WHERE enabled = true) SELECT * FROM q WHERE id IN ('a','b')");
 await clickText(modal+' button','Проверить SQL-WHERE');
 await until('document.querySelector(".manual-query-editor")?.textContent.includes("Проверено. Исходный SQL не выполнялся.")','second actual validation required');
 await screenshot('query-group-manual-query-ru');
 await clickText(modal+' .manual-query-editor button','Применить фильтр к карте');await close();
 assert.deepEqual((await read()).nodes[0].children,beforeManual.nodes[0].children,'manual SQL edit preserves user-defined child styles and inherited source bindings');
 assert.deepEqual((await read()).nodes[0].filter,{op:'and',children:[{op:'eq',column:'enabled',value:true},{op:'or',children:[{op:'eq',column:'id',value:'a'},{op:'eq',column:'id',value:'b'}]}]});
 await until('!!document.querySelector('+JSON.stringify('[data-node-id="group"] svg[aria-label="Группа запроса"]')+')','query icon');
 await screenshot('query-group-map-ru');
 await choose('Язык интерфейса','en');await until('document.documentElement.lang==="en"','English');
 await viewport(390,844);await until('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1','mobile no horizontal overflow');
 await click('#mobileToggle');await until('document.querySelector("#studio-dock-left")?.classList.contains("drawer-open")','mobile layer drawer open');
 await until('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1','mobile drawer no horizontal overflow');
 await screenshot('query-group-mobile-en');
 console.log('QUERY GROUP BROWSER PASS: group creation, empty group typed filter, inherited two layers and individual filters, RU/EN and compact mobile');
} catch(error){console.error(stderr);throw error;}
finally {
 socket?.close();
 // Chromium writes profiles during shutdown; wait for its process/stdio to
 // close before deleting the private test fixture, and retry transient races.
 if(child.exitCode===null&&child.signalCode===null){
  const closed=new Promise(resolve=>{child.once('close',resolve);child.kill();});
  const timer=setTimeout(()=>{if(child.exitCode===null&&child.signalCode===null)child.kill('SIGKILL');},3000);
  try{await closed;}finally{clearTimeout(timer);}
 }
 await rm(profile,{recursive:true,force:true,maxRetries:8,retryDelay:150});
}
