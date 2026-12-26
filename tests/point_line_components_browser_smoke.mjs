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


 diagnose=async()=>{try{await screenshot('point-line-style-failure');console.error(await evaluate("document.body.innerText.slice(-4000)"),exceptions);}catch(e){console.error(e.message);}};
 await send('Page.enable');await send('Runtime.enable');await viewport(1440,900);
 await navigate('/studio?project=browsercomponents&workspace=map&lang=ru');
 await until("document.querySelector('#health')?.dataset.status==='ok'&&!!document.querySelector('[data-node-id=points] .layer-name')",'native project ready');
 await click('[data-node-id="points"] .layer-name');
 await until("document.querySelector('.selected-title h2')?.textContent==='Editable points'",'point layer selected');
 await clickText('summary','Составной знак');
 await clickText('button','Добавить компонент');
 await clickText('button','Добавить компонент');
 await until("!!document.querySelector('svg[aria-label=\"Предпросмотр составного знака\"]')",'point stack preview');
 await screenshot('point-stack-editor-ru');
 await clickText('.editor-actions button','Применить');
 await until('document.querySelector(".studio-project-title .pending")!==null','point draft pending');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','point project saved');
 const stack=await evaluate("fetch('/api/projects/browsercomponents').then(r=>r.json()).then(p=>p.active.nodes.find(n=>n.id==='points').style.symbol.components)");
 assert.equal(stack.length,2);assert.equal(stack[0].radius,12);assert.equal(stack[1].radius,6);
 const pixel=await evaluate("fetch('/api/projects/browsercomponents/tiles/points/2/2/2.png?renderer=cpu').then(r=>r.blob()).then(async blob=>{const img=await createImageBitmap(blob),canvas=new OffscreenCanvas(256,256),ctx=canvas.getContext('2d');ctx.drawImage(img,0,0);img.close();return Array.from(ctx.getImageData(120,130,1,1).data);})");
 assert.deepEqual(pixel,[255,255,255,255]);
 await click('[data-node-id="lines"] .layer-name');
 await until("document.querySelector('.selected-title h2')?.textContent==='Editable lines'",'line layer selected');
 await clickText('summary','Дополнительная символика линий');
 await clickText('summary','Сложный штрих');
 await clickText('label','Последовательность штрихов');
 await clickText('button','Добавить штрих');
 await screenshot('line-dash-editor-ru');
 await clickText('.editor-actions button','Применить');
 await until('document.querySelector(".studio-project-title .pending")!==null','line draft pending');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','line project saved');
 const dash=await evaluate("fetch('/api/projects/browsercomponents').then(r=>r.json()).then(p=>p.active.nodes.find(n=>n.id==='lines').style.line_options.dash_pattern)");
 assert.deepEqual(dash.segments,[8,4,2,4,3,3]);
 await evaluate(`Array.from(document.querySelectorAll('details')).find(d=>d.querySelector(':scope > summary')?.textContent.includes('Дополнительная символика линий')).open=true;true`);
 await evaluate('document.querySelector(".geometry-marker-options").open=true;true');
 await clickText('.geometry-marker-options label','Размещать символы');
 const inputNumber=async(label,value)=>evaluate(`(()=>{const e=Array.from(document.querySelectorAll('.geometry-marker-options label')).find(l=>l.textContent.includes(${JSON.stringify(label)}))?.querySelector('input[type=number]');if(!e)throw Error('Missing marker number');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,${JSON.stringify(value)});e.dispatchEvent(new Event('input',{bubbles:true}));return true;})()`);
 await inputNumber('Минимальный зум знаков','2');
 await inputNumber('Фаза знаков, px','8');
 await until('Array.from(document.querySelectorAll(".geometry-marker-options input[type=number]")).some(e=>e.value==="8")','actual interval phase control');
 await evaluate('document.querySelector(".geometry-marker-options").scrollIntoView({block:"start"});true');
 await screenshot('geometry-markers-editor-ru');
 await clickText('.editor-actions button','Применить');
 await until('document.querySelector(".studio-project-title .pending")!==null','marker draft pending');
 await click('button[aria-label="Сохранить настройки проекта"]');
 await until('document.querySelector(".studio-project-title .pending")===null','marker project saved');
 const mark=await evaluate("fetch('/api/projects/browsercomponents').then(r=>r.json()).then(p=>p.active.nodes.find(n=>n.id==='lines').style.line_options.markers)");
 assert.equal(mark.placement,'interval');assert.equal(mark.orientation,'tangent');assert.equal(mark.phase_px,8);assert.equal(mark.min_zoom,2);assert.equal(mark.components.length,2);
 const markerPixel=await evaluate("fetch('/api/projects/browsercomponents/tiles/lines/2/2/2.png?renderer=cpu').then(r=>r.blob()).then(async blob=>{const img=await createImageBitmap(blob),canvas=new OffscreenCanvas(256,256),ctx=canvas.getContext('2d');ctx.drawImage(img,0,0);img.close();return Array.from(ctx.getImageData(28,50,1,1).data);})");
 assert.deepEqual(markerPixel,[31,33,36,255],'native saved marker is painted over line stroke');

 await navigate('/studio?project=browsercomponents&workspace=map&lang=en');
 await until("!!document.querySelector('[data-node-id=points] .layer-name')",'reload saved project');
 await click('[data-node-id="points"] .layer-name');
 await viewport(390,844);
 if(!await evaluate('!!document.querySelector(".workspace-map .right-dock.drawer-open")'))await click('button[aria-label="Inspector"]');
 await until("!!document.querySelector('svg[aria-label=\"Composite marker preview\"]')",'English mobile point stack');
 assert.ok(await evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1'));
 await screenshot('point-stack-editor-en-mobile');
 await click('[data-node-id="lines"] .layer-name');
 await until('document.querySelector(".selected-title h2")?.textContent==="Editable lines"','saved marker line selected in mobile English');
 await evaluate(`Array.from(document.querySelectorAll('details')).find(d=>d.querySelector(':scope > summary')?.textContent.includes('Advanced line symbology')).open=true;true`);
 await until('document.querySelector(".geometry-marker-options")?.textContent.includes("Marker placement")','English geometry marker control');
 await evaluate('document.querySelector(".geometry-marker-options").scrollIntoView({block:"start"});true');
 await screenshot('geometry-markers-editor-en-mobile');

 assert.deepEqual(exceptions,[]);console.log('POINT LINE COMPONENTS BROWSER PASS: actual component creation, dash sequence editing, saved project/native PNG, mobile English');
}catch(e){await diagnose?.();console.error(stderr,e);throw e;}finally{socket?.close();child.kill();await delay(200);await rm(profile,{recursive:true,force:true}).catch(()=>{});}
