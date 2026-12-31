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
 let seq=0;const pending=new Map(),exceptions=[];
 socket.addEventListener('message',event=>{
  const message=JSON.parse(event.data);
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
 const noOverflow='document.documentElement.scrollWidth<=document.documentElement.clientWidth+1';
 const mapRendered='!!document.querySelector("#tileStatus")?.textContent.match(/PNG · [1-9][0-9]* получено/) && !document.querySelector(".map-tile-error")';
 const guideOpen='!!document.querySelector(".studio-guide[open]")';
 const lesson='document.querySelector(".studio-guide-lesson h3")?.textContent';
 const title=(value)=>lesson+'==='+JSON.stringify(value);
 const topicButtons='.studio-guide-topics button';
 const guideButton='.guide-launch';
 const activeTab=value=>'Array.from(document.querySelectorAll(".workspace-nav button")).some(el=>el.getAttribute("aria-current")==="page"&&el.textContent.toLowerCase().includes('+JSON.stringify(value.toLowerCase())+'))';
 await send('Page.enable');await send('Runtime.enable');
 // Existing Russian selectors run with an explicit browser preference. Do not overwrite a later user switch.
 await send('Page.addScriptToEvaluateOnNewDocument',{source:"try{if(!localStorage.getItem('map-tile-gpu.language'))localStorage.setItem('map-tile-gpu.language','ru')}catch{}"});
 await viewport(1440,900);
 await navigate('/studio?guide=export');
 await until(guideOpen+' && '+title('Выгрузить карту'),'export deep link opens guide');
 assert.equal(await evaluate('document.querySelectorAll("dialog[open]").length'),1);
 assert.ok(await evaluate(noOverflow));
 assert.ok(await evaluate('document.querySelector(".studio-guide").scrollWidth<=document.querySelector(".studio-guide").clientWidth+1'));
 await screenshot('guide-desktop');
 await clickText('.studio-guide-lesson button','Открыть экспорт');
 await until('!('+guideOpen+') && '+activeTab('Атлас'),'guide opens real export inspector');
 await until('!!document.querySelector("#selectRegion") && !!document.querySelector("#export-sheet-panel")','lazy Atlas export inspector mounted');
 assert.equal(await evaluate('new URLSearchParams(location.search).has("guide")'),false);
 assert.ok(await evaluate('!!document.querySelector("#selectRegion") && !!document.querySelector("#export-sheet-panel") && !document.querySelector("#exportWms")'));
 await click(guideButton);
 await until(guideOpen,'header reopens guide');
 await send('Input.dispatchKeyEvent',{type:'rawKeyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
 await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
 await until('!('+guideOpen+') && document.activeElement===document.querySelector(".guide-launch")','Escape restores focus');
 await viewport(390,844);
 await click(guideButton);
 await until(guideOpen,'mobile guide');
 await enter('input[aria-label="Поиск по гиду"]','GeoJSON');
 await until('Array.from(document.querySelectorAll("'+topicButtons+'")).some(el=>el.textContent.includes("Добавить данные"))','mobile search');
 await clickText(topicButtons,'Добавить данные');
 await until(title('Добавить данные'),'mobile data lesson');
 assert.ok(await evaluate(noOverflow));
 assert.ok(await evaluate('document.querySelector(".studio-guide").scrollWidth<=document.querySelector(".studio-guide").clientWidth+1'));
 await screenshot('guide-mobile');
 await clickText('.studio-guide-lesson button','Сначала выбрать проект');
 await until('!('+guideOpen+') && !!document.querySelector(".settings-workspace")','no-project context opens real settings workspace');
 assert.ok(await evaluate('!!document.querySelector(".project-ai-launch") && !!document.querySelector(".guide-launch") && '+noOverflow));
 await navigate('/docs?project=regional-example');
 await until('document.querySelectorAll(".guide-card").length===10','standalone guide topics');
 assert.equal(await evaluate('new URL(document.querySelector(".guide-card").href).searchParams.get("project")'),'regional-example');
 assert.ok(await evaluate(noOverflow),'standalone guide mobile width');
 await screenshot('docs-mobile');
 await viewport(1440,900);
 await navigate('/docs');
 await until('document.querySelectorAll(".guide-card").length===10','desktop docs');
 await screenshot('docs-desktop');
 await enter('#guide-search','manifest.json');
 await until('document.querySelectorAll(".guide-card:not([hidden])").length===1','standalone guide search');
 await click('.guide-card:not([hidden])');
 await until(guideOpen+' && '+title('Выгрузить карту'),'standalone action opens real app guide');
 assert.equal(await evaluate('new URLSearchParams(location.search).get("guide")'),'export');

 // Exercise a new SVG vertex tool on a real configured vector layer. This
 // remains a local editor draft: no upload, style application or project PUT.
 await navigate('/studio');
 await until('Array.from(document.querySelectorAll(".layer-name")).some(el=>el.textContent.includes("Лес и парки"))','configured vector layer');
 await clickText('.layer-name','Лес и парки');
 await until('Array.from(document.querySelectorAll(".style-editor button")).some(el=>el.textContent.includes("Создать / загрузить узор"))','pattern control');
 await clickText('.style-editor button','Создать / загрузить узор');
 await until('!!document.querySelector("dialog[open] .svg-edit-canvas")','actual SVG editor');
 await click('.svg-tools button[aria-label="Линия"]');
 const box=await evaluate('(()=>{const canvas=document.querySelector(".svg-edit-canvas");canvas.scrollIntoView({block:"center",inline:"nearest"});const r=canvas.getBoundingClientRect();return {x:r.x,y:r.y,w:r.width,h:r.height};})()');
 const x1=box.x+box.w*.22,y1=box.y+box.h*.26,x2=box.x+box.w*.72,y2=box.y+box.h*.68;
 await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:x1,y:y1});
 await send('Input.dispatchMouseEvent',{type:'mousePressed',x:x1,y:y1,button:'left',buttons:1,clickCount:1});
 await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:x2,y:y2,button:'left',buttons:1});
 await send('Input.dispatchMouseEvent',{type:'mouseReleased',x:x2,y:y2,button:'left',buttons:0,clickCount:1});
 await until('Array.from(document.querySelectorAll(".svg-layer-list button")).some(el=>el.textContent.includes("Линия"))','draw a line');
 await clickText('.svg-layer-list button','Линия');
 await until('Array.from(document.querySelectorAll(".svg-inspector button")).some(el=>el.textContent.includes("Вершины"))','vertex control available');
 await clickText('.svg-inspector button','Вершины');
 await until('document.querySelectorAll(".svg-edit-canvas [data-vertex-index]").length===2','line vertex grips');
 const lineCoords='(()=>{const line=document.querySelector(".svg-edit-canvas [data-shape-id] > line");return ["x1","y1","x2","y2"].map(key=>Number(line.getAttribute(key)));})()';
 const before=await evaluate(lineCoords);
 const target=Number((before[0]+2).toFixed(2));
 await evaluate('(()=>{const label=Array.from(document.querySelectorAll(".svg-inspector label.field")).find(el=>el.textContent.trim()==="X вершины");const input=label?.querySelector("input");if(!input)throw Error("missing vertex X");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input,'+JSON.stringify(String(target))+');input.dispatchEvent(new Event("input",{bubbles:true}));return true;})()');
 await until('Math.abs(('+lineCoords+')[0]-'+target+')<.001','edit vertex X');
 assert.deepEqual((await evaluate(lineCoords)).slice(1),before.slice(1),'other line coordinates remain unchanged');
 assert.ok(await evaluate(noOverflow));
 await screenshot('vertex-editor-desktop');
 await clickText('.svg-history button','Отменить');
 await until('JSON.stringify('+lineCoords+')==='+JSON.stringify(JSON.stringify(before)),'undo vertex edit');
 console.log('STUDIO SVG VERTEX BROWSER PASS: real canvas line, grips, numeric X change, other points unchanged and undo');

 // Actual rendering endpoint: no simulated network responses. Local demo
 // GeoJSON declares building=yes and forest natural=wood. Edits remain
 // transient drafts; the user's server configuration is not persisted.
 await viewport(1440,900);
 await navigate('/studio');
 await until('Array.from(document.querySelectorAll(".layer-name")).some(el=>el.textContent.includes("Здания"))','native fixture buildings');
 assert.ok(await evaluate('!!document.querySelector(".workspace-map") && !document.querySelector("select[aria-label=\\"Режим карты\\"]")'),'map tree does not contain project render settings');
 await evaluate(`(()=>{
  window.__styleRequests=[];
  const original=window.fetch;
  window.fetch=async (input,init)=>{
   const url=String(input),body=init?.body,entry={url,method:init?.method??'GET',body:typeof body==='string'?JSON.parse(body):null};
   const mapTile=/\\/(composite|tiles|mvt)\\//.test(url);
   if(mapTile)window.__styleRequests.push(entry);
   const response=await original(input,init);
   if(mapTile){entry.status=response.status;entry.png=response.headers.get('content-type')?.includes('image/png');}
   return response;
  };return true;
 })()`);
 const setSelect=(label,value)=>evaluate(`(()=>{const element=Array.from(document.querySelectorAll('.style-editor label.field')).find(el=>el.textContent.startsWith(${JSON.stringify(label)}))?.querySelector('select');if(!element)throw Error('Missing select '+${JSON.stringify(label)});element.value=${JSON.stringify(value)};element.dispatchEvent(new Event('change',{bubbles:true}));return true;})()`);
 const byField=(name,value)=>evaluate(`(()=>{const label=Array.from(document.querySelectorAll('.style-editor label.field')).find(el=>el.textContent.trim()===${JSON.stringify(name)});const input=label?.querySelector('input');if(!input)throw Error('Missing field '+${JSON.stringify(name)});Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,${JSON.stringify(value)});input.dispatchEvent(new Event('input',{bubbles:true}));return true;})()`);
 await clickText('.layer-name','Здания');
 await clickText('.style-editor summary','Цвета по значениям поля');
 await clickText('.style-editor label.checkbox-row','Разные цвета по классу');
 await enter('input[aria-label="Поле цвета вручную"]','building');
 await byField('Значение поля','yes');
 await clickText('.style-editor button','Добавить цвет');
 await click('button[aria-label="yes: чёрный"]');
 await clickText('.style-editor summary','Упрощение и масштаб');
 await clickText('.style-editor summary','Видимость по классу объектов');
 await clickText('.style-editor label.checkbox-row','Масштабные правила объектов');
 await enter('input[aria-label="Поле видимости вручную"]','building');
 await byField('Новая категория','yes');
 await clickText('.style-editor button','Добавить правило');
 await clickText('.style-editor .editor-actions button','Применить');
 const observed=(id,field)=>`window.__styleRequests.some(r=>r.status===200&&r.png&&r.method==='POST'&&r.url.includes('/composite/')&&r.body?.layers?.some(l=>l.id===${JSON.stringify(id)}&&l.style?.[${JSON.stringify(field)}]))`;
 await until(observed('buildings','feature_fill'),'native categorical fill POST PNG');
 assert.ok(await evaluate(`window.__styleRequests.some(r=>r.status===200&&r.body?.layers?.some(l=>l.id==='buildings'&&JSON.stringify(l.style?.feature_fill?.categories?.yes)==='[0,0,0,1]'&&l.style?.feature_zoom?.categories?.yes?.[1]===22))`),'black category and visibility serialized together');
 await until(mapRendered,'fully loaded categorized map');
 await screenshot('style-categories-desktop');
 await clickText('.layer-name','Дороги');
 await clickText('.style-editor summary','Цвет внутри области');
 await clickText('.style-editor label.checkbox-row','Менять цвет внутри маски');
 await setSelect('Полигональный слой','forest');
 await clickText('.style-editor label.checkbox-row','Условие по атрибуту');
 await enter('input[aria-label="Поле маски вручную"]','natural');
 await enter('input[aria-label="Значение маски 1"]','wood');
 await click('button[aria-label="Линии внутри: белый"]');
 await clickText('.style-editor summary','Подписи объектов');
 await clickText('.style-editor label.checkbox-row','Показывать подписи');
 await enter('input[aria-label="Поле подписи вручную"]','highway');
 await click('button[aria-label="Текст: чёрный"]');
 await click('button[aria-label="Ореол: белый"]');
 assert.ok(await evaluate('document.querySelectorAll(".label-contrast-preview>div").length===2'));
 await clickText('.style-editor .editor-actions button','Применить');
 await until(observed('roads','spatial_mask'),'native masked roads POST PNG');
 assert.ok(await evaluate(`window.__styleRequests.some(r=>r.status===200&&r.body?.layers?.some(l=>l.id==='roads'&&JSON.stringify(l.style?.spatial_mask?.inside_stroke)==='[1,1,1,1]'&&l.style?.spatial_mask?.sources?.[0]?.layer_id==='forest'&&l.style?.spatial_mask?.sources?.[0]?.filter?.values?.[0]==='wood'&&JSON.stringify(l.style?.label?.halo)==='[1,1,1,1]'))`),'mask, literal filter and white halo all serialized');
 assert.ok(await evaluate('window.__styleRequests.filter(r=>r.status===200&&r.png).every(r=>r.url.includes("/composite/"))'),'single native PNG, no per-layer raster or MVT');
 await until(mapRendered,'fully loaded masked map');
 await screenshot('style-mask-halo-desktop');
 // Real MapLibre raster protocol consumes ArrayBuffer, not Blob. Hold the
 // completed native PNG body before its protocol result reaches MapLibre.
 // Verify that replacement aborts the retired generation even after HTTP
 // and body decoding, then release it and require a fresh actual PNG.
 await evaluate(`(()=>{window.__heldBodies=[];window.__holdComposite=true;const original=window.fetch;
  window.fetch=async (input,init)=>{const response=await original(input,init);
   if(window.__holdComposite&&String(input).includes('/composite/')&&response.ok&&response.headers.get('content-type')?.includes('image/png')){
    const getBody=response.arrayBuffer.bind(response);response.arrayBuffer=async()=>{const data=await getBody();await new Promise(resolve=>window.__heldBodies.push({resolve,signal:init?.signal,bytes:data.byteLength}));return data;};
   }return response;};return true;})()`);
 await click('.layer-main input[type=checkbox]');
 await until('window.__heldBodies.some(x=>x.bytes>0&&x.signal&&!x.signal.aborted)','actual native composite PNG body held before MapLibre protocol completion');
 const retiredRequestCount=await evaluate('window.__styleRequests.length');
 await evaluate('window.__holdComposite=false;true');
 await click('.layer-main input[type=checkbox]');
 await until('window.__heldBodies.length>0&&window.__heldBodies.every(x=>x.signal?.aborted)','retired composite fetches aborted before body release');
 await evaluate('window.__heldBodies.splice(0).forEach(x=>x.resolve());true');
 await until('window.__styleRequests.slice('+retiredRequestCount+').some(r=>r.status===200&&r.png)','new native composite PNG after cancellation');
 await until('document.querySelector("#tileStatus")?.textContent.includes("получено")&&!document.querySelector(".map-tile-error,.tile-error-icon")','replacement composite finishes after retired responses');
 assert.ok(await evaluate('window.__styleRequests.filter(r=>r.status===200&&r.png).every(r=>r.url.includes("/composite/"))'),'source replacement never requests split tiles');
 assert.ok(await evaluate('!document.querySelector(".map-tile-error,.tile-error-icon")'),'no stale response or null image error reported');
 console.log('STUDIO COMPOSITE LIFECYCLE PASS: real native PNG ArrayBuffer held across rapid layer/source replacement; retired signals aborted before release, no stale error or split requests');

 await viewport(1440,900,2);
 await until('window.devicePixelRatio===2 && !!document.querySelector("#map canvas")','DPR2 native cartography canvas');
 await screenshot('style-map-dpr2');
 await viewport(390,844);
 if(!await evaluate('!!document.querySelector(".right-dock.drawer-open")'))await click('button[aria-label="Инспектор"]');
 await until('!!document.querySelector(".right-dock.drawer-open")','mobile style inspector accessible');
 assert.ok(await evaluate(noOverflow),'mobile style screen has no document overflow');
 await screenshot('style-mobile');
 console.log('STUDIO CARTOGRAPHY BROWSER PASS: actual GeoJSON attributes, categorical black fill, visibility, masked white lines, white halo, native composite POST 200 PNG and mobile width');

 // The native sheet capability is authoritative. When available, exercise
 // the real server plan and original PNG download (small bounded CI sheet).
 await viewport(1440,900);
 // Reproduce slow initial health deterministically: navigation must not
 // overwrite the server's actual configured camera with the provisional
 // world view while the operator opens Atlas through the guide.
 const configuredView=(await (await fetch(base+'/healthz')).json()).view;
 assert.ok(configuredView&&Number.isFinite(configuredView.lon)&&Number.isFinite(configuredView.lat)&&Number.isInteger(configuredView.zoom),'native fixture configured camera');
 await send('Page.addScriptToEvaluateOnNewDocument',{source:`if(new URL(location.href).searchParams.get('guide')==='export'){let release;const pending=new Promise(r=>release=r);window.__releaseGuideHealth=()=>release();const original=window.fetch;window.fetch=async (input,init)=>{const response=await original(input,init);if(String(input).endsWith('/healthz'))await pending;return response;};}`});
 await navigate('/studio?guide=export');
 await until(guideOpen+' && '+title('Выгрузить карту'),'export guide opens');
 await clickText('.studio-guide-lesson button','Открыть экспорт');
 await until('!!document.querySelector("#export-sheet-panel")','new default sheet workflow');
 await evaluate('window.__releaseGuideHealth();true');
 const expectedZoom=JSON.stringify('z'+configuredView.zoom),expectedLat=JSON.stringify(Math.abs(configuredView.lat).toFixed(5)),expectedLon=JSON.stringify(Math.abs(configuredView.lon).toFixed(5));
 await until(`document.querySelector("#zoomLabel")?.textContent===${expectedZoom} && document.querySelector("#coords")?.textContent.includes(${expectedLat}) && document.querySelector("#coords")?.textContent.includes(${expectedLon})`,'actual configured camera after early Atlas navigation');
 await until(mapRendered,'native map ready at configured sheet camera');
 assert.ok(await evaluate('!document.querySelector("#export-technical-panel")'));
 const sheetCaps=await evaluate(`fetch('/exports/sheets/capabilities').then(async r=>r.ok?await r.json():null).catch(()=>null)`);
 const sheetAvailable=sheetCaps?.available===true;
 const chooseByAria=(label,value)=>evaluate(`(()=>{const e=Array.from(document.querySelectorAll('select')).find(e=>e.getAttribute('aria-label')===${JSON.stringify(label)});if(!e)throw Error('missing select '+${JSON.stringify(label)});e.value=${JSON.stringify(value)};e.dispatchEvent(new Event('change',{bubbles:true}));return true;})()`);
 if(sheetAvailable){
  await until('!!document.querySelector("#sheetPlan")','real sheet capability');
  const noSheetOverflow=`(()=>{const dock=document.querySelector('.right-dock'),scroll=dock?.querySelector('.inspector-scroll');if(!dock||!scroll||dock.scrollWidth>dock.clientWidth+1||scroll.scrollWidth>scroll.clientWidth+1)return false;
    return Array.from(document.querySelectorAll('.sheet-template')).every(card=>{const radio=card.querySelector('input[type=radio]'),text=card.querySelector('span'),r=card.getBoundingClientRect(),t=text?.getBoundingClientRect();return radio&&radio.getBoundingClientRect().width<=20&&t&&t.right<=r.right+1&&t.width>50;});
   })()`;
  assert.ok(await evaluate(noSheetOverflow),'desktop sheet cards fit inspector, radio has explicit size');
  await screenshot('sheet-template-desktop');
  await click('#viewRegion');
  if(sheetCaps.series_modes?.includes('custom'))await chooseByAria('Тип листа','custom');
  await enter('input[aria-label="Размер листа в пикселях"]','1000');
  await enter('input[aria-label="Плотность DPI"]','96');
  await enter('input[aria-label="Название картографического листа"]','Проверка листа');
  await until('document.querySelector("#sheetPlan")?.disabled===false','valid sheet request');
  await evaluate(`(()=>{window.__sheetPlanRequests=[];const original=window.fetch;window.fetch=async (input,init)=>{const response=await original(input,init);if(String(input).includes('/exports/sheets/plan')){let body=null;try{body=JSON.parse(init?.body||'null');}catch{}const result=await response.clone().text();window.__sheetPlanRequests.push({status:response.status,body,response:result.slice(0,2000)});}return response;};return true;})()`);
  await click('#sheetPlan');
  try{await until('!!document.querySelector(".sheet-plan") && document.querySelector("#exportSheet")?.disabled===false','native sheet plan');}catch(error){
   console.error('NATIVE SHEET PLAN ACTUAL DIAGNOSTIC',JSON.stringify(await evaluate('({requests:window.__sheetPlanRequests,zoom:document.querySelector("#zoomLabel")?.innerText,coords:document.querySelector("#coords")?.innerText,panel:document.querySelector(".sheet-panel")?.innerText})')));
   throw error;
  }
  const actualSheetRequests=await evaluate('window.__sheetPlanRequests');
  const actualSheetRequest=actualSheetRequests.find(r=>r.status===200)?.body;
  assert.ok(actualSheetRequest&&Math.abs(actualSheetRequest.center[0]-configuredView.lon)<.01&&Math.abs(actualSheetRequest.center[1]-configuredView.lat)<.01,'native sheet plan uses actual configured map extent');
  assert.ok(await evaluate('document.querySelector(".sheet-plan").textContent.includes("EPSG:") && document.querySelector(".sheet-plan").textContent.includes("1000 × 1000 px") && document.querySelector(".sheet-plan").textContent.includes("96 DPI")'));
  await evaluate('document.querySelector(".sheet-plan").scrollIntoView({block:"center",inline:"nearest"});true');
  assert.ok(await evaluate(noSheetOverflow),'confirmed desktop sheet plan fits inspector');
  await screenshot('sheet-plan-desktop');
  await send('Page.setDownloadBehavior',{behavior:'allow',downloadPath:profile});
  await click('#exportSheet');
  await waitFor(()=>evaluate('document.querySelector(".sheet-panel .notice")?.textContent.includes("Получен оригинал 1000 × 1000 px")'),'real sheet original download',800);
  const downloaded=await waitFor(async()=>{try{return await readFile(join(profile,'topographic-soviet-25000-1000x1000.png'));}catch{return null;}},'physical PNG download',200);
  assert.deepEqual(Array.from(downloaded.subarray(0,8)),[137,80,78,71,13,10,26,10]);
  assert.equal(downloaded.readUInt32BE(16),1000);assert.equal(downloaded.readUInt32BE(20),1000);
  assert.equal(downloaded.subarray(37,41).toString('ascii'),'pHYs');assert.equal(downloaded.readUInt32BE(41),Math.round(96/.0254));assert.equal(downloaded.readUInt32BE(45),Math.round(96/.0254));assert.equal(downloaded[49],1);
  await viewport(390,844);
  if(!await evaluate('!!document.querySelector(".right-dock.drawer-open")'))await click('button[aria-label="Инспектор"]');
  await until('!!document.querySelector(".right-dock.drawer-open")','sheet mobile inspector');
  assert.ok(await evaluate(noOverflow));
  assert.ok(await evaluate(noSheetOverflow),'mobile sheet cards and full inspector have no horizontal overflow');
  await evaluate('document.querySelector(".inspector-scroll").scrollTop=0;true');
  await screenshot('sheet-template-mobile');
  await evaluate('document.querySelector(".sheet-plan").scrollIntoView({block:"center",inline:"nearest"});true');
  await screenshot('sheet-plan-mobile');
  await click('input[name="sheet-template"][value="american"]');
  await chooseByAria('Масштаб листа','24000');
  if(sheetCaps.series_modes?.includes('auto'))await chooseByAria('Тип листа','auto');
  await until('document.querySelector("select[aria-label=\\"Масштаб листа\\"]").value==="24000"','American quadrangle scale selected');
  await click('button[aria-label="Разрешение листа 10000 пикселей"]');
  await enter('input[aria-label="Плотность DPI"]','300');
  await evaluate(`(()=>{const e=document.querySelector('select[aria-label="Порядок слоёв листа"]');e.value='civil';e.dispatchEvent(new Event('change',{bubbles:true}));return true;})()`);
  await click('#sheetPlan');
  await until('!!document.querySelector(".sheet-plan") && document.querySelector("#exportSheet")?.disabled===false','adapted American quadrangle plan in Moscow');
  assert.ok(await evaluate('document.querySelector(".sheet-plan").textContent.includes("EPSG:32637") && document.querySelector(".sheet-plan").textContent.includes("10000 × 10000 px")'),'international USGS-inspired plan uses WGS84/UTM, not NAD83');
  assert.ok(await evaluate('Array.from(document.querySelectorAll(".sheet-plan summary")).some(el=>el.textContent.includes("Фактический порядок"))'));
  await screenshot('sheet-american-plan-mobile');
  if(sheetCaps.series_modes?.includes('auto')){
   await click('input[name="sheet-template"][value="soviet"]');
   await until('!!document.querySelector("select[aria-label=\\"Система координат листа\\"] option[value=gsk2011]")','modern GSK2011 sheet option');
   await chooseByAria('Система координат листа','gsk2011');await chooseByAria('Тип листа','auto');await chooseByAria('Масштаб листа','25000');
   await click('button[aria-label="Разрешение листа 2000 пикселей"]');
   await click('#sheetPlan');
   await until('!!document.querySelector(".sheet-plan") && document.querySelector("#exportSheet")?.disabled===false','indexed GSK2011 sheet plan');
   assert.ok(await evaluate('document.querySelector(".sheet-plan").textContent.includes("Номенклатура") && document.querySelector(".sheet-plan").textContent.includes("Разграфка ГСК-2011")'));
   assert.ok(await evaluate(noSheetOverflow),'indexed sheet plan fits mobile inspector');
   await evaluate('document.querySelector(".sheet-plan").scrollIntoView({block:"center",inline:"nearest"});true');
   await screenshot('sheet-gsk2011-index-mobile');
  }
  // Regression: Soviet styling is global, but SK42/GSK2011 CRS areas
  // are not. Use actual Monaco coordinates with the synthetic CI layers.
  // Every UTM zone must be present in both hemispheres of installed PROJ.
  const globalRegistry=await evaluate("fetch('/wms/projections').then(r=>r.json())");
  for(let z=1;z<=60;z++){
   for(const base of [32600,32700]){
    const record=globalRegistry.projections.find(p=>p.crs==='EPSG:'+(base+z));
    assert.ok(record&&record.family==='utm_wgs84'&&record.zone===z,'installed UTM '+(base+z));
    assert.equal(record.central_meridian,6*z-183);
   }
  }
  await click('input[name="sheet-template"][value="european"]');
  await click('input[name="sheet-template"][value="soviet"]');
  await chooseByAria('Тип листа','auto');
  await chooseByAria('Масштаб листа','25000');
  await enter('input[aria-label="Долгота центра листа"]','7.4234712');
  await enter('input[aria-label="Широта центра листа"]','43.7383034');
  await enter('input[aria-label="Размер листа в пикселях"]','1000');
  await enter('input[aria-label="Плотность DPI"]','96');
  await click('#sheetPlan');
  await until('!!document.querySelector(".sheet-plan") && document.querySelector("#exportSheet")?.disabled===false','Monaco Soviet auto fallback');
  assert.ok(await evaluate('document.querySelector(".sheet-plan").textContent.includes("EPSG:32632") && document.querySelector(".sheet-plan").textContent.includes("Адаптированный метрический лист") && !document.querySelector(".sheet-plan").textContent.includes("Номенклатура")'),'Monaco Soviet style uses actual UTM32N, no fake indexed SK42');
  await evaluate('document.querySelector(".sheet-plan").scrollIntoView({block:"center",inline:"nearest"});true');
  await screenshot('sheet-soviet-monaco-auto-mobile');
  await rm(join(profile,'topographic-soviet-25000-1000x1000.png'),{force:true});
  await click('#exportSheet');
  await waitFor(()=>evaluate('document.querySelector(".sheet-panel .notice")?.textContent.includes("Получен оригинал 1000 × 1000 px")'),'Monaco Soviet fallback original PNG',800);
  const monacoPng=await waitFor(async()=>{try{return await readFile(join(profile,'topographic-soviet-25000-1000x1000.png'));}catch{return null;}},'physical Monaco fallback PNG',200);
  assert.equal(monacoPng.readUInt32BE(16),1000);assert.equal(monacoPng.readUInt32BE(20),1000);
  assert.equal(monacoPng.readUInt32BE(41),Math.round(96/.0254));

  await chooseByAria('Система координат листа','utm_wgs84');
  assert.ok(await evaluate('document.querySelectorAll(\'select[aria-label="Зона листа"] optgroup\').length===2 && document.querySelectorAll(\'select[aria-label="Зона листа"] optgroup option\').length===120'),'UTM picker has 60 zones per hemisphere');
  await chooseByAria('Зона листа','EPSG:32632');
  await click('#sheetPlan');
  await until('!!document.querySelector(".sheet-plan") && document.querySelector("#exportSheet")?.disabled===false','Monaco explicit UTM32N');
  assert.ok(await evaluate('document.querySelector(".sheet-plan").textContent.includes("EPSG:32632")'));
  // An explicit UTM32S is invalid for this northern centre; no fallback.
  await chooseByAria('Зона листа','EPSG:32732');
  await click('#sheetPlan');
  await until('document.querySelector(".sheet-panel [role=alert]")?.textContent.includes("HTTP 400")','opposite hemisphere rejected');
  assert.equal(await evaluate('!!document.querySelector(".sheet-plan")'),false);
  // Southern centre auto-selects UTM 32S.
  await chooseByAria('Зона листа','');
  await enter('input[aria-label="Широта центра листа"]','-43.7383034');
  await click('#sheetPlan');
  await until('!!document.querySelector(".sheet-plan") && document.querySelector("#exportSheet")?.disabled===false','southern UTM auto hemisphere');
  assert.ok(await evaluate('document.querySelector(".sheet-plan").textContent.includes("EPSG:32732")'));
  console.log('STUDIO GLOBAL SHEET PASS: actual 120 UTM codes, Monaco Soviet auto and explicit UTM32N, wrong hemisphere rejected, southern UTM32S.');
  console.log('STUDIO SHEET BROWSER PASS: real native plan, exact original 1000x1000 PNG downloaded, CRS/DPI display, adapted international American plan at 10000px, mobile');
 }else{
  await until('document.querySelector(".sheet-panel .notice")?.textContent.includes("сервер")','unavailable sheet capability disclosed');
  assert.equal(await evaluate('!!document.querySelector("#exportSheet")'),false);
  console.log('STUDIO SHEET BROWSER: native capability unavailable; no fabricated export, technical mode remains');
 }
 await viewport(1440,900);await clickText('.workspace-nav>button','Карта');
 await click('.topbar button[aria-label="Создать тайлы и PNG"]');
 await until('!!document.querySelector("#export-technical-panel") && !!document.querySelector("#exportWms")','technical export inspector mounted');
 assert.ok(await evaluate('!document.querySelector("#export-technical-panel").hidden && !!document.querySelector("#exportWms")'));
 // WMS remains standard one-BBOX GetMap, not a sheet or a ZIP. The actual
 // native capability must authorize any dimension above 2048.
 await viewport(1440,900);
 const wmsAvailable=await evaluate(`fetch('/wms/capabilities').then(async r=>r.ok&&(await r.json()).available===true).catch(()=>false)`);
 const wmsWidth='input[aria-label="Ширина WMS, px"]',wmsHeight='input[aria-label="Высота WMS, px"]';
 if(wmsAvailable){
  await until(`document.querySelector(${JSON.stringify(wmsWidth)})?.max==="10000"`,'native 10k WMS limits');
  await click('#viewRegion');
  await until('Array.from(document.querySelectorAll(".region-grid input")).every(e=>e.value.trim()!=="")','selected WMS region');
  const current=await evaluate('Array.from(document.querySelectorAll(".region-grid input")).map(e=>Number(e.value))');
  const cx=(current[0]+current[2])/2,cy=(current[1]+current[3])/2,sourceMpp=2*20037508.342789244/(256*2**17);
  if(!await evaluate('document.querySelector(".region-grid")?.closest("details")?.open'))await clickText('.export-pane summary','Координаты области');
  async function exactRegion(width,height){
   const b=[cx-width*sourceMpp/2,cy-height*sourceMpp/2,cx+width*sourceMpp/2,cy+height*sourceMpp/2];
   for(let i=0;i<4;i++)await enter('.region-grid label:nth-child('+(i+1)+') input',String(b[i]));
   await clickText('.export-pane button','Применить границы');
   return b;
  }
  const exact=await exactRegion(2049,1024);
  await enter(wmsWidth,'2049');await enter(wmsHeight,'1024');
  await until('document.querySelector("#exportWms")?.disabled===false','large WMS request admissible');
  await evaluate(`(()=>{
   window.__wmsRequests=[];const original=window.fetch;
   window.fetch=async (input,init)=>{
    const u=new URL(String(input),location.href),track=u.pathname.endsWith('/wms')&&u.searchParams.get('REQUEST')==='GetMap';
    const entry=track?{url:u.href,method:init?.method??'GET'}:null;if(entry)window.__wmsRequests.push(entry);
    const r=await original(input,init);if(entry){entry.status=r.status;entry.png=r.headers.get('content-type')?.includes('image/png');}return r;
   };return true;
  })()`);
  await send('Page.setDownloadBehavior',{behavior:'allow',downloadPath:profile});
  await click('#exportWms');
  await waitFor(()=>evaluate('Array.from(document.querySelectorAll(".export-pane .notice")).some(e=>e.textContent.includes("Получен один WMS PNG 2049 × 1024 px"))'),'native one large WMS PNG',1000);
  const wmsDownloaded=await waitFor(async()=>{try{return await readFile(join(profile,'map-wms-2049x1024.png'));}catch{return null;}},'physical large WMS file',200);
  assert.deepEqual(Array.from(wmsDownloaded.subarray(0,8)),[137,80,78,71,13,10,26,10]);
  assert.equal(wmsDownloaded.readUInt32BE(16),2049);assert.equal(wmsDownloaded.readUInt32BE(20),1024);
  const requests=await evaluate('window.__wmsRequests');
  assert.equal(requests.length,1);assert.equal(requests[0].method,'GET');assert.equal(requests[0].status,200);assert.equal(requests[0].png,true);
  const query=new URL(requests[0].url).searchParams;
  assert.equal(query.get('BBOX'),exact.join(','));assert.equal(query.get('WIDTH'),'2049');assert.equal(query.get('HEIGHT'),'1024');
  await screenshot('wms-large-original-desktop');
  await enter(wmsWidth,'10000');await enter(wmsHeight,'10000');await exactRegion(10000,10000);
  await until('document.querySelector("#exportWms")?.disabled===false','exact 10k controls accepted without downloading 10k in browser');
  await enter(wmsWidth,'10001');
  await until('document.querySelector("#exportWms")?.disabled===true','10001 rejected');
  await enter(wmsWidth,'10000');
  await until('document.querySelector("#exportWms")?.disabled===false','10000 valid again');
  const registry=await evaluate(`fetch('/wms/projections').then(r=>r.ok?r.json():null).catch(()=>null)`);
  if(Array.isArray(registry?.projections)&&registry.projections.some(p=>p.family==='gsk2011')){
   await until('!!document.querySelector("select[aria-label=\\"Проекция WMS\\"] option[value=gsk2011]")','actual installed GSK2011 registry option');
   await chooseByAria('Проекция WMS','gsk2011');await chooseByAria('Версия WMS','1.3.0');
   await enter(wmsWidth,'512');await enter(wmsHeight,'512');await exactRegion(512,512);
   await evaluate(`(()=>{
    const original=window.fetch;
    window.fetch=async (input,init)=>{const u=new URL(String(input),location.href),r=await original(input,init);if(u.pathname.endsWith('/wms/plan')&&r.ok){window.__projectedWmsPlan=await r.clone().json();}return r;};return true;
   })()`);
   await click('#wmsProjectionPlan');
   await until('!!document.querySelector("[aria-label=\\"Подтверждённая проекция WMS\\"]") && document.querySelector("#exportWms")?.disabled===false','native automatic WMS zone plan');
   const autoPlan=await evaluate('window.__projectedWmsPlan');
   assert.equal(autoPlan.zone,7);assert.equal(autoPlan.axis_order,'north_east');
   assert.deepEqual(autoPlan.wms_bbox,[autoPlan.projected_bbox[1],autoPlan.projected_bbox[0],autoPlan.projected_bbox[3],autoPlan.projected_bbox[2]]);
   await chooseByAria('Зона WMS',autoPlan.crs);await click('#wmsProjectionPlan');
   await until('!!document.querySelector("[aria-label=\\"Подтверждённая проекция WMS\\"]") && document.querySelector("#exportWms")?.disabled===false','native manual WMS zone plan');
   const manualPlan=await evaluate('window.__projectedWmsPlan');assert.equal(manualPlan.crs,autoPlan.crs);
   await click('#exportWms');
   await waitFor(()=>evaluate('Array.from(document.querySelectorAll(".export-pane .notice")).some(e=>e.textContent.includes("Получен один WMS PNG 512 × 512 px"))'),'projected native WMS original',1000);
   const projectedFile=await waitFor(async()=>{try{return await readFile(join(profile,'map-wms-512x512.png'));}catch{return null;}},'physical projected PNG',200);
   assert.equal(projectedFile.readUInt32BE(16),512);assert.equal(projectedFile.readUInt32BE(20),512);
   const q=new URL((await evaluate('window.__wmsRequests'))[1].url).searchParams;
   assert.equal(q.get('VERSION'),'1.3.0');assert.equal(q.get('CRS'),manualPlan.crs);assert.equal(q.get('BBOX'),manualPlan.wms_bbox.join(','));
   await evaluate('document.querySelector("#wmsProjectionPlan")?.nextElementSibling?.scrollIntoView({block:"center",inline:"nearest"});true');
   await screenshot('wms-projected-gsk2011-desktop');
   const wrong=registry.projections.find(p=>p.family==='gsk2011'&&p.zone!==7);
   if(wrong){await chooseByAria('Зона WMS',wrong.crs);await click('#wmsProjectionPlan');await until('Array.from(document.querySelectorAll(".export-pane .notice")).some(e=>e.textContent.includes("Не удалось подтвердить зону"))','invalid manual zone rejected');assert.ok(await evaluate('document.querySelector("#exportWms").disabled'));}
   console.log('STUDIO WMS PROJECTION BROWSER PASS: actual GSK2011 registry, auto and manual zone7, WMS1.3 north/east axis, one original PNG, wrong zone rejection');
   await chooseByAria('Проекция WMS','mercator');await chooseByAria('Версия WMS','1.1.1');
   await enter(wmsWidth,'10000');await enter(wmsHeight,'10000');await exactRegion(10000,10000);
  }

  await viewport(390,844);if(!await evaluate('!!document.querySelector(".right-dock.drawer-open")'))await click('button[aria-label="Инспектор"]');
  assert.ok(await evaluate(noOverflow));await evaluate('document.querySelector("#wmsCapability").scrollIntoView({block:"center",inline:"nearest"});true');await screenshot('wms-10000-controls-mobile');
  console.log('STUDIO WMS LARGE BROWSER PASS: one exact native GET BBOX, original 2049x1024 PNG, capability-driven 10000 validation, mobile');
 }else{
  await until(`document.querySelector(${JSON.stringify(wmsWidth)})?.max==="2048"`,'conservative WMS fallback');
  await enter(wmsWidth,'2049');await enter(wmsHeight,'1024');
  assert.ok(await evaluate('document.querySelector("#exportWms").disabled'));
  console.log('STUDIO WMS BROWSER: large capability unavailable, preserves 2048 fallback');
 }
 assert.deepEqual(exceptions,[],'no unhandled browser exceptions');
 console.log('STUDIO GUIDE BROWSER PASS: desktop/mobile guide, search, Escape, project fallback, real export tab, docs links and no overflow');
} catch(error){console.error(stderr);throw error;}
finally{
 socket?.close();child.kill('SIGTERM');
 if(child.exitCode===null)await Promise.race([new Promise(resolve=>child.once('exit',resolve)),delay(2000)]);
 if(child.exitCode===null)child.kill('SIGKILL');
 await rm(profile,{recursive:true,force:true}).catch(()=>{});
}
