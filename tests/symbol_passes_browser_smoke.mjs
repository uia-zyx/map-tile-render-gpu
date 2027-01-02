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

 diagnose=async()=>{try{await screenshot('workspace-layout-failure');console.error('UI failure state',await evaluate("(()=>({health:document.querySelector('#health')?.dataset.status,title:document.querySelector('.selected-title h2')?.textContent,project:document.querySelector('.studio-project-title')?.textContent,rows:[...document.querySelectorAll('.layer-name')].map(e=>e.textContent),passButton:!!document.querySelector('.symbol-pass-editor button'),modal:document.querySelector('dialog[open]')?.getAttribute('aria-label')}))()"),exceptions);}catch(e){console.error('Diagnostic unavailable',e.message);}};
 await send('Page.enable');await send('Runtime.enable');await viewport(1440,900);
 await navigate('/studio?project=browserpasses&workspace=map&lang=ru');
 await until("document.querySelector('#health')?.dataset.status==='ok'&&!!document.querySelector('.studio-project-title .studio-save')",'native project and health loaded');
 await until("fetch('/api/projects/browserpasses/layers',{cache:'no-store'}).then(r=>r.ok?r.json():[]).then(ls=>Array.isArray(ls)&&ls.some(l=>l.id==='roads'&&l.title==='Crossings'))",'native project /layers ready');
 await until("(()=>{const e=document.querySelector('[data-node-id=\"roads\"] .layer-name');return e?.textContent.includes('Crossings')&&e.getBoundingClientRect().width>0})()",'visible line layer ready');
 await click('[data-node-id="roads"] .layer-name');
 await until("document.querySelector('.selected-title h2')?.textContent==='Crossings'",'selected line layer remains selected after native load');
 await until('!!document.querySelector(".symbol-pass-editor button")','compact pass entry');
 assert.ok(await evaluate('!document.querySelector(".symbol-pass-dialog")'));
 await click('.symbol-pass-editor button');
 await until('!!document.querySelector(".symbol-pass-dialog[open]")','pass dialog open');
 await enter('.symbol-pass-dialog input[aria-label="Название прохода"]','Black casing');
 await clickText('.symbol-pass-dialog button','Добавить проход');
 await enter('.symbol-pass-dialog input[aria-label="Название прохода"]','White center');
 await enter('.symbol-pass-dialog input[aria-label="Толщина, px"]','6');
 await click('.symbol-pass-dialog .symbol-pass-conditions summary');
 await clickText('.symbol-pass-dialog button','Добавить условие');
 await until('!!document.querySelector(".symbol-pass-dialog .expression-condition")','typed filter editor');
 await screenshot('symbol-pass-editor-ru');
 await clickText('.symbol-pass-dialog button','Готово');
 await until('!document.querySelector(".symbol-pass-dialog")','modal closed');
 await clickText('.editor-actions button','Применить');
 await until('document.querySelector(".studio-project-title .pending")!==null','pass draft applied');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','pass project saved');
 const actual=await evaluate("fetch('/api/projects/browserpasses').then(r=>r.json()).then(p=>p.active.nodes.find(n=>n.id==='roads').style.symbol_passes)");
 assert.equal(actual.length,2);assert.equal(actual[0].title,'Black casing');assert.equal(actual[1].title,'White center');assert.equal(actual[1].width,6);assert.equal(actual[1].conditions[0].input.kind,'zoom');
 const pixel=await evaluate("fetch('/api/projects/browserpasses/tiles/roads/2/2/2.png?renderer=cpu').then(r=>r.blob()).then(async blob=>{const img=await createImageBitmap(blob),canvas=new OffscreenCanvas(256,256),ctx=canvas.getContext('2d');ctx.drawImage(img,0,0);img.close();return Array.from(ctx.getImageData(124,100,1,1).data);})");
 assert.deepEqual(pixel,[255,255,255,255]);
 await navigate('/studio?project=browserpasses&workspace=map&lang=en');
 await until(`!!document.querySelector('[data-node-id="roads"] .layer-name')`,'saved reload');
 await click('[data-node-id="roads"] .layer-name');
 await viewport(390,844);
 if(!await evaluate('!!document.querySelector(".workspace-map .right-dock.drawer-open")'))await click('button[aria-label="Inspector"]');
 await until('!!document.querySelector(".symbol-pass-editor button")','English compact entry');
 await click('.symbol-pass-editor button');
 await until('document.querySelector(".symbol-pass-dialog[open] h2")?.textContent==="Symbol passes"','English mobile pass editor');
 assert.ok(await evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1&&document.querySelector(".symbol-pass-dialog").scrollWidth<=document.querySelector(".symbol-pass-dialog").clientWidth+1'));
 await screenshot('symbol-pass-editor-en-mobile');
 console.log('SYMBOL PASSES BROWSER PASS: compact inspector, bounded modal, typed filter, native persisted crossing PNG, bilingual mobile.');
 await clickText('.symbol-pass-dialog button','Done');
 await until('!document.querySelector(".symbol-pass-dialog")','mobile symbol dialog closed');
 await click('button[aria-label="Close inspector"]');
 await until('!document.querySelector(".right-dock.drawer-open")','mobile inspector hidden');
 await evaluate("(()=>{const b=document.querySelector('.mobile-toggle[aria-label=\"Inspector\"]');b.focus();b.click();return true;})()");
 await until('!!document.querySelector(".right-dock[aria-modal=true]")&&document.querySelector(".right-dock").contains(document.activeElement)','mobile focus entered drawer');
 await send('Input.dispatchKeyEvent',{type:'keyDown',key:'Tab',code:'Tab',windowsVirtualKeyCode:9});
 await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Tab',code:'Tab',windowsVirtualKeyCode:9});
 assert.ok(await evaluate('document.querySelector(".right-dock").contains(document.activeElement)'));
 await send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
 await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
 await until('!document.querySelector(".right-dock.drawer-open") && document.activeElement?.getAttribute("aria-label")==="Inspector"','Escape restores trigger focus');
 await viewport(1440,900);
 await until('document.querySelector(".dock-separator-left")?.getBoundingClientRect().width>0','desktop separator');
 const old=await evaluate("(()=>{window.__mapHost=document.querySelector('.map-canvas');const sep=document.querySelector('.dock-separator-left').getBoundingClientRect();return {x:sep.left+sep.width/2,y:sep.top+sep.height/2,left:document.querySelector('.left-dock').getBoundingClientRect().width,right:document.querySelector('.right-dock').getBoundingClientRect().width,map:document.querySelector('.map-viewport').getBoundingClientRect().width}})()");
 await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:old.x,y:old.y});
 await send('Input.dispatchMouseEvent',{type:'mousePressed',x:old.x,y:old.y,button:'left',buttons:1,clickCount:1});
 await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:old.x+48,y:old.y,button:'left',buttons:1});
 await send('Input.dispatchMouseEvent',{type:'mouseReleased',x:old.x+48,y:old.y,button:'left',clickCount:1});
 await until('document.querySelector(".left-dock").getBoundingClientRect().width>='+Math.round(old.left+47),'physical drag resizes left dock');
 const resized=await evaluate('document.querySelector(".left-dock").getBoundingClientRect().width');
 await evaluate('document.querySelector(".dock-separator-right").focus();true');
 await send('Input.dispatchKeyEvent',{type:'keyDown',key:'ArrowLeft',code:'ArrowLeft',windowsVirtualKeyCode:37});await send('Input.dispatchKeyEvent',{type:'keyUp',key:'ArrowLeft',code:'ArrowLeft',windowsVirtualKeyCode:37});
 await until('document.querySelector(".right-dock").getBoundingClientRect().width>='+Math.round(old.right+7),'keyboard resize right dock');
 await click('button[aria-label="Layers panel"]');
 await until('getComputedStyle(document.querySelector(".left-dock")).display==="none" && document.querySelector(".map-viewport").getBoundingClientRect().width>'+old.map,'collapsed left increases real map space');
 await click('button[aria-label="Styling panel"]');await until('getComputedStyle(document.querySelector(".right-dock")).display==="none"','right dock collapsed');
 assert.ok(await evaluate('window.__mapHost===document.querySelector(".map-canvas")'),'map not remounted');
 await screenshot('workspace-panels-collapsed');
 await click('button[aria-label="Layers panel"]');await click('button[aria-label="Styling panel"]');
 await until('document.querySelector(".left-dock").getBoundingClientRect().width==='+resized,'restore drag width');
 await screenshot('workspace-panels-resized');
 // A compact disclosure must contain the same controls, not just hide them with CSS.
 await until('!!document.querySelector(".composition-options.compact-inspector-section")&&!!document.querySelector(".linked-style-control.compact-inspector-section")','compact inspector summaries');
 const collapsedHeight=await evaluate(`(()=>{const a=document.querySelector('.composition-options'),b=document.querySelector('.linked-style-control');return !a.open&&!b.open?a.getBoundingClientRect().height+b.getBoundingClientRect().height:0;})()`);
 assert.ok(collapsedHeight>=88&&collapsedHeight<=110,'two compact accessible summaries use about 90px');
 assert.ok(await evaluate(`(()=>{const e=document.querySelector('.composition-options>summary');e.focus();return document.activeElement===e;})()`),'native disclosure receives keyboard focus');
 await send('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13,text:'\r',unmodifiedText:'\r'});await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
 await until(`document.querySelector('.composition-options')?.open&&document.querySelector('.composition-options select').getBoundingClientRect().height>0`,'keyboard disclosure reveals real composition controls');
 assert.ok(await evaluate(`document.activeElement===document.querySelector('.composition-options>summary')`),'summary retains focus after native Enter');
 await send('Input.dispatchKeyEvent',{type:'keyDown',key:' ',code:'Space',windowsVirtualKeyCode:32,text:' ',unmodifiedText:' '});await send('Input.dispatchKeyEvent',{type:'keyUp',key:' ',code:'Space',windowsVirtualKeyCode:32});
 await until(`!document.querySelector('.composition-options')?.open`,'native Space closes the actual disclosure');
 await screenshot('workspace-compact-inspector');
 await navigate('/studio?project=browserpasses&workspace=data&lang=en');
 await until('!!document.querySelector(\".data-advanced-workflow>summary\")','advanced source controls available');
 if(!await evaluate('document.querySelector(\".data-advanced-workflow\").open'))await click('.data-advanced-workflow>summary');
 const originalProject=await evaluate("fetch('/api/projects/browserpasses').then(r=>r.json()).then(p=>p.active)");
 // Navigation can mount the source tree before its native layer metadata
 // arrives. Wait for the exact visible source, not a folder or placeholder.
 await until("fetch('/api/projects/browserpasses/layers',{cache:'no-store'}).then(r=>r.ok?r.json():[]).then(ls=>Array.isArray(ls)&&ls.some(l=>l.id==='roads'&&l.title==='Crossings'))",'native source metadata ready in Data');
 const sourceId=originalProject.sources.find(s=>s.kind==='configured'&&s.layer_id==='roads').id;
 // The physical source row is now the actual GeoJSON file, not its dependent
 // thematic alias. Search by that alias, open its physical row and verify
 // the saved binding and the dependent style before making a second node.
 await until(`(()=>{const el=document.querySelector('.data-source-search input');return el&&el.getBoundingClientRect().width>0&&!el.disabled;})()`,'visible Data physical-source search');
 await enter('.data-source-search input','Crossings');
 await until("(()=>{const rows=[...document.querySelectorAll('.source-tree [data-source-physical-kind]')];return rows.length===1&&rows[0].dataset.sourcePhysicalKind==='file'&&rows[0].querySelector('strong')?.textContent==='roads.geojson'&&rows[0].getBoundingClientRect().width>0;})()",'dependent alias finds actual roads GeoJSON physical source');
 await click('.source-tree [data-source-physical-kind="file"] .structure-node');
 await until("!!document.querySelector('.source-tree .source-dependents>summary')",'expanded physical source has dependent style list');
 await click('.source-tree .source-dependents>summary');
 await until("(()=>{const el=document.querySelector('.source-tree [data-dependent-layer=roads]');return el?.querySelector('strong')?.textContent==='Crossings'&&el.getBoundingClientRect().height>0;})()",'expanded actual Crossings dependent layer');
 const activeSource=await evaluate("(()=>{const select=document.querySelector('.source-tree .data-group-content select');return select?.value??document.querySelector('.source-tree [data-source-row]')?.dataset.sourceRow;})()");
 assert.equal(activeSource,sourceId,'physical group selected the exact original configured source binding');
 await until('Array.from(document.querySelectorAll(".source-tree-actions button")).some(b=>b.textContent.includes("Add to map")&&!b.disabled)','quick add source ready');
 await screenshot('workspace-source-tree');
 await clickText('.source-tree-actions button','Add to map');
 await until('document.querySelector(".source-tree-panel")?.textContent.includes("Layer added to draft")','actual draft node added');
 await clickText('.data-structure .structure-footer button','Save data');
 await until("fetch('/api/projects/browserpasses').then(r=>r.json()).then(p=>p.active.nodes.length==="+(originalProject.nodes.length+1)+" && p.active.nodes.at(-1).source_id==="+JSON.stringify(sourceId)+")",'persisted extra node referencing same source');
 await navigate('/studio?project=browserpasses&workspace=map&lang=en');
 await until('document.querySelector(".left-dock").getBoundingClientRect().width==='+resized,'resize survives reload');
 await until("fetch('/api/projects/browserpasses/layers',{cache:'no-store'}).then(r=>r.ok?r.json():[]).then(ls=>Array.isArray(ls)&&ls.some(l=>l.id==='roads'&&l.title==='Crossings'))",'native project /layers ready after reload');
 await until("(()=>{const e=document.querySelector('[data-node-id=\"roads\"] .layer-name');return e?.textContent.includes('Crossings')&&e.getBoundingClientRect().width>0})()",'visible named native layer loaded after persisted layout');
 await until("document.querySelector('#health')?.dataset.status==='ok'&&!!document.querySelector('.studio-project-title .studio-save')",'native project and health loaded after reload');
 await click('[data-node-id="roads"] .layer-name');
 await until("document.querySelector('.selected-title h2')?.textContent==='Crossings'",'selected line layer remains selected after reload');
 await until('!!document.querySelector(".zoom-range") && !!document.querySelector(".style-history-buttons")','selected layer zoom overview and local history');
 // Change a pass, undo and redo only the editor draft; no project write.
 await click('.symbol-pass-editor button');
 await until('!!document.querySelector(".symbol-pass-dialog[open]")','style history modal opened');
 await enter('.symbol-pass-dialog input[aria-label="Pass name"]','Temporary name');
 await clickText('.symbol-pass-dialog button','Done');
 await until("!document.querySelector('.symbol-pass-dialog')&&!document.querySelector('button[aria-label=\"Undo style edit\"]').disabled",'style undo available');
 await click('button[aria-label="Undo style edit"]');
 await click('.symbol-pass-editor button');
 await until('!!document.querySelector(".symbol-pass-dialog[open]")','undo modal opened');
 assert.equal(await evaluate("document.querySelector('.symbol-pass-dialog input[aria-label=\"Pass name\"]').value"),'Black casing');
 await clickText('.symbol-pass-dialog button','Done');
 await click('button[aria-label="Redo style edit"]');
 await click('.symbol-pass-editor button');
 await until('!!document.querySelector(".symbol-pass-dialog[open]")','redo modal opened');
 assert.equal(await evaluate("document.querySelector('.symbol-pass-dialog input[aria-label=\"Pass name\"]').value"),'Temporary name');
 await clickText('.symbol-pass-dialog button','Done');
 await click('button[aria-label="Undo style edit"]');
 await until('!document.querySelector(".style-editor .tag.pending")','draft returns to original');
 await click('button[aria-label="Map objects"]');await until('!!document.querySelector(".map-main.has-object-panel .object-inspector")','real attribute bottom dock');
 await clickText('.object-inspector nav button','Table');
 await until("!!document.querySelector('[aria-label=\"Attribute layer\"] option[value=\"areas\"]')",'actual selectable polygon source');
 await evaluate("(()=>{const e=document.querySelector('[aria-label=\"Attribute layer\"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,'areas');e.dispatchEvent(new Event('change',{bubbles:true}));return true;})()");
 await until("document.querySelector('[aria-label=\"Attribute layer\"]').value==='areas'&&Array.from(document.querySelectorAll('.object-inspector button')).some(b=>b.textContent.includes('Show attributes')&&!b.disabled)",'actual polygon table selected');
 await clickText('.object-inspector button','Show attributes');
 await until('document.querySelector(".object-table")?.textContent.includes("park")','actual native attributes at bottom');
 assert.ok(await evaluate("(()=>{const m=document.querySelector('.map-viewport').getBoundingClientRect(),a=document.querySelector('.object-inspector').getBoundingClientRect();return a.top>=m.bottom-1&&a.width>=m.width-1&&document.documentElement.scrollWidth<=document.documentElement.clientWidth+1;})()"),'bottom panel does not cover map or overflow page');
 await screenshot('workspace-bottom-actual-attributes');
 // All row-level ordering controls stay accessible through the menu, including keyboard activation.
 const oldOrder=await evaluate(`Array.from(document.querySelectorAll('.tree-scroll .layer-row')).map(e=>e.dataset.nodeId)`);
 assert.ok(!await evaluate('!!document.querySelector(".tree-order-actions")'),'no redundant selected-row toolbar');
 await click('[data-node-id="roads"] .tree-action');
 await until(`!!document.querySelector('.tree-context-menu [role=menuitem]:not(:disabled)[aria-label]')`,'enabled reorder menu command');
 assert.ok(await evaluate(`(()=>{const e=document.querySelector('.tree-context-menu [role=menuitem]:not(:disabled)[aria-label]');e.focus();return document.activeElement===e;})()`),'real order menu receives keyboard focus');
 await send('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13,text:'\r',unmodifiedText:'\r'});await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
 await until(`!document.querySelector('.tree-context-menu')&&JSON.stringify(Array.from(document.querySelectorAll('.tree-scroll .layer-row')).map(e=>e.dataset.nodeId))!==${JSON.stringify(JSON.stringify(oldOrder))}`,'keyboard menu action changes true project layer draft order');
 assert.deepEqual(exceptions,[]);console.log('WORKSPACE LAYOUT BROWSER PASS: physical drag, keyboard resize, collapse without map remount, persisted widths, mobile Escape and focus, real source quick-add, actual attribute table bottom dock, style draft undo/redo.');
}catch(e){await diagnose?.();console.error(stderr,e);throw e;}finally{socket?.close();child.kill();await delay(200);await rm(profile,{recursive:true,force:true}).catch(()=>{});}
