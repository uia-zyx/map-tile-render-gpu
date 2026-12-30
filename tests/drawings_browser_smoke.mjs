// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome)throw Error('Chromium required for actual drawing test');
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
let socket,drawDiagnostic;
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
 await send('Page.enable');await send('Runtime.enable');await send('Network.enable');
 await send('Page.addScriptToEvaluateOnNewDocument',{source:`window.__drawTrace=[];window.addEventListener('rms-drawing-debug',e=>window.__drawTrace.push(e.detail));window.addEventListener('click',e=>window.__drawTrace.push({event:'dom-click',x:e.clientX,y:e.clientY,target:e.target?.className?.baseVal??e.target?.className}),true);`});
 drawDiagnostic=()=>evaluate('({trace:window.__drawTrace,coords:document.querySelector("#coords")?.innerText,zoom:document.querySelector("#zoomLabel")?.innerText,body:document.body.innerText.slice(-6000)})');
 await viewport(1440,900);
 if(process.argv[4]==='hybrid'){
  await navigate('/studio?project=hybrid-browser&lang=ru');
  const enable='[aria-label="Добавить объекты"]',draw='[aria-label="Рисовать объект"]',cancel='[aria-label="Отменить рисование"]';
  await until(`!!document.querySelector('${enable}')&&!document.querySelector('${enable}').disabled`,'eligible existing vector edit');
  await screenshot('hybrid-layer-before');await click(enable);
  await waitFor(async()=>{const r=await fetch(base+'/api/projects/hybrid-browser');const j=await r.json();return j.active?.sources.some(s=>s.kind==='drawing'&&s.host_layer_id==='local'&&s.revision===0);},'existing layer local additions enabled');
  // The actual drawing interaction, not a direct API append.
  await until(`!!document.querySelector('${cancel}') || !!document.querySelector('${draw}')&&!document.querySelector('${draw}').disabled`,'host drawing controls ready');
  if(!await evaluate(`!!document.querySelector('${cancel}')`))await click(draw);
  await until(`!!document.querySelector('${cancel}')`,'host drawing active');
  const xy=await evaluate(`(()=>{const r=document.querySelector('.maplibregl-canvas-container').getBoundingClientRect();return {x:r.x+r.width*.55,y:r.y+r.height*.50};})()`);
  await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:xy.x,y:xy.y});await send('Input.dispatchMouseEvent',{type:'mousePressed',x:xy.x,y:xy.y,button:'left',clickCount:1});await send('Input.dispatchMouseEvent',{type:'mouseReleased',x:xy.x,y:xy.y,button:'left',clickCount:1});
  await waitFor(async()=>{const r=await fetch(base+'/api/projects/hybrid-browser');const j=await r.json();return j.active?.nodes.length===1&&j.active.nodes[0].source_id==='local-source'&&j.active.sources.some(s=>s.host_layer_id==='local'&&s.revision===1);},'real pointer addition persists in same existing layer');
  await until(`document.querySelector('.selected-title .tag')?.textContent.includes('Локальные дополнения')&&!!document.querySelector('#tileStatus')?.textContent.match(/PNG · [1-9][0-9]* получено/)&&!document.querySelector('.map-tile-error')`,'native final image and neutral addition badge');
  assert.ok(await evaluate(`document.querySelectorAll('.layer-row').length===1&&[...document.querySelectorAll('.drawing-toolbar button')].every(e=>e.textContent.trim()===''&&e.title&&e.getAttribute('aria-label'))`),'one styled layer icon-only tools');await screenshot('hybrid-local-drawing-browser');console.log('HYBRID DRAWING BROWSER PASS: existing same layer, physical pointer, persisted local additions');
 }else{
 await navigate('/studio?project=browser&lang=ru');
 const button='[aria-label="Новый рисуемый слой"]',titleInput='[aria-label="Название рисуемого слоя"]',drawButton='[aria-label="Рисовать объект"]',cancelButton='[aria-label="Отменить рисование"]';
 const present=s=>'!!document.querySelector('+JSON.stringify(s)+')';
 const enabled=s=>present(s)+' && !document.querySelector('+JSON.stringify(s)+').disabled';
 await until(enabled(button),'drawing toolbar enabled');
 await evaluate('document.querySelector('+JSON.stringify(button)+').click()');
 await until(present(titleInput),'create flyout');
 await screenshot('drawing-create-toolbar');
 await evaluate(`(()=>{const e=document.querySelector('[aria-label="Название рисуемого слоя"]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,'Browser drawing');e.dispatchEvent(new Event('input',{bubbles:true}));})()`);
 await evaluate('document.querySelector(".drawing-flyout button[type=submit]").click()');
 await until(enabled(drawButton),'created drawing selected');
 await until(`(()=>{const e=document.querySelector('.style-editor');if(!e)return false;const headings=[...e.querySelectorAll('.block-heading')].map(h=>h.textContent.trim());return headings.includes('Точки')&&!headings.some(h=>h==='Полигоны'||h==='Линии')&&!e.textContent.includes('Смешанный или неизвестный тип геометрии.')})()`,'empty point layer uses declared geometry style controls');

 assert.ok(await evaluate(`(()=>{const a=document.querySelector('[aria-label="Новый рисуемый слой"]'),b=document.querySelector('[aria-label="Рисовать объект"]'),toolbar=document.querySelector('.drawing-toolbar');const x=a.getBoundingClientRect(),y=b.getBoundingClientRect();return Math.abs(x.x-y.x)<2&&y.y>x.bottom&&[...toolbar.querySelectorAll('button')].every(e=>e.textContent.trim()===''&&e.title&&e.getAttribute('aria-label'))&&!toolbar.textContent.includes('GeoPackage')})()`),'icon-only vertical drawing groups');

 await evaluate('document.querySelector('+JSON.stringify(drawButton)+').click()');
 await until(present(cancelButton),'drawing active');
 await screenshot('drawing-active');
 const xy=await evaluate(`(()=>{const r=document.querySelector('.maplibregl-canvas-container').getBoundingClientRect();return {x:r.x+r.width*.55,y:r.y+r.height*.50};})()`);
 await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:xy.x,y:xy.y});
 await send('Input.dispatchMouseEvent',{type:'mousePressed',x:xy.x,y:xy.y,button:'left',clickCount:1});
 await send('Input.dispatchMouseEvent',{type:'mouseReleased',x:xy.x,y:xy.y,button:'left',clickCount:1});
 await waitFor(async()=>{const r=await fetch(base+'/api/projects/browser');const j=await r.json();return j.active?.sources.some(s=>s.kind==='drawing'&&s.revision===1);},'actual map click persisted');
 await until(present(drawButton),'completed drawing');
 assert.equal(await evaluate('location.search.includes("workspace=")'),false);
 await until('!!document.querySelector("#tileStatus")?.textContent.match(/PNG · [1-9][0-9]* получено/) && !document.querySelector(".map-tile-error")','native PNG loading completes');
 assert.ok(await evaluate(`!document.querySelector('#tileStatus').classList.contains('active') && !!document.querySelector('.selected-title .tag')?.textContent.includes('Редактируемый')`),'loaded maps show no persistent progress chip and neutral editable badge');
 await screenshot('drawing-point-actual');
 const menu='[aria-label="Формы и кривые"][aria-expanded]';
 assert.ok(!await evaluate(present(menu)),'point layer has no incompatible advanced shapes');
 const projectState=async()=>await (await fetch(base+'/api/projects/browser')).json();
 const createShapeLayer=async(title,kind)=>{
  await until(enabled(button),'create shape layer available');await click(button);
  await until(present(titleInput),'shape layer form');await enter(titleInput,title);
  await evaluate(`(()=>{const e=document.querySelector('[aria-label="Геометрия рисуемого слоя"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,${JSON.stringify(kind)});e.dispatchEvent(new Event('change',{bubbles:true}));})()`);
  await click('.drawing-flyout button[type=submit]');
  await until(enabled(menu),'selected shape layer compatible');
  const p=await projectState();return p.active.nodes.find(n=>n.title===title).source_id;
 };
 const openShapes=async(expected)=>{
  await until(enabled(menu),'advanced tools enabled');await click(menu);
  await until(present('#drawing-shape-panel'),'shape flyout open');
  const buttons=await evaluate(`[...document.querySelectorAll('#drawing-shape-panel button')].map(e=>[e.dataset.drawingTool,e.textContent.trim(),e.title,e.getAttribute('aria-label')])`);
  assert.deepEqual(buttons.map(b=>b[0]),expected);
  assert.ok(buttons.every(b=>b[1]===''&&b[2]&&b[3]),'icon-only compatible flyout');
 };
 const drawAt=async(clicks)=>{
  const rect=await evaluate(`(()=>{const r=document.querySelector('.maplibregl-canvas-container').getBoundingClientRect();return {x:r.x,y:r.y,w:r.width,h:r.height};})()`);
  for(const [fx,fy] of clicks){
   const x=rect.x+rect.w*fx,y=rect.y+rect.h*fy;
   await send('Input.dispatchMouseEvent',{type:'mouseMoved',x,y});
   await send('Input.dispatchMouseEvent',{type:'mousePressed',x,y,button:'left',clickCount:1});
   await send('Input.dispatchMouseEvent',{type:'mouseReleased',x,y,button:'left',clickCount:1});
   await delay(110);
  }
 };
 const revision=async id=>(await projectState()).active.sources.find(s=>s.id===id).revision;
 const arcId=await createShapeLayer('Browser arc','line');
 await openShapes(['arc']);await click('[data-drawing-tool="arc"]');await until(present(cancelButton),'arc active');
 await drawAt([[.43,.57],[.54,.57],[.65,.57]]);
 await until(enabled(menu),'invalid arc cancelled');
 assert.equal(await revision(arcId),0,'collinear arc never reaches storage');
 await openShapes(['arc']);await click('[data-drawing-tool="arc"]');await until(present(cancelButton),'valid arc active');
 await drawAt([[.43,.57],[.54,.41],[.65,.57]]);
 console.log('ARC ACTUAL CONTROL TRACE',JSON.stringify(await drawDiagnostic()));
 await waitFor(async()=>await revision(arcId)===1,'native arc persisted');
 await until(enabled(menu),'arc saved');
 await screenshot('drawing-arc-actual');
 const polygonId=await createShapeLayer('Browser shapes','polygon'),polygonTools=['circle','ellipse','rectangle','rotated_rectangle','hexagon'];
 await openShapes(polygonTools);await screenshot('drawing-shape-flyout');
 await send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape'});
 await until('!document.querySelector("#drawing-shape-panel")','escape closed shape group');
 const specs=[
  ['circle',[[.33,.34],[.39,.34]]],
  ['ellipse',[[.56,.34],[.65,.39]]],
  ['rectangle',[[.30,.60],[.41,.70]]],
  ['rotated_rectangle',[[.55,.60],[.64,.53],[.71,.66]]],
  ['hexagon',[[.75,.34],[.81,.34]]],
 ];
 for(let i=0;i<specs.length;i++){
  const [tool,clicks]=specs[i];await openShapes(polygonTools);await click('[data-drawing-tool="'+tool+'"]');
  await until(present(cancelButton),'shape active '+tool);await drawAt(clicks);
  await waitFor(async()=>await revision(polygonId)===i+1,'persisted actual '+tool);
  await until(enabled(menu),'shape saved '+tool);
 }
 await until('!!document.querySelector("#tileStatus")?.textContent.match(/PNG · [1-9][0-9]* получено/) && !document.querySelector(".map-tile-error")','native shapes rendered');
 await screenshot('drawing-shapes-actual');
 await viewport(390,844);
 await openShapes(polygonTools);
 assert.ok(await evaluate(`(()=>{const e=document.querySelector('#drawing-shape-panel'),r=e.getBoundingClientRect();return r.left>=0&&r.right<=window.innerWidth&&r.top>=0&&r.bottom<=window.innerHeight&&[...e.querySelectorAll('button')].every(b=>b.getBoundingClientRect().height>=42);})()`),'mobile icon tools fit screen and have touch-sized targets');
 await screenshot('drawing-shape-flyout-mobile');
 await send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape'});
 assert.equal(await evaluate('location.search.includes("workspace=")'),false);
 assert.deepEqual(exceptions,[]);
 console.log('DRAWING SHAPES BROWSER PASS: compatible icon-only flyouts, Escape, collinear arc rejection, actual pointer persisted arc + circle/ellipse/box/rotated box/hexagon.');
 console.log('DRAWING BROWSER PASS: on-map create, actual MapLibre pointer event and persisted native drawing, no tab navigation');
 }
} catch(e){if(drawDiagnostic)try{console.error('DRAWING ACTUAL DIAGNOSTIC',JSON.stringify(await drawDiagnostic()));}catch{}throw e;} finally {
 if(socket)socket.close();
 child.kill('SIGTERM');
 await delay(350);
 await rm(profile,{recursive:true,force:true}).catch(()=>{});
}
