// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome){console.log('STUDIO GUIDE BROWSER SKIPPED: no system Chromium/Chrome');process.exit(0);}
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

 diagnose=async()=>{console.error('Visible failure:',await evaluate('Array.from(document.querySelectorAll("dialog[open] [role=alert],dialog[open] .warning-text,.project-notice-bar")).map(e=>e.textContent).join(" | ").slice(0,1500)'));await screenshot('workspace-failure');};
 const noOverflow='document.documentElement.scrollWidth<=document.documentElement.clientWidth+1';
 const mapRendered='!!document.querySelector("#tileStatus")?.textContent.match(/PNG · [1-9][0-9]* получено/) && !document.querySelector(".map-tile-error")';
 const nav=label=>clickText('.workspace-nav>button',label);
 const choose=(label,value)=>evaluate(`(()=>{const label=${JSON.stringify(label)},value=${JSON.stringify(value)};const e=Array.from(document.querySelectorAll('select')).find(e=>e.getAttribute('aria-label')===label);if(e){e.value=value;e.dispatchEvent(new Event('change',{bubbles:true}));return true;}const group=Array.from(document.querySelectorAll('[role=group],[role=radiogroup]')).find(el=>el.getAttribute('aria-label')===label);const labels={zoom:['Zoom (z)','Приближение (z)'],scale:['Scale (1:N)','Масштаб (1:N)']};const target=group&&Array.from(group.querySelectorAll('button,[role=radio]')).find(el=>labels[value]?.includes(el.textContent.trim()));if(!target)throw Error('missing control '+label+' '+value);target.click();return true;})()`);
 const project='workspace-ui-fixture',projectPath='/api/projects/'+project;
 const readProject=()=>evaluate("fetch("+JSON.stringify(projectPath)+").then(r=>r.json()).then(r=>r.active)");
 const projectNode=(nodes,title)=>{for(const n of nodes){if(n.title===title)return n;if(n.kind==='group'){const hit=projectNode(n.children,title);if(hit)return hit;}}return null;};
 const rootNode=title=>evaluate(`Array.from(document.querySelectorAll('[data-node-id]')).find(e=>e.textContent.includes(${JSON.stringify(title)}))?.getAttribute('data-node-id')`);
 const modal='dialog.focused-node-modal[open]';
 const readyCreate=()=>until('document.querySelector('+JSON.stringify(modal+' .structure-footer button.primary')+')?.disabled===false','node create enabled after inputs');
 const countPuts=()=>evaluate('window.__workspacePuts?.length??0');
 const checkPut=async before=>{const result=await waitFor(()=>evaluate('window.__workspacePuts?.slice('+before+').find(p=>p.done)'),'actual project PUT response');assert.equal(result.status,200,'native project PUT rejected: '+(result.error??''));};
 const openRight=async label=>{await click('button[aria-label='+JSON.stringify(label)+']');await until('!!document.querySelector(".tree-context-menu")','actual context menu');};
 async function rect(selector){return await evaluate(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});if(!e)throw Error('missing '+${JSON.stringify(selector)});e.scrollIntoView({block:'nearest'});const r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};})()`);}
 async function rightClick(selector){const p=await rect(selector);await send('Input.dispatchMouseEvent',{type:'mousePressed',x:p.x,y:p.y,button:'right',buttons:2,clickCount:1});await send('Input.dispatchMouseEvent',{type:'mouseReleased',x:p.x,y:p.y,button:'right',buttons:0,clickCount:1});}
 async function dragNode(from,to){
  const a=await rect(from),b=await rect(to);dragData=null;await send('Input.setInterceptDrags',{enabled:true});
  await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:a.x,y:a.y,button:'none'});
  await send('Input.dispatchMouseEvent',{type:'mousePressed',x:a.x,y:a.y,button:'left',buttons:1,clickCount:1});
  await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:a.x+15,y:a.y+12,button:'left',buttons:1});
  await waitFor(()=>dragData,'native browser drag intercepted');
  await send('Input.dispatchDragEvent',{type:'dragEnter',x:b.x,y:b.y,data:dragData});
  await send('Input.dispatchDragEvent',{type:'dragOver',x:b.x,y:b.y,data:dragData});
  await send('Input.dispatchDragEvent',{type:'drop',x:b.x,y:b.y,data:dragData});
  await send('Input.dispatchMouseEvent',{type:'mouseReleased',x:b.x,y:b.y,button:'left',buttons:0,clickCount:1});
  await send('Input.setInterceptDrags',{enabled:false});
 }
 await send('Page.enable');await send('Runtime.enable');

 await viewport(1440,900);
 await navigate('/studio?workspace=settings');
 await until('!!document.querySelector(".studio-language")','initial language from browser');
 assert.equal(await evaluate('document.documentElement.lang'),await evaluate('navigator.language.toLowerCase().startsWith("ru")?"ru":"en"'));
 assert.equal(await evaluate("localStorage.getItem('map-tile-gpu.language')"),null);
 await evaluate('(()=>{const e=document.querySelector(".studio-language");e.value="ru";e.dispatchEvent(new Event("change",{bubbles:true}));return true;})()');
 await until('document.documentElement.lang==="ru" && localStorage.getItem("map-tile-gpu.language")==="ru"','explicit Russian preference');
 // The picker renders its create control disabled while /api/projects is
 // pending. A DOM click on a disabled button is silently ignored. Acquire
 // and click the enabled control in one browser operation, then wait for
 // the real form rather than assuming React committed it synchronously.
 await waitFor(()=>evaluate(`(()=>{const b=document.querySelector('.data-workspace button[aria-label="Создать проект"]');if(!b||b.disabled)return false;b.click();return true;})()`),'enabled project creation button');
 await until('!!document.querySelector(".project-form input[aria-label=\\"Название проекта\\"]")','project creation form');
 await enter('input[aria-label="Название проекта"]','Проверка студии');
 assert.equal(await evaluate(`document.querySelector('input[aria-label="Идентификатор проекта"]')?.value`),'proverka-studii','project ID is generated from Russian title before user override');
 await enter('input[aria-label="Идентификатор проекта"]','bad/id');
 assert.ok(await evaluate('document.querySelector(\'input[aria-label="Идентификатор проекта"]\').validity.patternMismatch'),'native HTML pattern rejects an invalid project identifier');
 await enter('input[aria-label="Идентификатор проекта"]',project);
 assert.ok(await evaluate('document.querySelector(\'input[aria-label="Идентификатор проекта"]\').checkValidity()'),'native HTML pattern accepts a hyphenated project identifier');
 await clickText('.project-form button','Создать и открыть');
 await until('new URLSearchParams(location.search).get("project")==='+JSON.stringify(project)+' && !!document.querySelector(".settings-workspace")','real project activated');
 await nav('Данные');
 const original=await readProject(),source=original.sources.find(s=>s.kind==='configured'&&s.layer_id==='places')??original.sources[0];
 assert.ok(source,'configured native source');
 await until('!!document.querySelector(".data-structure .structure-node")','source list');
 await clickText('.data-structure .structure-node',source.id);
 await until('document.querySelector(".data-source-info")?.textContent.includes("map_tile_test.places") && document.querySelector(".source-attributes")?.textContent.includes("id")','actual PostGIS metadata and scalar fields');
 assert.ok(await evaluate('!document.querySelector(".source-attributes")?.textContent.includes("geom")'));
 assert.ok(await evaluate(noOverflow+' && document.querySelector(".data-workspace").scrollWidth<=document.querySelector(".data-workspace").clientWidth+1'));
 await screenshot('workspace-data-desktop');
 await nav('Настройки');
 const sceneCapability=await evaluate('fetch('+JSON.stringify(projectPath+'/healthz')+').then(r=>r.json()).then(h=>h.oblique3d===true)');
 assert.deepEqual(await evaluate('Array.from(document.querySelectorAll(".workspace-nav > button")).map(b=>b.textContent.trim())'),['Настройки','Данные','Карта','Атлас',...(sceneCapability?['3D-тайлы']:[])]);
 if(sceneCapability){
  await nav('3D-тайлы');
  await until('!!document.querySelector(".oblique-controls summary") && Array.from(document.querySelectorAll(".map-output-switch > button")).map(b=>b.textContent.trim()).join("|")==="3D PNG|Live 3D"','two independent 3D display modes');
  await nav('Настройки');
 }
 await until('!!document.querySelector(".connections-panel") && !!document.querySelector(".settings-style")','actual Settings connections and styling');
 assert.ok(await evaluate('!!document.querySelector(".mobile-project-status button[aria-label]")'),'mobile save is explicitly named, not an extra workspace tab');
 await screenshot('workspace-settings-desktop');
 await clickText('.data-advanced summary','Настройки проекта');
 assert.ok(await evaluate('document.querySelector(".renderer-active")?.textContent.includes("Активный: CPU") && document.querySelector(\'select[aria-label="Рендерер"] option[value="gpu"]\')?.disabled'),'actual CPU status, unavailable GPU not selectable');
 await evaluate('document.querySelector(".data-project-settings").scrollIntoView({block:"start"});true');
 await screenshot('workspace-renderer-cpu-desktop');
 await clickText('.data-advanced summary','Настройки проекта');

 await nav('Карта');
 await until('!!document.querySelector(".workspace-map .tree-create")','map hierarchy');
 await evaluate(`(()=>{window.__workspacePuts=[];const original=window.fetch;window.fetch=async (input,init)=>{const entry=String(input)===${JSON.stringify(projectPath)}&&init?.method==='PUT'?{}:null;if(entry)window.__workspacePuts.push(entry);const response=await original(input,init);if(entry){entry.status=response.status;entry.done=true;if(!response.ok)entry.error=(await response.clone().text()).slice(0,200);}if(String(input)===${JSON.stringify(projectPath+'/layers')}&&window.__workspaceHoldLayers){window.__workspaceHoldLayers=false;window.__workspaceLayersHeld=true;await new Promise(resolve=>{window.__workspaceReleaseLayers=resolve;});}return response;};return true;})()`);
 assert.ok(await evaluate('!document.querySelector(".workspace-map select[aria-label=\\"Режим карты\\"]") && !document.querySelector(".workspace-map .project-picker")'));
 async function createGroup(name){await clickText('.tree-create button','Группа');await until('!!document.querySelector('+JSON.stringify(modal)+')','group form');await enter('input[aria-label="Название узла"]',name);await readyCreate();const before=await countPuts();await clickText(modal+' .structure-footer button','Создать группу');await checkPut(before);await until('Array.from(document.querySelectorAll(".tree-group-name")).some(e=>e.textContent.includes('+JSON.stringify(name)+')) && !document.querySelector('+JSON.stringify(modal)+')','group created');}
 await createGroup('Группа A');await createGroup('Группа B');
 await click('button[aria-label="Добавить слой в Группа A"]');
 await until('!!document.querySelector('+JSON.stringify(modal)+')','group layer create form');
 await until('!!document.querySelector('+JSON.stringify('select[aria-label="Источник слоя"] option[value="'+source.id+'"]')+')','source options loaded');
 await choose('Источник слоя',source.id);
 await enter('input[aria-label="Название узла"]','Точки проверка');
 await readyCreate();{const before=await countPuts();await clickText(modal+' .structure-footer button','Добавить слой');await checkPut(before);}
 await until('Array.from(document.querySelectorAll(".layer-name")).some(e=>e.textContent.includes("Точки проверка")) && !document.querySelector('+JSON.stringify(modal)+')','layer in actual project');
 let saved=await readProject(),groupA=projectNode(saved.nodes,'Группа A'),groupB=projectNode(saved.nodes,'Группа B'),leaf=projectNode(saved.nodes,'Точки проверка');
 assert.ok(groupA.children.some(n=>n.id===leaf.id)&&leaf.source_id===source.id);
 // A closed group retains its membership, but search must reveal the leaf
 // without losing the saved collapse state. Clearing search re-collapses it.
 const groupToggle='[data-node-id="'+groupA.id+'"] .tree-group-name', leafRow='[data-node-id="'+leaf.id+'"]';
 await click(groupToggle);
 await until('document.querySelector('+JSON.stringify(groupToggle)+')?.getAttribute("aria-expanded")==="false" && !document.querySelector('+JSON.stringify(leafRow)+')','collapsed group hides child');
 await enter('input[aria-label="Поиск слоёв"]','Точки проверка');
 await until('document.querySelector('+JSON.stringify(groupToggle)+')?.getAttribute("aria-expanded")==="true" && !!document.querySelector('+JSON.stringify(leafRow)+')','search reveals collapsed child');
 await enter('input[aria-label="Поиск слоёв"]','');
 await until('document.querySelector('+JSON.stringify(groupToggle)+')?.getAttribute("aria-expanded")==="false" && !document.querySelector('+JSON.stringify(leafRow)+')','search clear restores collapse');
 await click(groupToggle);
 await until('document.querySelector('+JSON.stringify(groupToggle)+')?.getAttribute("aria-expanded")==="true" && !!document.querySelector('+JSON.stringify(leafRow)+')','group reopens with child');
 await until('document.querySelector(".selected-title h2")?.textContent==="Точки проверка" && Array.from(document.querySelectorAll(".style-editor .block-heading")).some(e=>e.textContent.includes("Точки")) && !Array.from(document.querySelectorAll(".style-editor .block-heading")).some(e=>/Полигоны|Линии и границы/.test(e.textContent))','authoritative POINT metadata scopes styling');
 // Actual configured source starts at z15, but authorized dynamic
 // PostGIS source editing permits z0–22 without dropping source predicates.
 assert.equal(leaf.min_zoom,15);
 const tileZ=14,tileN=2**tileZ,tileX=Math.floor((37.6+180)/360*tileN),tileY=Math.floor((1-Math.asinh(Math.tan(55.7*Math.PI/180))/Math.PI)/2*tileN);
 const visibilityTile=()=>evaluate(`fetch(${JSON.stringify(projectPath+'/tiles/'+leaf.id+'/'+tileZ+'/'+tileX+'/'+tileY+'.png?renderer=cpu')},{cache:'no-store'}).then(r=>r.blob()).then(async blob=>{const img=await createImageBitmap(blob),canvas=new OffscreenCanvas(256,256),ctx=canvas.getContext('2d');ctx.drawImage(img,0,0);img.close();return ctx.getImageData(0,0,256,256).data.some((v,i)=>i%4===3&&v>0);})`);
 assert.equal(await visibilityTile(),false,'original z15 default hides z14');
 await clickText('.selected-layer-actions button','Свойства');
 await until('!!document.querySelector('+JSON.stringify(modal+' select[aria-label="Единица видимости"]')+')','single visibility editor');
 assert.equal(leaf.max_scale_denominator,1000000000,'legacy constraints both stored before editing');
 assert.equal(await evaluate('document.querySelector('+JSON.stringify(modal+' select[aria-label="Единица видимости"]')+')?.value'),'legacy');
 assert.ok(await evaluate('!document.querySelector('+JSON.stringify(modal+' .node-zoom-controls')+') && !!document.querySelector('+JSON.stringify(modal+' .visibility-legacy')+')'),'legacy intersection only, no duplicate controls');
 await screenshot('workspace-visibility-legacy-ru');
 await clickText(modal+' .structure-footer button','Отмена');
 await until('!document.querySelector('+JSON.stringify(modal)+')','legacy inspect closed without change');
 let legacy=projectNode((await readProject()).nodes,'Точки проверка');assert.equal(legacy.min_zoom,15);assert.equal(legacy.max_scale_denominator,1000000000);
 await clickText('.selected-layer-actions button','Свойства');
 await until('!!document.querySelector('+JSON.stringify(modal+' select[aria-label="Единица видимости"]')+')','legacy mode reopened');
 await choose('Единица видимости','zoom');
 await until('document.querySelectorAll('+JSON.stringify(modal+' .node-zoom-controls select')+').length===2','single zoom range pair');
 assert.ok(dialogMessages.some(m=>m.includes("Сохранённое ограничение 1:N будет снято")),'explicit legacy conversion confirmation');
 assert.ok(await evaluate('Array.from(document.querySelectorAll('+JSON.stringify(modal+' select[aria-label="Минимальное приближение"] option')+')).some(o=>o.value==="0")'));
 assert.ok(await evaluate('!document.querySelector('+JSON.stringify(modal+' .scale-pair')+') && !document.querySelector('+JSON.stringify(modal+' .node-visibility')+')?.textContent.includes("Ограничение источника")'));
 await choose('Минимальное приближение','0');
 await screenshot('workspace-visibility-compact-ru');
 await viewport(390,844);assert.ok(await evaluate(noOverflow));await screenshot('workspace-visibility-compact-mobile');
 await viewport(1440,900);
 await readyCreate();await clickText(modal+' .structure-footer button','Сохранить изменения');
 await until('!document.querySelector('+JSON.stringify(modal)+')','editable zoom saved');
 legacy=projectNode((await readProject()).nodes,'Точки проверка');assert.equal(legacy.min_zoom,0);assert.equal(legacy.max_scale_denominator,undefined);
 assert.equal(await visibilityTile(),true,'real PostGIS z14 pixel after widening');
 await rightClick('[data-node-id="'+groupA.id+'"]');await until('!!document.querySelector(".tree-context-menu")','group context');
 await clickText('.tree-context-menu button','Переименовать / свойства');
 await until('!!document.querySelector('+JSON.stringify(modal+' .node-zoom-controls')+')','group visibility controls');
 await choose('Минимальное приближение','15');
 await readyCreate();await clickText(modal+' .structure-footer button','Сохранить изменения');
 await until('!document.querySelector('+JSON.stringify(modal)+')','group visibility saved');
 assert.equal(projectNode((await readProject()).nodes,'Группа A').min_zoom,15);
 assert.equal(await visibilityTile(),false,'inherited group z15 still hides child at z14');
 await rightClick('[data-node-id="'+groupA.id+'"]');await until('!!document.querySelector(".tree-context-menu")','group context reset');
 await clickText('.tree-context-menu button','Переименовать / свойства');
 await until('!!document.querySelector('+JSON.stringify(modal+' .node-zoom-controls')+')','group visibility reset');
 await choose('Минимальное приближение','0');
 await readyCreate();await clickText(modal+' .structure-footer button','Сохранить изменения');
 await until('!document.querySelector('+JSON.stringify(modal)+')','group restored');
 assert.equal(await visibilityTile(),true,'group cleared, actual PostGIS visible');
 await click('[data-node-id="'+leaf.id+'"] .layer-name');
 console.log('VISIBILITY PASS: legacy intersection preserved until explicit confirmation; real source widened z15–22 to z0–22, native z14 pixel, group zoom gate and one control on mobile.');
 await until(mapRendered,'native map fully rendered before context screenshot');
 await until('Array.from(document.querySelectorAll(".style-editor label")).some(e=>e.textContent.includes("Автоматический символ по классу"))','neutral automatic symbol label in native point editor');
 assert.ok(await evaluate('!Array.from(document.querySelectorAll(".style-editor label")).some(e=>/гражданск|топографическ/i.test(e.textContent))'));
 await screenshot('workspace-neutral-symbol-ru');


 // Actual right-button event must open app menu, never browser context menu.
 await rightClick('[data-node-id="'+leaf.id+'"] .layer-name');
 await until('!!document.querySelector(".tree-context-menu")','right click tree action menu');
 assert.ok(await evaluate('Array.from(document.querySelectorAll(".tree-context-menu [role=menuitem]")).some(e=>e.textContent.includes("Удалить"))'));
 await screenshot('workspace-tree-context-desktop');
 await clickText('.tree-context-menu button','Переименовать');
 await until('!!document.querySelector('+JSON.stringify(modal)+')','rename dialog');
 await enter('input[aria-label="Название выбранного узла"]','Точки региона');
 // Inputs and project metadata load asynchronously. A disabled primary
 // button ignores DOM click; wait for its real enabled state and verify PUT.
 await readyCreate();{const before=await countPuts();await clickText(modal+' .structure-footer button','Сохранить изменения');await checkPut(before);}
 await until('Array.from(document.querySelectorAll(".layer-name")).some(e=>e.textContent.includes("Точки региона")) && !document.querySelector('+JSON.stringify(modal)+')','rename persisted');
 assert.equal(projectNode((await readProject()).nodes,'Точки региона')?.id,leaf.id,'native project rename persisted without replacing identity');
 assert.ok(await evaluate('document.querySelector(".selected-title h2")?.textContent==="Точки региона"'),'renamed layer remains selected');
 await dragNode('[data-node-id="'+leaf.id+'"] .tree-grip','[data-node-id="'+groupB.id+'"]');
 await until('document.querySelector('+JSON.stringify('[data-node-id="'+groupB.id+'"]')+')?.parentElement.querySelector('+JSON.stringify('[data-node-id="'+leaf.id+'"]')+')!==null','cross-group drag draft');
 assert.ok(await evaluate('document.querySelector(".studio-project-title .pending")?.textContent.includes("Не сохранено")'));
 await choose('Язык интерфейса','en');
 await until('document.documentElement.lang==="en" && document.querySelector(".studio-project-title .pending")?.textContent.includes("Unsaved")','language switches without losing the dragged draft');
 assert.ok(await evaluate('document.querySelector('+JSON.stringify('[data-node-id="'+groupB.id+'"]')+')?.parentElement.querySelector('+JSON.stringify('[data-node-id="'+leaf.id+'"]')+')!==null'));
 await click('[data-node-id="'+leaf.id+'"] .layer-name');
 await until('Array.from(document.querySelectorAll(".style-editor label")).some(e=>e.textContent.includes("Automatic symbol by feature class"))','neutral automatic symbol label in English native point editor');
 assert.ok(await evaluate('!Array.from(document.querySelectorAll(".style-editor label")).some(e=>/civilian|topographic/i.test(e.textContent))'));
 await screenshot('workspace-neutral-symbol-en');
 await screenshot('workspace-map-english-unsaved');
 await click('button[aria-label="Save project settings"]');
 await until('document.querySelector(".studio-project-title .pending")===null','English project save completed');
 await clickText('.selected-layer-actions button','Properties');
 await until('!!document.querySelector('+JSON.stringify(modal+' select[aria-label="Minimum zoom"]')+')','English zoom controls');
 assert.ok(await evaluate('document.querySelector('+JSON.stringify(modal+' .node-visibility')+')?.textContent.includes("Visibility") && !document.querySelector('+JSON.stringify(modal+' .scale-pair')+')'));
 await choose('Visibility unit','scale');
 await until('!!document.querySelector('+JSON.stringify(modal+' .scale-pair')+') && !document.querySelector('+JSON.stringify(modal+' select[aria-label="Minimum zoom"]')+')','one exact 1:N pair replaces zoom controls');
 await enter('input[aria-label="Boundary zooming in"]','25000');
 await enter('input[aria-label="Boundary zooming out"]','100000');
 await screenshot('workspace-visibility-scale-en');
 await evaluate('window.__workspaceLayersHeld=false;window.__workspaceHoldLayers=true;true');
 await readyCreate();await clickText(modal+' .structure-footer button','Save changes');
 await until('window.__workspaceLayersHeld===true','delayed real layer refresh after successful save');
 assert.ok(await evaluate('!!document.querySelector('+JSON.stringify(modal)+') && document.querySelector('+JSON.stringify(modal+' .structure-footer button.primary')+')?.disabled===true'),'keep the editor saving until the authoritative layer list is ready');
 await evaluate('window.__workspaceReleaseLayers();true');
 await until('!document.querySelector('+JSON.stringify(modal)+') && Array.from(document.querySelectorAll(".selected-layer-actions button")).some(e=>e.textContent.includes("Properties")&&!e.disabled)','exact scale saved and selected inspector ready');
 let scaleNode=projectNode((await readProject()).nodes,'Точки региона');
 assert.equal(scaleNode.min_scale_denominator,25000);assert.equal(scaleNode.max_scale_denominator,100000);assert.equal(scaleNode.min_zoom,0);assert.equal(scaleNode.max_zoom,22);
 await clickText('.selected-layer-actions button','Properties');
 await until(`(()=>{const modal=document.querySelector(${JSON.stringify(modal)});if(!modal?.querySelector('.scale-pair'))return false;const select=modal.querySelector('select[aria-label="Visibility unit"]');if(select)return select.value==='scale';const group=modal.querySelector('[aria-label="Visibility unit"]');return !!group&&Array.from(group.querySelectorAll('button[aria-pressed=true],[role=radio][aria-checked=true]')).some(el=>el.textContent.trim()==='Scale (1:N)');})()`,'exact scale persisted after reopen');
 await choose('Visibility unit','zoom');
 await until('!!document.querySelector('+JSON.stringify(modal+' select[aria-label="Minimum zoom"]')+')','explicit switch back to zoom');
 assert.ok(dialogMessages.some(m=>m.includes("saved 1:N limit will be removed")));
 await readyCreate();await clickText(modal+' .structure-footer button','Save changes');
 await until('!document.querySelector('+JSON.stringify(modal)+')','single zoom mode saved');
 scaleNode=projectNode((await readProject()).nodes,'Точки региона');assert.equal(scaleNode.min_scale_denominator,undefined);assert.equal(scaleNode.max_scale_denominator,undefined);
 await choose('Interface language','ru');
 await until('document.documentElement.lang==="ru"','Russian restored without reloading');
 saved=await readProject();assert.ok(projectNode(saved.nodes,'Группа B').children.some(n=>n.id===leaf.id));
 const z=14,n=2**z,lon=37.6,lat=55.7,x=Math.floor((lon+180)/360*n),y=Math.floor((1-Math.asinh(Math.tan(lat*Math.PI/180))/Math.PI)/2*n);
 const tilePath=projectPath+'/tiles/'+leaf.id+'/'+z+'/'+x+'/'+y+'.png?renderer=cpu';
 async function digest(path=tilePath){return evaluate(`fetch(${JSON.stringify(path)},{cache:'no-store'}).then(async r=>{if(!r.ok||!r.headers.get('content-type')?.includes('image/png'))throw Error('native PNG unavailable');return Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',await r.arrayBuffer()))).map(n=>n.toString(16).padStart(2,'0')).join('')})`);}
 const before=await digest();
 await click('[data-node-id="'+leaf.id+'"] .layer-name');
 await clickText('.selected-layer-actions button','Фильтр');
 await until('!!document.querySelector(".filter-tree-condition")','real typed filter builder');
 assert.ok(await evaluate('!document.querySelector(\'.focused-node-modal input[aria-label="Название выбранного узла"]\') && !document.querySelector(\'.focused-node-modal select[aria-label="Переместить узел"]\') && document.querySelector(".focused-node-modal .structure-footer .primary").textContent.includes("Применить фильтр")'),'focused filter only, persistent apply');
 await choose('Атрибут фильтра','id');await enter('input[aria-label="Значение фильтра"]','B');
 await click('button[aria-label="Добавить условие"]');
 await choose('Логика группы','or');
 await choose('Атрибут фильтра 2','id');await enter('input[aria-label="Значение фильтра 2"]','C');
 await screenshot('workspace-filter-nodes-desktop');
 assert.ok(await evaluate(`document.querySelector('.focused-node-modal [role=status]')?.textContent.includes("Изменения условий не применены.")`),'unapplied typed filter is clearly visible before commit');
 await clickText(modal+' button','Применить фильтр к карте');
 await until('!document.querySelector('+JSON.stringify(modal)+')','actual active filter applied');
 await until('document.querySelector(".selected-title h2")?.textContent==="Точки региона"','filtered layer remains selected');
 saved=await readProject();const filtered=projectNode(saved.nodes,'Точки региона');
 assert.equal(filtered.filter.op,'or');assert.deepEqual(filtered.filter.children.map(c=>c.value),['B','C']);
 assert.notEqual(await digest(),before,'native PNG changes when filter excludes A');
 await openRight('Настройки слоя Точки региона');await clickText('.tree-context-menu button','Создать копию');
 await until('Array.from(document.querySelectorAll(".layer-name")).some(e=>e.textContent.includes("Точки региона — копия"))','duplicate layer persisted');
 saved=await readProject();const duplicate=projectNode(saved.nodes,'Точки региона — копия');assert.equal(duplicate.source_id,source.id);
 await openRight('Настройки слоя Точки региона — копия');await clickText('.tree-context-menu button','Удалить слой');
 await until('!Array.from(document.querySelectorAll(".layer-name")).some(e=>e.textContent.includes("Точки региона — копия"))','duplicate deleted after explicit confirm');
 saved=await readProject();assert.ok(!projectNode(saved.nodes,'Точки региона — копия'));assert.deepEqual(saved.sources,original.sources,'layer deletion never deletes data source');
 await click('button[aria-label="Добавить слой в Группа A"]');
 await until('!!document.querySelector('+JSON.stringify(modal)+')','create disposable child of group A');
 await until('!!document.querySelector('+JSON.stringify('select[aria-label="Источник слоя"] option[value="'+source.id+'"]')+')','source options loaded for disposable child');
 await choose('Источник слоя',source.id);
 await enter('input[aria-label="Название узла"]','Временный слой');
 await readyCreate();{const before=await countPuts();await clickText(modal+' .structure-footer button','Добавить слой');await checkPut(before);}
 await until('Array.from(document.querySelectorAll(".layer-name")).some(e=>e.textContent.includes("Временный слой")) && !document.querySelector('+JSON.stringify(modal)+')','disposable child created');
 await openRight('Настройки группы Группа A');await clickText('.tree-context-menu button','Удалить группу');
 await until('!Array.from(document.querySelectorAll(".tree-group-name")).some(e=>e.textContent.includes("Группа A"))','group and child deleted');
 assert.ok(dialogMessages.some(m=>m.includes("Группа A")&&m.includes("слоёв: 1")&&m.includes("Источники и файлы останутся")),'explicit group child deletion confirmed');
 saved=await readProject();assert.ok(!projectNode(saved.nodes,'Временный слой'));assert.deepEqual(saved.sources,original.sources);

 await navigate('/studio?project='+project);
 await until('Array.from(document.querySelectorAll(".layer-name")).some(e=>e.textContent.includes("Точки региона"))','reloaded map');
 assert.ok(await evaluate('document.querySelector('+JSON.stringify('[data-node-id="'+groupB.id+'"]')+')?.parentElement.querySelector('+JSON.stringify('[data-node-id="'+leaf.id+'"]')+')!==null'));
 await until(mapRendered,'native map fully rendered for screenshot');
 await screenshot('workspace-map-desktop');
 await nav('Атлас');await until('!!document.querySelector(".workspace-export .sheet-panel")','separate export workspace');
 assert.ok(await evaluate('!document.querySelector(".workspace-export .left-dock")&&!document.querySelector(".workspace-export .style-editor")&&!document.querySelector("#exportWms")'));
 await screenshot('workspace-export-desktop');
 await viewport(390,844);
 assert.ok(await evaluate(noOverflow));
 await screenshot('workspace-export-mobile');
 await nav('Данные');await until('!!document.querySelector(".data-workspace")','mobile data route');
 assert.ok(await evaluate(noOverflow+' && document.querySelector(".data-workspace").scrollWidth<=document.querySelector(".data-workspace").clientWidth+1'));
 await screenshot('workspace-data-mobile');
 await nav('Карта');
 await click('button[aria-label="Слои"]');
 await until('!!document.querySelector(".workspace-map .left-dock.drawer-open")','mobile true tree');
 assert.ok(await evaluate(noOverflow+' && document.querySelector(".tree-scroll").scrollWidth<=document.querySelector(".tree-scroll").clientWidth+1'));
 await screenshot('workspace-map-mobile');
 // A visible toolbar must never cover source attribution or map scale.
 assert.ok(await evaluate(`(()=>{const toolbar=document.querySelector('.map-mobile-bottom').getBoundingClientRect();return ['.map-attribution','.maplibregl-ctrl-scale','.map-coords'].every(sel=>{const el=document.querySelector(sel);if(!el)return true;const r=el.getBoundingClientRect();return r.bottom<=toolbar.top+1||r.top>=toolbar.bottom-1})})()`),'mobile toolbar outside map adornments');
 // Real local-authority provider configuration, dummy key only; no chat
 // request or external model invocation. Project API must never contain key.
 await viewport(1440,900);
 await navigate('/studio?project='+project);
 await click('button[aria-label="ИИ · оформление всей карты"]');
 await until('!!document.querySelector("dialog.project-ai-dialog[open] input[aria-label=\\"API-ключ ИИ\\"]")','authorized local AI settings editable');
 await choose('Провайдер ИИ','openrouter');
 await enter('input[aria-label="Модель ИИ"]','fixture-model');
 assert.equal(await evaluate(`document.querySelector('input[aria-label="Бюджет ответа"]').value`),'');
 await choose('Уровень рассуждения','high');
 await enter('input[aria-label="API-ключ ИИ"]','fixture-key-not-real');
 await clickText('.assistant-fields button','Подключить');
 await until('document.querySelector(".project-ai-dialog")?.textContent.includes("Подключение настроено.")','native local configure accepted');
 assert.ok(await evaluate("!localStorage.getItem('map-tile.ai.key.v1') && !!localStorage.getItem('map-tile.ai.preferences.v1')"));
 const autoSettings=await evaluate("fetch('/ai/settings').then(r=>r.json()).then(s=>s.configured)");
 assert.equal(autoSettings.max_tokens,null);assert.equal(autoSettings.completion_mode,'auto');assert.equal(autoSettings.reasoning_effort,'high');
 await click('.agent-panel > summary');
 await until('document.querySelector(".agent-panel")?.textContent.includes("Получатель данных:")','GIS agent refresh after configure');
 await click('.agent-panel .assistant-config-help > summary');
 await clickText('.agent-panel button','Выбрать доступные слои');
 await until('Array.from(document.querySelectorAll(".agent-panel label.checkbox-row")).some(e=>e.textContent.includes("Разрешаю передачу выбранной структуры, стилей, условий запросов"))','selected project metadata consent shown');
 await enter('.agent-panel textarea[placeholder="Проанализируй схему выбранного слоя и предложи фильтр…"]','Fixture only, do not send');
 assert.ok(await evaluate('document.querySelector(".agent-panel button.primary").disabled'));
 await clickText('.agent-panel label.checkbox-row','Разрешаю передачу выбранной структуры, стилей, условий запросов');
 assert.ok(await evaluate('!document.querySelector(".agent-panel button.primary").disabled'));
 await clickText('.agent-panel label.checkbox-row','category');
 await until('Array.from(document.querySelectorAll(".agent-panel label.checkbox-row")).some(e=>e.textContent.includes("Отдельно разрешаю отправить значения"))','separate scalar consent');
 await clickText('.agent-panel label.checkbox-row','Отдельно разрешаю отправить значения');
 await screenshot('workspace-ai-gis-consent');
 await clickText('.agent-panel button','Снять выбор');
 assert.ok(await evaluate('!Array.from(document.querySelectorAll(".agent-panel label.checkbox-row")).some(e=>e.textContent.includes("Отдельно разрешаю отправить значения"))'),'row consent reset when scope cleared');
 await click('.agent-panel > summary');

 await click('button[aria-label="Настройки ИИ"]');
 assert.ok(await evaluate('!document.querySelector(".assistant-fields label.checkbox-row")?.textContent.includes("Запомнить ключ")'));
 assert.equal(await evaluate(`document.querySelector('input[aria-label="API-ключ ИИ"]').value`),'');
 await enter('input[aria-label="Модель ИИ"]','fixture-model-renamed');
 await clickText('.assistant-fields button','Изменить');
 await until('document.querySelector(".project-ai-dialog")?.textContent.includes("Подключение настроено.")','server-held identical destination key reused');
 const reused=await evaluate("fetch('/ai/settings').then(r=>r.json())");assert.equal(reused.key_reusable,true);assert.equal(reused.configured.model,'fixture-model-renamed');assert.equal(reused.configured.reasoning_effort,'high');
 assert.ok(!JSON.stringify(reused).includes('fixture-key-not-real'),'AI key never appears in settings');
 assert.ok(!JSON.stringify(await readProject()).includes('fixture-key-not-real'),'AI key never appears in project');
 assert.ok(await evaluate("!localStorage.getItem('map-tile.ai.key.v1') && !sessionStorage.getItem('map-tile.ai.key.v1') && !!localStorage.getItem('map-tile.ai.preferences.v1')"));
 assert.equal(await evaluate("fetch('/ai/settings',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({action:'configure',router:'openai',model:'fixture',reuse_server_key:true,timeout_seconds:60,max_tokens:null,format:'json_schema',rate_limit:6,token_field:'max_completion_tokens'})}).then(r=>r.status)"),400,'cross-provider key reuse refused');
 await screenshot('workspace-ai-configured-desktop');
 // Legacy secrets are removed at application startup, before opening AI UI.
 await evaluate("localStorage.setItem('map-tile.ai.key.v1','fixture-legacy-key');sessionStorage.setItem('map-tile.ai.key.v1','fixture-legacy-key');true");
 await navigate('/studio?project='+project);
 await until("!localStorage.getItem('map-tile.ai.key.v1')&&!sessionStorage.getItem('map-tile.ai.key.v1')",'legacy credential scrub on app startup');
 await click('button[aria-label="ИИ · оформление всей карты"]');
 await until('document.querySelector(".project-ai-dialog")?.textContent.includes("fixture-model-renamed")','live server session survives reload without browser secret');
 // Simulate server restart/session reset. Browser remembers only non-secret options.
 assert.ok(await evaluate("fetch('/ai/settings',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({action:'reset'})}).then(r=>r.ok)"));
 await evaluate("localStorage.setItem('map-tile.ai.key.v1','fixture-legacy-key');true");
 await navigate('/studio?project='+project);
 await click('button[aria-label="ИИ · оформление всей карты"]');
 await until(`document.querySelector('input[aria-label="Модель ИИ"]')?.value==='fixture-model-renamed'`,'nonsecret preferences restored only');
 assert.equal(await evaluate(`document.querySelector('input[aria-label="API-ключ ИИ"]').value`),'');
 assert.equal(await evaluate("fetch('/ai/settings').then(r=>r.json()).then(s=>s.key_set)"),false,'legacy key never replayed');
 assert.ok(await evaluate("!localStorage.getItem('map-tile.ai.key.v1')"));
 // Explicit re-entry is necessary after the server key is actually gone.
 await enter('input[aria-label="API-ключ ИИ"]','fixture-key-not-real');
 await clickText('.assistant-fields button','Подключить');
 await until('document.querySelector(".project-ai-dialog")?.textContent.includes("Подключение настроено.")','explicit reconfigure after reset');
 await click('button[aria-label="Настройки ИИ"]');
 assert.equal(await evaluate(`document.querySelector('input[aria-label="API-ключ ИИ"]').value`),'');
 await clickText('.assistant-fields button','Удалить');
 await until('document.querySelector(".project-ai-dialog")?.textContent.includes("Локальные данные удалены")','clear native local settings');
 assert.ok(await evaluate("!localStorage.getItem('map-tile.ai.key.v1') && !localStorage.getItem('map-tile.ai.preferences.v1')"));
 const aiStatus=await evaluate("fetch('/ai/settings').then(r=>r.json())");
 assert.equal(aiStatus.key_set,false);
 console.log('WORKSPACE AI PASS: auto completion, high reasoning, separate GIS metadata and row consent, local settings, server-only key reuse, legacy scrub/no replay, cross-provider refusal, reset; no external request.');
 // Full bilingual user path: English data, map, actual group CRUD, export and guide; reload persists preference.
 await click('button[aria-label="Закрыть ИИ"]');
 await choose('Язык интерфейса','en');
 await until('document.documentElement.lang==="en" && document.querySelector(".workspace-nav").textContent.includes("Map")','English map workspace');
 assert.ok(await evaluate(noOverflow));
 await click('button[aria-label="AI · style the entire map"]');
 await until('!!document.querySelector(\'dialog.project-ai-dialog[open] input[aria-label="Completion budget"]\')','English AI automatic budget');
 assert.equal(await evaluate('document.querySelector(\'input[aria-label="Completion budget"]\').placeholder'),'Automatic');
 assert.ok(await evaluate('!!document.querySelector(\'select[aria-label="Reasoning effort"]\')'));
 await screenshot('workspace-ai-automatic-english');
 await click('button[aria-label="Close AI"]');

 await nav('Data');await until('document.querySelector(".workspace-heading h1")?.textContent==="Data" && !!document.querySelector(".data-structure .structure-node")','English data workspace');
 assert.ok(await evaluate('document.querySelector(".data-workspace").textContent.includes("Project sources") && !document.querySelector(".data-project-settings")'));
 await screenshot('workspace-data-english');
 await nav('Map');
 await until('!!document.querySelector(".tree-create")','English layer hierarchy');
 await clickText('.tree-create button','Group');await until('!!document.querySelector('+JSON.stringify(modal)+')','English new group');
 await enter('input[aria-label="Item name"]','English group fixture');await readyCreate();
 await clickText(modal+' .structure-footer button','Create group');
 await until('Array.from(document.querySelectorAll(".tree-group-name")).some(e=>e.textContent.includes("English group fixture")) && !document.querySelector('+JSON.stringify(modal)+')','English group actually created');
 assert.ok(projectNode((await readProject()).nodes,'English group fixture'));
 await openRight('Group settings English group fixture');await clickText('.tree-context-menu button','Delete');
 await until('!Array.from(document.querySelectorAll(".tree-group-name")).some(e=>e.textContent.includes("English group fixture"))','English group actually removed');
 assert.ok(!projectNode((await readProject()).nodes,'English group fixture'));
 await nav('Atlas');await until('!!document.querySelector(".workspace-export .sheet-panel")','English export workspace');
 assert.ok(await evaluate(noOverflow+' && document.querySelector(".workspace-export").textContent.includes("Atlas")&&!document.querySelector("#exportWms")'));
 await screenshot('workspace-export-english');
 await viewport(390,844);
 // Export navigation already opens the inspector, so avoid toggling it closed.
 if(!await evaluate('!!document.querySelector(".workspace-export .right-dock.drawer-open")'))await click('button[aria-label="Inspector"]');
 await until('!!document.querySelector(".workspace-export .right-dock.drawer-open")','English mobile export drawer');
 assert.ok(await evaluate(noOverflow+' && document.querySelector(".right-dock").scrollWidth<=document.querySelector(".right-dock").clientWidth+1'));
 await screenshot('workspace-export-english-mobile');
 await click('button[aria-label="Close inspector"]');
 await viewport(1440,900);
 await click('button[aria-label="Guide and documentation"]');
 await until('document.querySelector(".studio-guide[open] h2")?.textContent==="Studio guide"','English interactive guide');
 await enter('input[aria-label="Search guide"]','GeoJSON');
 await until('document.querySelector(".studio-guide-lesson")?.textContent.includes("GeoJSON")','English guide search');
 await screenshot('workspace-guide-english');
 await click('button[aria-label="Close guide"]');
 await navigate('/studio?project='+project+'&workspace=data');
 await until('document.documentElement.lang==="en" && document.querySelector(".workspace-heading h1")?.textContent==="Data"','English retained after reload');
 await viewport(390,844);assert.ok(await evaluate(noOverflow+' && document.querySelector(".data-workspace").scrollWidth<=document.querySelector(".data-workspace").clientWidth+1'));
 await screenshot('workspace-data-english-mobile');
 await nav('Map');await click('button[aria-label="Layers"]');
 await until('!!document.querySelector(".workspace-map .left-dock.drawer-open")','English mobile layer tree');
 assert.ok(await evaluate(noOverflow+' && document.querySelector(".tree-scroll").scrollWidth<=document.querySelector(".tree-scroll").clientWidth+1'));
 await screenshot('workspace-map-english-mobile');
 await nav('Data');await until('document.querySelector(".workspace-heading h1")?.textContent==="Data"','English mobile data page');
 await choose('Interface language','ru');
 await until('document.documentElement.lang==="ru" && document.querySelector(".workspace-heading h1")?.textContent==="Данные"','language switched back to Russian');
 await navigate('/studio?project='+project);
 await until('document.documentElement.lang==="ru" && document.querySelector(".workspace-nav").textContent.includes("Карта")','Russian retained after reload');
 assert.ok(await evaluate(noOverflow));
 const englishDocs=await evaluate("fetch('/docs?lang=en',{cache:'no-store'}).then(async r=>{const d=new DOMParser().parseFromString(await r.text(),'text/html');return {status:r.status,lang:d.documentElement.lang,heading:d.querySelector('h1')?.textContent,cards:d.querySelectorAll('.guide-card').length};})");
 assert.deepEqual(englishDocs,{status:200,lang:'en',heading:'From data to a finished map',cards:10},'native English documentation available');
 await navigate('/docs?lang=en&project='+project);
 await until('document.documentElement.lang==="en" && document.querySelector("h1")?.textContent==="From data to a finished map"','English docs rendered in browser');
 assert.equal(await evaluate('Array.from(document.querySelectorAll(".guide-card")).filter(a=>new URL(a.href).searchParams.get("lang")==="en"&&new URL(a.href).searchParams.get("project")==='+JSON.stringify(project)+').length'),10,'all documentation guide links preserve locale and selected project');
 assert.ok(await evaluate(noOverflow));
 await screenshot('workspace-docs-english-mobile');
 console.log('WORKSPACE LOCALIZATION PASS: live RU→EN preserved unsaved drag, native save and EN CRUD, four workspaces, guide search, native English docs, reload persistence, mobile fit, back to RU.');


 // No-code data-dependent style expressions on the existing real PostGIS layer.
 await viewport(1440,900);
 await navigate('/studio?project='+project+'&workspace=map&lang=ru');
 await until('!!document.querySelector('+JSON.stringify('[data-node-id="'+leaf.id+'"] .layer-name')+')','expression layer ready');
 await click('[data-node-id="'+leaf.id+'"] .layer-name');
 await until('!!document.querySelector(".expression-editor")','native expression capability');
 // The OR filter excludes A (the earlier digest tile); B is the actual
 // surviving fixture point at Rome coordinates. Verify an occupied pixel.
 const bx=(12.4+180)/360*n,by=(1-Math.asinh(Math.tan(41.9*Math.PI/180))/Math.PI)/2*n;
 const expressionTile=projectPath+'/tiles/'+leaf.id+'/'+z+'/'+Math.floor(bx)+'/'+Math.floor(by)+'.png?renderer=cpu';
 async function expressionPixel(){return evaluate(`fetch(${JSON.stringify(expressionTile)},{cache:'no-store'}).then(async r=>{if(!r.ok)throw Error('native expression PNG unavailable');const image=await createImageBitmap(await r.blob()),canvas=new OffscreenCanvas(256,256),ctx=canvas.getContext('2d');ctx.drawImage(image,0,0);image.close();return Array.from(ctx.getImageData(${Math.floor((bx%1)*256)},${Math.floor((by%1)*256)},1,1).data);})`);}
 const beforeExpression=await digest(expressionTile),beforePixel=await expressionPixel();
 assert.ok(beforePixel[3]>0,'fixture B actually visible before expression');
 await clickText('.expression-editor summary','Правила оформления');
 await choose('Свойство правила','point');
 await clickText('.expression-editor button','Добавить выражение');
 await choose('Способ вычисления','match');
 await until('!!document.querySelector(\'select[aria-label="Поле выражения"] option[value="id"]\')','actual PostGIS attribute metadata');
 await choose('Поле выражения','id');
 await enter('input[aria-label="Ключ категории 1"]','B');
 await evaluate(`(()=>{const e=document.querySelector('input[aria-label="Результат 1 цвет"]');const set=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set;set.call(e,'#ff0000');e.dispatchEvent(new Event('input',{bubbles:true}));e.dispatchEvent(new Event('change',{bubbles:true}));return true;})()`);
 await choose('Свойство правила','radius');
 await clickText('.expression-editor button','Добавить выражение');
 await choose('Способ вычисления','interpolate');
 await enter('input[aria-label="Результат 1"]','3');
 await enter('input[aria-label="Результат 2"]','12');
 await evaluate('document.querySelector(".expression-editor .expression-rule")?.scrollIntoView({block:"center"});true');
 await screenshot('workspace-style-expression-editor');
 await until('document.querySelector(".editor-actions button.primary")?.disabled===false','valid typed rule ready');
 await clickText('.editor-actions button','Применить');
 await until('document.querySelector(".studio-project-title .pending")!==null','expression applied as a draft');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','expression saved');
 const expressionSaved=projectNode((await readProject()).nodes,'Точки региона').style.expressions;
 assert.equal(expressionSaved.point.op,'match');assert.equal(expressionSaved.point.input.field,'id');assert.equal(expressionSaved.point.branches[0].key,'B');assert.deepEqual(expressionSaved.point.branches[0].value,[1,0,0,1]);
 assert.equal(expressionSaved.radius.op,'interpolate');assert.deepEqual(expressionSaved.radius.stops.map(r=>r.value),[3,12]);
 assert.notEqual(await digest(expressionTile),beforeExpression,'native saved point PNG changes with expressions');
 assert.deepEqual(await expressionPixel(),[255,0,0,255],'native B center becomes red after match rule');
 await navigate('/studio?project='+project+'&workspace=map&lang=ru');
 await until(mapRendered,'native expression composite after reload');
 await click('button[aria-label="Условные знаки"]');
 await until('!!document.querySelector(".legend-rules") && document.querySelector(".legend-rules").textContent.includes("id =")','actual rule legend');
 const legendWidth='(()=>{const a=document.querySelector(".legend-rule-layer"),r=a?.closest(".legend-row");return !!a&&!!r&&a.clientWidth>=r.clientWidth*.9&&a.clientWidth>180&&a.scrollWidth<=a.clientWidth+1;})()'; assert.ok(await evaluate(legendWidth),'dynamic rule legend spans both desktop grid columns');
 await screenshot('workspace-style-expression-legend');
 await viewport(390,844); assert.ok(await evaluate(noOverflow+' && '+legendWidth),'dynamic rule legend spans both mobile columns without overflow'); await screenshot('workspace-style-expression-legend-mobile'); await viewport(1440,900);
 await click('button[aria-label="Закрыть инструмент карты"]');
 await screenshot('workspace-style-expression-map');
 assert.ok(await evaluate(noOverflow));
 console.log('WORKSPACE STYLE EXPRESSIONS PASS: actual PostGIS field, match color, zoom radius interpolation, persisted project PNG changed, reload and configured legend.');
 // Author the nested Boolean rule in the same actual inspector. No direct PUT
 // injection: the select/input events are the same controls as the user sees.
 await click('[data-node-id="'+leaf.id+'"] .layer-name');
 await until('!!document.querySelector(".expression-editor")','nested rule editor visible');
 if(!await evaluate('document.querySelector(".expression-editor")?.open'))await click('.expression-editor summary');
 await choose('Свойство правила','point');
 await choose('Способ вычисления','rules');
 await choose('Логика 1','all');
 await clickText('.rule-predicate[data-rule-path="1"] button','Добавить условие');
 await choose('Логика 1.2','not');
 await choose('Оператор условия 1.2.1','lt');
 await evaluate(`(()=>{const e=document.querySelector('input[aria-label="Результат 1 цвет"]');const set=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set;set.call(e,'#00ff00');e.dispatchEvent(new Event('input',{bubbles:true}));e.dispatchEvent(new Event('change',{bubbles:true}));return true;})()`);
 await evaluate('document.querySelector(".rule-predicate")?.scrollIntoView({block:"start"});true');
 await screenshot('workspace-style-rule-tree');
 await until('document.querySelector(".editor-actions button.primary")?.disabled===false','valid nested rule ready');
 await clickText('.editor-actions button','Применить');
 await until('document.querySelector(".studio-project-title .pending")!==null','nested rule applied');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','nested rule saved');
 const treeSaved=projectNode((await readProject()).nodes,'Точки региона').style.expressions.point;
 assert.equal(treeSaved.op,'rules');assert.equal(treeSaved.rules[0].predicate.kind,'all');
 assert.equal(treeSaved.rules[0].predicate.children[1].kind,'not');
 assert.equal(treeSaved.rules[0].predicate.children[1].child.condition.op,'lt');
 assert.deepEqual(await expressionPixel(),[0,255,0,255],'native nested rule green B center');
 console.log('WORKSPACE RULE TREE PASS: visual AND + NOT authoring, saved native PostGIS PNG.');

 // Linked shared style and palette: edit a single definition explicitly,
 // save both real PostGIS layers and ensure two actual native tiles change.
 const rootLayer=projectNode((await readProject()).nodes,'Места · тест');
 assert.ok(rootLayer?.id&&rootLayer.id!==leaf.id);
 // The original configured root retains its deliberate z15–22 default.
 // Compare linked-style paint at an actual visible z15 pixel, not a hidden
 // z14 tile of that untouched root source.
 const rootZ=15,rootN=2**rootZ,rootX=Math.floor((lon+180)/360*rootN),rootY=Math.floor((1-Math.asinh(Math.tan(lat*Math.PI/180))/Math.PI)/2*rootN);
 const rootTile=projectPath+'/tiles/'+rootLayer.id+'/'+rootZ+'/'+rootX+'/'+rootY+'.png?renderer=cpu';
 await click('[data-node-id="'+rootLayer.id+'"] .layer-name');
 await until('!!document.querySelector(".linked-style-control")','project style library capability');
 if(!await evaluate('document.querySelector(".linked-style-control")?.open'))await click('.linked-style-control>summary');
 await clickText('.linked-style-control button','Стили и палитры проекта');
 const library='dialog.style-library-modal[open]';
 await until('!!document.querySelector('+JSON.stringify(library)+')','style library modal');
 await enter('input[aria-label="Название общего стиля"]','Общий цвет · тест');
 await clickText(library+' button','Создать общий стиль');
 await until('Array.from(document.querySelectorAll(\'select[aria-label="Общий стиль проекта"] option\')).some(e=>e.textContent==="Общий цвет · тест")','shared definition created in project draft');
 const styleId=await evaluate('document.querySelector(\'select[aria-label="Общий стиль проекта"]\').value');
 assert.ok(styleId.startsWith('style-'));
 await clickText(library+' button','Связать выбранный слой');
 await until('Array.from(document.querySelectorAll(".style-library-modal button")).some(b=>b.textContent.includes("Слой уже связан"))','root layer linked');
 await click('button[aria-label="Закрыть библиотеку стилей"]');
 await click('[data-node-id="'+leaf.id+'"] .layer-name');
 if(!await evaluate('document.querySelector(".linked-style-control")?.open'))await click('.linked-style-control>summary');
 await clickText('.linked-style-control button','Стили и палитры проекта');
 await until('!!document.querySelector('+JSON.stringify(library)+')','second layer style library');
 await choose('Общий стиль проекта',styleId);
 await clickText(library+' button','Связать выбранный слой');
 await until('document.querySelector(".style-library-modal .linked-style-current")?.textContent.includes("Связано слоёв: 2")','two layers linked in draft');
 assert.ok(await evaluate('Array.from(document.querySelectorAll(".style-library-modal button")).find(b=>b.textContent.includes("Удалить общий стиль"))?.disabled===true'),'definition cannot be removed while linked');
 await screenshot('workspace-linked-styles-library');
 await clickText('.style-library-tabs button','Палитры проекта');
 await clickText(library+' button','Новая палитра');
 await enter('input[aria-label="Название палитры"]','Моя палитра · тест');
 await evaluate(`(()=>{const e=document.querySelector('input[aria-label="Цвет 1"]');const set=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set;set.call(e,'#ff0000');e.dispatchEvent(new Event('input',{bubbles:true}));e.dispatchEvent(new Event('change',{bubbles:true}));return true;})()`);
 await clickText(library+' button','Сохранить палитру проекта');
 await until('Array.from(document.querySelectorAll(\'select[aria-label="Выбрать палитру проекта"] option\')).some(e=>e.textContent==="Моя палитра · тест")','project palette draft');
 await screenshot('workspace-project-palettes');
 await click('button[aria-label="Закрыть библиотеку стилей"]');
 await until('document.querySelector(\'button[aria-label="Сохранить настройки проекта"]\')?.disabled===false','library save ready');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','linked styles and palette saved');
 let sharedDraft=await readProject();
 assert.equal(sharedDraft.style_library[0].id,styleId);
 assert.equal(projectNode(sharedDraft.nodes,'Места · тест').style_ref,styleId);
 assert.equal(projectNode(sharedDraft.nodes,'Точки региона').style_ref,styleId);
 assert.deepEqual(sharedDraft.palettes[0].colors,[[1,0,0,1]]);
 assert.notDeepEqual(sharedDraft.style_library[0].style.point,[1,0,0,1],'palette creation did not recolor the linked layers');
 const baseRoot=await digest(rootTile),baseLeaf=await digest(expressionTile);
 await click('[data-node-id="'+leaf.id+'"] .layer-name');
 await until('!!document.querySelector(".linked-style-control") && !document.querySelector(".style-editor")','ordinary editor disabled for linked layer');
 if(!await evaluate('document.querySelector(".linked-style-control")?.open'))await click('.linked-style-control>summary');
 await clickText('.linked-style-control button','Редактировать общий стиль');
 await until('!!document.querySelector(".style-editor")','explicit shared edit opens geometry editor');
 await clickText('.style-editor summary','Цвета из палитры проекта');
 await choose('Цвет свойства','point');
 await click('button[aria-label="Применить цвет 1"]');
 await screenshot('workspace-linked-style-edit');
 await clickText('.editor-actions button','Применить общий стиль');
 await until('document.querySelector(".studio-project-title .pending")!==null && document.querySelector(\'button[aria-label="Сохранить настройки проекта"]\')?.disabled===false','shared edit preview pending and ready to save');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','updated shared style saved');
 sharedDraft=await readProject();
 assert.deepEqual(sharedDraft.style_library[0].style.point,[1,0,0,1]);
 assert.deepEqual(projectNode(sharedDraft.nodes,'Места · тест').style,sharedDraft.style_library[0].style);
 assert.deepEqual(projectNode(sharedDraft.nodes,'Точки региона').style,sharedDraft.style_library[0].style);
 assert.notEqual(await digest(rootTile),baseRoot,'actual root PNG changed through one shared edit');
 assert.notEqual(await digest(expressionTile),baseLeaf,'actual filtered linked PNG changed through same edit');
 assert.deepEqual(await expressionPixel(),[255,0,0,255],'actual linked B center is red');
 await navigate('/studio?project='+project+'&lang=en');
 await until('document.documentElement.lang==="en" && !!document.querySelector(".linked-style-control")','English linked style after reload');
 await viewport(390,844);
 if(!await evaluate('!!document.querySelector(".workspace-map .right-dock.drawer-open")'))await click('button[aria-label="Inspector"]');
 await until('!!document.querySelector(".workspace-map .right-dock.drawer-open")','English mobile linked inspector');
 assert.ok(await evaluate(noOverflow+' && document.querySelector(".right-dock").scrollWidth<=document.querySelector(".right-dock").clientWidth+1'));
 await screenshot('workspace-linked-styles-mobile');
 await viewport(1440,900);
 await choose('Interface language','ru');
 await click('[data-node-id="'+leaf.id+'"] .layer-name');
 await until('!!document.querySelector(".linked-style-control")','linked layer after reload');
 if(!await evaluate('document.querySelector(".linked-style-control")?.open'))await click('.linked-style-control>summary');
 await clickText('.linked-style-control button','Отвязать с сохранением копии');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','disconnect saved');
 sharedDraft=await readProject();
 assert.equal(projectNode(sharedDraft.nodes,'Точки региона').style_ref,undefined);
 assert.deepEqual(projectNode(sharedDraft.nodes,'Точки региона').style.point,[1,0,0,1]);
 assert.equal(projectNode(sharedDraft.nodes,'Места · тест').style_ref,styleId);
 console.log('WORKSPACE LINKED STYLES PASS: native two-layer linked update, project palette no implicit recolor, actual PNG changes, English/reload, explicit disconnect preserving copy.');
 // Template gallery: real PostGIS layer retains source/filter while MapLibre
 // style JSON is imported as a browser-local copy, not a new tile layer/source.
 await click('[data-node-id="'+leaf.id+'"] .layer-name');
 await until('!!document.querySelector(".style-editor")','independent style editor ready');
 await click('[data-node-id="'+leaf.id+'"] .tree-action');
 await clickText('[role="menu"] button','Выбрать шаблон');
 await until('!!document.querySelector("dialog.style-template-modal[open]")','template gallery open from layer context');
 await choose('Категория шаблона','places');
 await until('document.querySelectorAll(".style-template-card").length>=5','real geometry-compatible places catalog');
 await choose('Категория шаблона','all');
 await screenshot('workspace-style-template-gallery');
 const beforeVariant=await readProject(), variantLeaf=projectNode(beforeVariant.nodes,'Точки региона');
 await choose('Категория шаблона','places');await choose('Палитра','atlas');
 // Six curated point roles in this specific category × 16 Atlas techniques.
 // The hosted screenshot confirms 96, not the global gallery's thousands.
 await until('document.querySelectorAll(".style-template-card").length===24 && document.querySelector(".style-template-pager [role=status]").textContent.trim()==="Найдено: 96" && document.querySelector(".style-template-pager [aria-live]").textContent.trim()==="1 / 4"','exact 96 generated Atlas-point recipes capped at 24 cards');
 const firstVariantTitle=await evaluate('document.querySelector(".style-template-card strong").textContent');
 await click('button[aria-label="Следующая страница"]');
 await until('document.querySelector(".style-template-card strong").textContent!=='+JSON.stringify(firstVariantTitle),'page advances to distinct generated recipes');
 await click('button[aria-label="Предыдущая страница"]');
 await until('document.querySelector(".style-template-card strong").textContent==='+JSON.stringify(firstVariantTitle),'generated page returns');
 await screenshot('workspace-generated-templates');
 // Select the wide circle rather than the tiny first preview so the native
 // center-pixel color oracle is not sensitive to subpixel antialias coverage.
 assert.ok(await evaluate(`(()=>{const e=Array.from(document.querySelectorAll('.style-template-card')).find(x=>x.querySelector('strong')?.textContent==='Малый населённый пункт · Атлас · Круг Широкий');if(!e)return false;e.querySelector('button.primary').click();return true})()`),'exact generated wide-circle selection');
 await until('!document.querySelector("dialog.style-template-modal[open]") && !!document.querySelector(".style-editor .tag.pending")','generated style creates draft');
 assert.deepEqual((await readProject()).nodes,beforeVariant.nodes,'variant draft does not mutate live project');
 await clickText('.editor-actions button','Применить');
 await until(`document.querySelector('button[aria-label="Сохранить настройки проекта"]')?.disabled===false`,'generated style applied');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','generated style saved');
 const variantProject=await readProject(), paintedVariant=projectNode(variantProject.nodes,'Точки региона');
 assert.deepEqual(variantProject.sources,beforeVariant.sources);assert.equal(paintedVariant.source_id,variantLeaf.source_id);assert.deepEqual(paintedVariant.filter,variantLeaf.filter);
 assert.notDeepEqual(paintedVariant.style.point,variantLeaf.style.point);
 const variantPixel=await expressionPixel(), expectedVariant=paintedVariant.style.point.map(c=>Math.round(c*255));
 assert.ok(variantPixel.every((c,i)=>Math.abs(c-expectedVariant[i])<=1),`native generated color ${variantPixel}, expected ${expectedVariant}`);
 await clickText('.style-editor button','Галерея шаблонов');
 await until('!!document.querySelector("dialog.style-template-modal[open]")','gallery opens again after generated native edit');
 const beforeTemplate=await readProject(), templateLeaf=projectNode(beforeTemplate.nodes,'Точки региона');
 const mlPath=join(profile,'template-maplibre.json');
 await writeFile(mlPath,JSON.stringify({version:8,sources:{tiles:{type:"vector",url:"https://example.invalid/tiles"}},layers:[{id:"imported-green",type:"circle",source:"tiles","source-layer":"does-not-exist",paint:{"circle-color":"#00ff00","circle-radius":9}},{id:"ignored",type:"raster",source:"tiles"}]}));
 await send('DOM.enable');const td=await send('DOM.getDocument');const ti=await send('DOM.querySelector',{nodeId:td.root.nodeId,selector:'dialog.style-template-modal input[type=file]'});
 assert.ok(ti.nodeId);await send('DOM.setFileInputFiles',{nodeId:ti.nodeId,files:[mlPath]});
 await until('document.querySelector(".style-template-status")?.textContent.includes("импортировано 1") && Array.from(document.querySelectorAll(".style-template-card")).some(e=>e.textContent.includes("ML · imported-green"))','MapLibre templates converted with unsupported layer count');
 await screenshot('workspace-style-template-maplibre');
 assert.deepEqual((await readProject()).sources,beforeTemplate.sources,'template import does not add any source');
 assert.deepEqual((await readProject()).nodes,beforeTemplate.nodes,'template import does not add/change layers');
 await clickText('.style-template-card button.primary','В черновик');
 await until('!document.querySelector("dialog.style-template-modal[open]") && !!document.querySelector(".style-editor .tag.pending")','copy creates undoable draft only');
 await clickText('.editor-actions button','Применить');
 await until(`document.querySelector('button[aria-label="Сохранить настройки проекта"]')?.disabled===false`,'converted style draft applied');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','converted style saved');
 const afterTemplate=await readProject(),painted=projectNode(afterTemplate.nodes,'Точки региона');
 assert.equal(painted.source_id,templateLeaf.source_id);assert.deepEqual(painted.filter,templateLeaf.filter);
 assert.deepEqual(painted.style.point,[0,1,0,1]);assert.equal(painted.style.radius,9);
 assert.deepEqual(afterTemplate.sources,beforeTemplate.sources);
 assert.deepEqual(await expressionPixel(),[0,255,0,255],'native PostGIS point rendered imported color');
 await navigate('/studio?project='+project+'&lang=en');await viewport(390,844);
 await until('!!document.querySelector(".layer-name")','template project reload');
 if(!await evaluate('!!document.querySelector(".workspace-map .right-dock.drawer-open")'))await click('button[aria-label="Inspector"]');
 await click('[data-node-id="'+leaf.id+'"] .layer-name');
 await until('!!document.querySelector(".style-editor")','template layer selected after reload');
 await clickText('.style-editor button','Style templates');
 // A reload starts with a cold lazy gallery: wait for the real modal before clicking its tabs.
 await until('!!document.querySelector("dialog.style-template-modal[open]")','English template gallery ready after reload');
 await clickText('.style-template-tabs button','My templates');
 await until('Array.from(document.querySelectorAll(".style-template-card")).some(e=>e.textContent.includes("ML · imported-green"))','browser template persists after reload');
 assert.ok(await evaluate(noOverflow+' && document.querySelector(".style-template-modal").scrollWidth<=document.querySelector(".style-template-modal").clientWidth+1'));
 await screenshot('workspace-style-template-mobile');await click('dialog.style-template-modal button[aria-label="Close"]');
 console.log('WORKSPACE STYLE TEMPLATES PASS: actual MapLibre JSON import, no source or layer changes, native PostGIS color, copy/save, persistence, EN/mobile.');
 // Actual project DEM upload, GDAL-derived raster/contour assets, one persistent activation.
 const demFile=process.argv[4];
 if(demFile){
  await viewport(1440,900);
  await navigate('/studio?project='+project+'&workspace=data&lang=ru');
  await until('!!Array.from(document.querySelectorAll(".data-terrain-section button")).find(b=>b.textContent.includes("Создать рельеф")&&!b.disabled)','project terrain entry');
  await clickText('.data-terrain-section button','Создать рельеф');
  await until('!!document.querySelector("dialog[open] .project-terrain-panel input[type=file]")','actual upload control in terrain dialog');
  await send('DOM.enable');const doc=await send('DOM.getDocument');const input=await send('DOM.querySelector',{nodeId:doc.root.nodeId,selector:'.project-terrain-panel input[type=file]'});
  assert.ok(input.nodeId);await send('DOM.setFileInputFiles',{nodeId:input.nodeId,files:[demFile]});
  await until('!!document.querySelector(".project-terrain-panel input[type=file]")?.files.length','actual chosen file');
  await clickText('.project-terrain-panel label.checkbox-row','числовые высоты в метрах');
  await until('Array.from(document.querySelectorAll(".project-terrain-panel button")).some(b=>b.textContent.includes("Добавить модель высот")&&!b.disabled)','explicit numeric metres confirmation');
  await clickText('.project-terrain-panel button','Добавить модель высот');
  await until(`document.querySelector('select[aria-label="Модель высот проекта"]')?.value.startsWith("images/dem/") && !document.querySelector(".project-terrain-panel [role=alert]")`,'validated numeric DEM stored');
  await screenshot('workspace-terrain-create-desktop');
  await until('Array.from(document.querySelectorAll(".project-terrain-panel button")).some(e=>e.textContent.includes("Создать рельеф и сохранить")&&!e.disabled)','terrain creation ready');
  await clickText('.project-terrain-panel button','Создать рельеф и сохранить');
  await waitFor(()=>evaluate('!document.querySelector("dialog[open] .project-terrain-panel") && Array.from(document.querySelectorAll(".tree-group-name")).some(e=>e.textContent.includes("Рельеф из ЦМР"))'),'project terrain saved and map opened',800);
  const terrain=await readProject(),group=projectNode(terrain.nodes,'Рельеф из ЦМР');
  assert.equal(group.children.length,3);assert.deepEqual(group.children.map(n=>n.title),['Цветной рельеф','Теневой рельеф','Горизонтали']);
  const [relief,shadow,isolines]=group.children;
  assert.equal(terrain.sources.filter(s=>s.kind==='asset'&&s.path.startsWith('images/dem/')).length,1,'original numeric elevation model reused once');
  assert.equal(shadow.hillshade.mode,'regular');assert.equal(shadow.hillshade.azimuth,315);assert.equal(shadow.blend_mode,'soft-light');assert.equal(isolines.style.label.field,'ELEV');
  assert.ok(terrain.view.lon>7&&terrain.view.lon<10&&terrain.view.lat>43&&terrain.view.lat<45,'native saved view fitted to DEM');
  const kinds=await evaluate('fetch('+JSON.stringify(projectPath+'/layers')+').then(r=>r.json()).then(ls=>Object.fromEntries(ls.map(l=>[l.id,l.kind])))');
  assert.deepEqual([kinds[relief.id],kinds[shadow.id],kinds[isolines.id]],['raster','hillshade','geojson']);
  await until(mapRendered,'terrain native composite PNG displayed');
  await screenshot('workspace-terrain-map-desktop');
  await click('[data-node-id="'+relief.id+'"] .layer-name');await clickText('.selected-layer-actions button','Свойства');
  await until(`!!document.querySelector('input[aria-label="Гамма изображения"]')`,'native raster appearance controls');
  await enter('input[aria-label="Гамма изображения"]','1.8');
  await screenshot('workspace-raster-appearance-desktop');
  await until('document.querySelector('+JSON.stringify(modal+' .structure-footer button.primary')+')?.disabled===false','raster edits ready');
  await clickText(modal+' .structure-footer button','Сохранить изменения');
  await until('!document.querySelector('+JSON.stringify(modal)+')','raster appearance saved');
  assert.equal(projectNode((await readProject()).nodes,'Цветной рельеф').raster_display.gamma,1.8);
  await click('[data-node-id="'+shadow.id+'"] .layer-name');await clickText('.selected-layer-actions button','Свойства');
  await until('!!document.querySelector('+JSON.stringify(modal)+')','hillshade layer properties');
  await clickText(modal+' summary','Рельеф');
  await until(`!!document.querySelector('input[aria-label="Азимут света, °"]')`,'editable native DEM hillshade settings');
  await enter('input[aria-label="Азимут света, °"]','45');
  await screenshot('workspace-terrain-hillshade-settings');
  await until('document.querySelector('+JSON.stringify(modal+' .structure-footer button.primary')+')?.disabled===false','hillshade edit ready to save');
  await clickText(modal+' .structure-footer button','Сохранить изменения');
  await until('!document.querySelector('+JSON.stringify(modal)+')','updated hillshade saved');
  assert.equal(projectNode((await readProject()).nodes,'Теневой рельеф').hillshade.azimuth,45);
  await navigate('/studio?project='+project);
  await until('Array.from(document.querySelectorAll(".tree-group-name")).some(e=>e.textContent.includes("Рельеф из ЦМР")) && '+mapRendered,'terrain persisted and native composite visible after reload');
  await viewport(390,844);assert.ok(await evaluate(noOverflow));
  await screenshot('workspace-terrain-map-mobile');
  console.log('WORKSPACE PROJECT DEM PASS: actual numeric GeoTIFF upload, native GDAL derivations, one saved DEM source, composite PNG, editable real hillshade azimuth, contour labels, reload and mobile.');
 }else console.log('WORKSPACE PROJECT DEM SKIPPED: no local numeric fixture supplied');
 assert.deepEqual(exceptions,[],'no unhandled Chromium exceptions');
 console.log('WORKSPACE BROWSER PASS: real native project create, actual PostGIS fields, groups, layer, right-click menu, native cross-group drag, save/reload, typed OR filter changes native PNG, duplicate/delete preserves source, desktop/mobile four workspaces.');
} catch(error){console.error(stderr);try{await diagnose?.();}catch{}throw error;}
finally{
 socket?.close();child.kill('SIGTERM');
 if(child.exitCode===null)await Promise.race([new Promise(resolve=>child.once('exit',resolve)),delay(2000)]);
 if(child.exitCode===null)child.kill('SIGKILL');
 await rm(profile,{recursive:true,force:true}).catch(()=>{});
}
