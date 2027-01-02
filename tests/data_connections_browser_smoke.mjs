// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3];
const fixture=process.argv[4];assert.ok(output&&fixture);
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome)throw Error('Chromium/Chrome required for actual data catalog browser proof');
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function waitFor(fn,label,attempts=180){
 let last;
 for(let i=0;i<attempts;i++){
  try{const result=await fn();if(result)return result;}catch(error){last=error;}
  await delay(150);
 }
 throw Error('Timed out: '+label+(last?' ('+last.message+')':''));
}

const profile=await mkdtemp(join(tmpdir(),'data-catalog-chrome-'));
const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--no-first-run','--no-default-browser-check','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});
let stderr='';
child.stderr.on('data',data=>{stderr=(stderr+data.toString()).slice(-8000);});
let socket;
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
 let seq=0;const pending=new Map(),exceptions=[];let lastAction="initialization",unexpectedDialog=null;
 socket.addEventListener('message',event=>{
  const message=JSON.parse(event.data);
  if(message.method==='Page.javascriptDialogOpening'){unexpectedDialog=message.params?.message??'unexpected dialog';console.error('UNEXPECTED DIALOG',lastAction,unexpectedDialog);void send('Page.handleJavaScriptDialog',{accept:false});}
  if(message.method==='Runtime.exceptionThrown')exceptions.push(message.params?.exceptionDetails?.exception?.description??message.params?.exceptionDetails?.text??'unknown exception');
  const promise=pending.get(message.id);
  if(promise){pending.delete(message.id);clearTimeout(promise.timer);message.error?promise.reject(Error(JSON.stringify(message.error))):promise.resolve(message.result);}
 });
 function send(method,params={}){
  return new Promise((resolve,reject)=>{
   const id=++seq,timer=setTimeout(()=>{pending.delete(id);reject(Error('CDP timeout: '+method+' at '+lastAction));},20000);
   pending.set(id,{resolve,reject,timer});socket.send(JSON.stringify({id,method,params}));
  });
 }
 async function evaluate(expression){
  lastAction=expression.slice(0,350);const result=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});if(unexpectedDialog)throw Error('Unexpected dialog: '+unexpectedDialog+' at '+lastAction);
  if(result.exceptionDetails)throw Error(result.exceptionDetails.exception?.description??result.exceptionDetails.text);
  return result.result?.value;
 }
 const until=(expression,label)=>waitFor(()=>evaluate(expression),label);
 const click=selector=>evaluate('(()=>{const el=document.querySelector('+JSON.stringify(selector)+');if(!el)throw Error("missing "+'+JSON.stringify(selector)+');el.click();return true;})()');
 const clickText=(selector,needle)=>evaluate('(()=>{const el=Array.from(document.querySelectorAll('+JSON.stringify(selector)+')).find(node=>node.textContent.includes('+JSON.stringify(needle)+'));if(!el)throw Error("missing text "+'+JSON.stringify(needle)+');el.click();return true;})()');
 function enter(selector,value){
  return evaluate('(()=>{const el=document.querySelector('+JSON.stringify(selector)+');if(!el)throw Error("missing search");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(el,'+JSON.stringify(value)+');el.dispatchEvent(new Event("input",{bubbles:true}));return true;})()');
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

 const waitEditorSaved=()=>until('!document.querySelector(".tag.pending") && !!document.querySelector(".data-layer-diagnostics") && Array.from(document.querySelectorAll(".data-structure button")).find(b=>b.textContent.includes("Сохранить данные"))?.disabled===true','restored pristine editor after authoritative source/layer refresh');
 const select=(selector,value)=>evaluate('(()=>{const el=document.querySelector('+JSON.stringify(selector)+');if(!el)throw Error("missing "+'+JSON.stringify(selector)+');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,"value").set.call(el,'+JSON.stringify(value)+');el.dispatchEvent(new Event("change",{bubbles:true}));return true;})()');
 await send('Page.enable');await send('Runtime.enable');await send('DOM.enable');
 await send('Page.addScriptToEvaluateOnNewDocument',{source:"try{if(!localStorage.getItem('map-tile-gpu.language'))localStorage.setItem('map-tile-gpu.language','ru')}catch{}"});
 await viewport(1440,900);
 await navigate('/studio?project=ui&workspace=settings');
 await until('!!document.querySelector(".settings-workspace .connections-panel [data-source=alpha-db]")','actual Settings workspace connection list');
 const linearLayout=`(()=>{const main=document.querySelector('.data-workspace-linear');const a=['.data-sources-section','.data-files-section','.data-add-section','.data-terrain-section'].map(s=>document.querySelector(s).getBoundingClientRect());return a.every((r,i)=>r.width>=(i<3?document.querySelector('.data-workflow').clientWidth:document.querySelector('.data-workspace-grid').clientWidth)*.9&&(i===0||r.top>=a[i-1].bottom-1))&&main.scrollWidth<=main.clientWidth+1&&![...main.querySelectorAll('.data-source-list,.data-connection-tables,.data-file-list')].some(e=>e.scrollHeight>e.clientHeight+1&&['auto','scroll'].includes(getComputedStyle(e).overflowY));})()`;

 await clickText('.connections-panel button','Проверить все подключения');
 await until('["Есть ошибки таблиц","Подключение работает","Подключение не настроено","База недоступна"].every(t=>document.querySelector(".connections-panel").textContent.includes(t))','independent connection statuses');
 assert.ok(await evaluate('document.querySelector("[data-source=alpha-db] [data-table=points]").textContent.includes("EPSG:3857")&&document.querySelector("[data-source=beta-db] [data-table=points]").textContent.includes("EPSG:4326")'));
 assert.ok(await evaluate('document.querySelector("[data-source=alpha-db] [data-table=broken] button").disabled&&document.querySelector("[data-source=offline-db] [data-table=points] button").disabled'));
 assert.ok(await evaluate('!document.querySelector(".connections-panel").textContent.includes("MAP_DATA_DSN")'));
 await click('[data-source=alpha-db] summary');await click('[data-source=beta-db] summary');
 await evaluate('document.querySelector(".connections-panel").scrollIntoView({block:"start"});true');
 await screenshot('data-connections-desktop');
 const aliases={};
 await click('[data-source=alpha-db] [data-table=points] button');
 await until(`document.querySelector('select[aria-label="Разрешённый источник"]')?.value==="alpha-db"`,'Settings selected database in Data');
 assert.ok(await evaluate(linearLayout),'ordered, full-width and no nested data list scrollers');
 assert.ok(await evaluate('!document.querySelector(".connections-panel")'));
 await screenshot('data-workspace-linear-desktop');
 aliases['alpha-db']=await evaluate(`document.querySelector('input[aria-label="Алиас источника"]').value`);
 await clickText('.data-structure button','Добавить источник');
 const chooseAlias=async (id,alias)=>{await select('select[aria-label="Разрешённый источник"]',id);await until('!!document.querySelector("select[aria-label=\\"Таблица PostGIS\\"] option[value=points]")','selected database table');await select('select[aria-label="Таблица PostGIS"]','points');await enter('input[aria-label="Алиас источника"]',alias);};
 aliases['beta-db']='beta-db-points';await chooseAlias('beta-db',aliases['beta-db']);await clickText('.data-structure button','Добавить источник');
 const betaRow='[data-source-row='+JSON.stringify(aliases['beta-db'])+']';
 await until('!!document.querySelector('+JSON.stringify(betaRow)+')','second actual database source draft');
 await click(betaRow+' button[aria-label='+JSON.stringify('Удалить источник '+aliases['beta-db'])+']');
 await until('!document.querySelector('+JSON.stringify(betaRow)+')','unused source removed from draft, no data deleted');
 await chooseAlias('beta-db',aliases['beta-db']);await clickText('.data-structure button','Добавить источник');
 await until('!!document.querySelector('+JSON.stringify(betaRow)+')','actual database source restored');
 const tempAliases=[];
 for(let i=0;i<5;i++){
  const id='temporary-alpha-'+i;await chooseAlias('alpha-db',id);tempAliases.push(id);await clickText('.data-structure button','Добавить источник');
 }
 const alphaRow='[data-source-row='+JSON.stringify(aliases['alpha-db'])+']';
 await until('document.querySelector('+JSON.stringify(alphaRow)+')?.dataset.sourceAliasCount==="6" && document.querySelectorAll(".data-sources-section .data-source-row").length===2','six same-table aliases grouped within one source, two physical permission boundaries');
 assert.equal(await evaluate('document.querySelector("[data-testid=physical-source-count]").textContent'), '2');
 await screenshot('data-physical-group-desktop');
 for(const id of tempAliases){
  const search='input[aria-label="Поиск по источникам"]';await enter(search,id);
  await until('!!document.querySelector('+JSON.stringify(alphaRow)+') && document.querySelectorAll(".data-sources-section .data-source-row").length===1','search matches exact alias inside its physical source');
  if(!await evaluate('document.querySelector('+JSON.stringify(alphaRow+' .structure-node')+').getAttribute("aria-expanded")==="true"'))await click(alphaRow+' .structure-node');
  const details=alphaRow+' .source-alias-management';if(!await evaluate('document.querySelector('+JSON.stringify(details)+')?.open'))await click(details+' summary');
  const row='[data-source-alias-row='+JSON.stringify(id)+']';await until('document.querySelector('+JSON.stringify(row)+')?.getBoundingClientRect().height>0','distinct alias management retained');
  await click(row+' button[aria-label='+JSON.stringify('Удалить источник '+id)+']');
  await until('!document.querySelector('+JSON.stringify(row)+')','only unused temporary alias removed');
 }
 await enter('input[aria-label="Поиск по источникам"]','');
 await until('document.querySelectorAll(".data-sources-section .data-source-row").length===2 && document.querySelector('+JSON.stringify(alphaRow)+')?.dataset.sourceAliasCount==="1"','two physical groups and original aliases restored');
 if(await evaluate('document.querySelector('+JSON.stringify(alphaRow+' .structure-node')+').getAttribute("aria-expanded")==="true"'))await click(alphaRow+' .structure-node');
 await click(alphaRow+' .structure-node');
 await until('!!document.querySelector('+JSON.stringify(alphaRow+' .source-tree-actions button')+')','source actions expanded');
 // Source actions render before the asynchronous metadata request completes.
 const fieldBrowser=alphaRow+' .catalog-field-samples';
 await until('document.querySelector('+JSON.stringify(fieldBrowser+' summary')+')?.textContent.includes("Доступные поля для условий")','actual registered metadata has loaded');
 await click(fieldBrowser+' summary');
 await until('document.querySelector('+JSON.stringify(fieldBrowser+' input[aria-label="Поиск полей"]')+')?.getBoundingClientRect().height>0','registered scalar field search visible');
 await enter(fieldBrowser+' input[aria-label="Поиск полей"]','name');
 await until('Array.from(document.querySelectorAll('+JSON.stringify(fieldBrowser+' .source-attributes li strong')+')).map(e=>e.textContent).join(",")==="name"','schema search selects name only');
 await click(fieldBrowser+' button[aria-label="Примеры значений поля name"]');
 await until('Array.from(document.querySelectorAll('+JSON.stringify(fieldBrowser+' code')+')).some(e=>e.textContent===JSON.stringify("Alpha only")&&e.getBoundingClientRect().height>0)','actual visible restricted PostGIS sample value');
 await screenshot('catalog-field-samples-desktop');
 await clickText(alphaRow+' button','Добавить на карту');
 await until('document.querySelector('+JSON.stringify(alphaRow+' button[aria-label='+JSON.stringify('Удалить источник '+aliases['alpha-db'])+']')+')?.disabled===true','used real database source cannot be removed');

 const {root}=await send('DOM.getDocument',{depth:2});
 const fileInput=await send('DOM.querySelector',{nodeId:root.nodeId,selector:'.data-files-section input[type=file]'});
 assert.ok(fileInput.nodeId);
 await send('DOM.setFileInputFiles',{nodeId:fileInput.nodeId,files:[fixture]});
 await until('Array.from(document.querySelectorAll(".data-structure button")).some(b=>b.textContent.includes("Найти векторные слои")&&!b.disabled)','actual GPKG input');
 await clickText('.data-structure button','Найти векторные слои');
 await until('document.querySelector(\'select[aria-label="Векторный слой GeoPackage"]\')?.options.length===3','two actual vector layers');
 assert.ok(await evaluate('Array.from(document.querySelectorAll(".data-structure button")).find(b=>b.textContent.includes("Загрузить в библиотеку")).disabled'));
 await select('select[aria-label="Векторный слой GeoPackage"]','parks 3857');
 await clickText('.data-structure summary','Поля слоя');
 await until('!!document.querySelector(\'input[aria-label="Поиск полей"]\') && Array.from(document.querySelectorAll(".data-structure details[open] li code")).some(e=>e.textContent==="name")','actual discovered file field schema');
 await screenshot('gpkg-layer-fields-desktop');
 await clickText('.data-structure button','Загрузить в библиотеку');
 await until('Array.from(document.querySelectorAll(".data-structure p[role=status]")).some(e=>e.textContent.includes("EPSG:3857 → EPSG:4326"))','actual selected layer imported');
 await evaluate('document.querySelector(\'select[aria-label="Векторный слой GeoPackage"]\').scrollIntoView({block:"center"});true');
 await screenshot('gpkg-layer-import-desktop');
 await clickText('.data-structure button','Добавить источник');
 await clickText('.data-structure button','Сохранить данные');
 await waitFor(async()=>{
  const active=await (await fetch(base+'/api/projects/ui')).json();
  return active.active?.sources?.length===3;
 },'actual project sources persisted');
 await waitEditorSaved();console.log('Native GeoPackage and source aliases saved; editor pristine');
 if(process.argv[5]){
  await until('!!document.querySelector(".data-files-section input[type=file]")','data workspace remains open');
  const doc=await send('DOM.getDocument',{depth:2});
  const input=await send('DOM.querySelector',{nodeId:doc.root.nodeId,selector:'.data-files-section input[type=file]'});
  await send('DOM.setFileInputFiles',{nodeId:input.nodeId,files:[process.argv[5]]});
  await until('Array.from(document.querySelectorAll(".data-structure button")).some(b=>b.textContent.includes("Загрузить в библиотеку")&&!b.disabled)','actual MBTiles input');
  await clickText('.data-structure button','Загрузить в библиотеку');
  await until('Array.from(document.querySelectorAll(".data-structure p[role=status]")).some(e=>e.textContent.includes("3 тайлов")&&e.textContent.includes("z1–1"))','actual raster archive imported');
  await screenshot('mbtiles-import-desktop');
  await clickText('.data-structure button','Добавить источник');
  await clickText('.data-structure button','Сохранить данные');
  await waitFor(async()=>{
   const state=await (await fetch(base+'/api/projects/ui')).json();
   return state.active?.sources?.some(s=>s.kind==='asset'&&s.path.endsWith('.mbtiles'));
  },'actual raster archive source persisted');
  await waitEditorSaved();console.log('Native raster MBTiles saved; editor pristine');
 }
 const data=await (await fetch(base+'/api/projects/ui')).json();
 assert.deepEqual(data.active.sources.filter(s=>s.kind==='catalog').map(s=>s.source_id).sort(),['alpha-db','beta-db']);
 assert.ok(data.active.nodes.some(n=>n.kind==='layer'&&n.source_id===aliases['alpha-db']),'native persisted layer references the same database alias');
 const liveLayer=data.active.nodes.find(n=>n.kind==='layer'&&n.source_id===aliases['alpha-db']);
 await enter('input[aria-label="Поиск по источникам"]',aliases['alpha-db']);
 await click(alphaRow+' .structure-node');
 await until('!!document.querySelector('+JSON.stringify(alphaRow+' .source-tree-actions')+')','persisted source expanded');
 assert.ok(await evaluate('!Array.from(document.querySelectorAll('+JSON.stringify(alphaRow+' button')+')).some(b=>b.textContent.includes("Кеш PostGIS"))'));
 await enter('input[aria-label="Поиск по источникам"]','');
 await waitEditorSaved();await screenshot('data-context-cache-desktop');
 assert.ok(data.active.sources.find(s=>s.kind==='asset').path.endsWith('.geojson'));
 await viewport(390,844);
 assert.ok(await evaluate(linearLayout),'mobile ordered full-width data workspace');
 await clickText('.workspace-nav > button','Настройки');
 await until('!!document.querySelector(".connections-panel")','mobile catalog');
 await clickText('.connections-panel button','Проверить все подключения');
 await until('document.querySelector(".connections-panel").textContent.includes("База недоступна")','mobile connection statuses');
 assert.ok(await evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1'));
 await evaluate('document.querySelector(".connections-panel").scrollIntoView({block:"start"});true');
 await screenshot('data-connections-mobile');
 await evaluate("localStorage.setItem('map-tile-gpu.language','en');true");await navigate('/studio?project=ui&workspace=settings');
 await until('document.querySelector(".connections-panel")?.textContent.includes("Database connections")','English catalog');
 assert.ok(await evaluate('document.querySelector(".connections-panel").textContent.includes("Check all connections")'));
 assert.ok(await evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1'));
 // The existing native multi-source fixture has real PostGIS layers.
 const cacheProject=base+'/api/projects/multi';
 const source=await fetch(cacheProject+'/composite/0/0/0.png',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({layers:[{id:'a'}],renderer:'cpu',recover_sources:true,fresh:true})});
 assert.ok(source.ok&&!source.headers.get('X-Map-Partial'));
 const sourceHealth=await (await fetch(cacheProject+'/healthz')).json();assert.ok(sourceHealth.postgis_source.queries_completed>0);assert.equal(sourceHealth.tegola_cache.available,false);
 await viewport(390,844);
 await evaluate("localStorage.setItem('map-tile-gpu.language','ru');true");
 await navigate('/studio?project=multi&workspace=settings');
 await until('!!document.querySelector("[data-testid=tegola-cache-settings]")','single Tegola cache status');
 assert.ok(await evaluate('document.querySelector("[data-testid=tegola-cache-settings]").textContent.includes("Tegola")'));
 assert.ok(await evaluate('!document.querySelector("[data-testid=project-query-cache], [data-testid=cache-mode-settings]")'));
 await evaluate('document.querySelector("[data-testid=tegola-cache-settings]").scrollIntoView({block:"start"});true');
 await screenshot('tegola-cache-ru-mobile');
 assert.equal((await fetch(cacheProject+'/cache/mode')).status,404);
 assert.ok(await evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1'));
 console.log('ACTUAL STUDIO single Tegola cache status, no legacy mode/clear: PASS');
 // The same discovered field and sample are available in the actual layer filter editor.
 await viewport(1440,900);
 await navigate('/studio?project=ui&workspace=map');
 const layerSelector='[data-node-id='+JSON.stringify(liveLayer.id)+'] .layer-name';
 await until('!!document.querySelector('+JSON.stringify(layerSelector)+')','saved catalog layer on map');
 await click(layerSelector);
 await clickText('.selected-layer-actions button','Фильтр');
 const modal='dialog.focused-node-modal[open]';
 await until('!!document.querySelector('+JSON.stringify(modal+' .filter-tree-condition')+') && !!document.querySelector('+JSON.stringify(modal+' .catalog-field-samples summary')+')','registered field explorer and actual typed filter builder loaded');
 await click(modal+' .catalog-field-samples summary');
 await enter(modal+' input[aria-label="Поиск полей"]','name');
 await until('Array.from(document.querySelectorAll('+JSON.stringify(modal+' .catalog-field-samples .source-attributes li strong')+')).map(e=>e.textContent).join(",")==="name"','filter field search selects name only');
 await click(modal+' button[aria-label="Примеры значений поля name"]');
 await until('Array.from(document.querySelectorAll('+JSON.stringify(modal+' .catalog-field-samples code')+')).some(e=>e.textContent===JSON.stringify("Alpha only")&&e.getBoundingClientRect().height>0)','visible sample in filter editor');
 await select(modal+' select[aria-label="Атрибут фильтра"]','name');
 await enter(modal+' input[aria-label="Значение фильтра"]','Alpha only');
 await screenshot('catalog-field-filter-desktop');
 await clickText(modal+' .structure-footer button','Применить фильтр к карте');
 await until('!document.querySelector('+JSON.stringify(modal)+')','actual typed catalog condition saved');
 const filtered=(await (await fetch(base+'/api/projects/ui')).json()).active.nodes.find(n=>n.id===liveLayer.id);
 assert.ok(filtered?.filter&&JSON.stringify(filtered.filter).includes('"name"')&&JSON.stringify(filtered.filter).includes('"Alpha only"'),'discovered field and actual sample persisted as typed condition');
 console.log('ACTUAL CATALOG_FIELD_SEARCH_SAMPLE_FILTER_PASS');
 assert.deepEqual(exceptions,[]);
 console.log('ACTUAL STUDIO independent PostGIS aliases, failed connection, selected GPKG import, save project, desktop/mobile RU/EN: PASS');
}finally{
 socket?.close();child.kill();await new Promise(r=>setTimeout(r,200));await rm(profile,{recursive:true,force:true});
}
