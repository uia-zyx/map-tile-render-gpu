// Real built application in system Chromium via CDP (no extra npm dependencies).
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const base=process.argv[2]??'http://127.0.0.1:8080';
const output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
if(!chrome)throw Error('Chromium is required for place search browser verification');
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
  return evaluate('(()=>{const el=document.querySelector('+JSON.stringify(selector)+');if(!el)throw Error("missing search");el.focus({preventScroll:true});Object.getOwnPropertyDescriptor(el instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:HTMLInputElement.prototype,"value").set.call(el,'+JSON.stringify(value)+');el.dispatchEvent(new Event("input",{bubbles:true}));return true;})()');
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
 await navigate('/studio?project=searchfixture&workspace=map&lang=ru');
 await until("document.querySelector('#health')?.dataset.status==='ok'&&!!document.querySelector('.studio-project-title .studio-save')",'native project ready');
 const saved=await evaluate("fetch('/api/projects/searchfixture').then(r=>r.json())");
 const publicUi=process.argv[4]==='public-ui';
 const instrument=`(()=>{window.__searchPosts=0;const old=window.fetch;window.fetch=function(url,opts){const path=String(url).split('?')[0];if(path==='/search/places'&&opts?.method==='POST')window.__searchPosts++;if(${publicUi}&&path==='/search/places/status')return Promise.resolve(new Response(JSON.stringify({enabled:true,mode:'public',reason:'ready'}),{headers:{'content-type':'application/json'}}));return old.apply(this,arguments)};return true})()`;
 await evaluate(instrument);
 assert.ok(!await evaluate("document.querySelector('.place-search')"));
 if(process.argv[4]==='disabled'){
  await click('button[aria-label="Поиск места"]');
  await until("document.querySelector('.place-search')?.textContent.includes('MAP_NOMINATIM_ENDPOINT')&&document.querySelector('.place-search')?.textContent.includes('MAP_NOMINATIM_PUBLIC=1')&&!!document.querySelector('.place-search a[href*=nominatim]')&&document.querySelector('.place-search-submit').disabled&&!document.querySelector('.search-provider-info').open",'disabled search remains visible with setup hint');
  await enter('.place-search input','Тула');
  await send('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
  await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
  await delay(250);assert.equal(await evaluate('window.__searchPosts'),0,'disabled search sends no query');
  await screenshot('place-search-disabled-ru');
  await click('button[aria-label="Закрыть поиск"]');await until("!document.querySelector('.place-search')&&!!document.querySelector('#map')",'disabled search does not interrupt the map');
  assert.deepEqual(exceptions,[]);console.log('PLACE SEARCH DISABLED BROWSER PASS: visible icon, operator setup hint, no outbound search.');
 }else{
 await click('button[aria-label="Поиск места"]');
 await until("document.activeElement===document.querySelector('.place-search input')",'search opens and focuses the input');
 if(publicUi){
  await until("document.querySelector('.search-provider-info-body')?.textContent.includes('Nominatim')&&document.querySelector('.search-provider-info-body')?.textContent.includes('личные данные')&&!!document.querySelector('.search-provider-info-body a[href*=\"nominatim\"]')&&!!document.querySelector('.search-provider-info-body a[href*=\"copyright\"]')&&!document.querySelector('.search-provider-info').open",'public policy, privacy and attribution appear before submission');
  assert.equal(await evaluate('window.__searchPosts'),0);
 }
 await enter('.place-search input','Тул');
 await delay(350);
 assert.ok(!await evaluate("document.querySelector('.place-search ul')"),'typing alone does not search');
 assert.equal(await evaluate('window.__searchPosts'),0,'no autocomplete requests');
 await enter('.place-search input','Тула');
 await until("!document.querySelector('.place-search-submit').disabled&&document.activeElement===document.querySelector('.place-search input')",'search enabled and input focused');
 await send('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
 await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
 await until("document.querySelector('.place-search li button')?.textContent.includes('Тула')",'native results');
 assert.equal(await evaluate('window.__searchPosts'),1,'Enter invokes exactly one POST');
 await screenshot(publicUi?'place-search-public-ru':'place-search-ru');
 await click('.place-search li button');
 await until("!document.querySelector('.place-search')&&Number(document.querySelector('#zoomLabel').textContent.slice(1))>=9",'fit and collapse');
 await until("document.querySelector('#coords')?.textContent.includes('54.')&&document.querySelector('#coords')?.textContent.includes('37.')",'actual result view');
 const after=await evaluate("fetch('/api/projects/searchfixture').then(r=>r.json())");
 assert.deepEqual(after,saved,'search must not save or change project');
 await viewport(390,844);
 await navigate('/studio?project=searchfixture&workspace=map&lang=en');
 await evaluate(instrument);
 await until("!!document.querySelector('button[aria-label=\"Find a place\"]')",'English search');
 await click('button[aria-label="Find a place"]');
 await until("document.activeElement===document.querySelector('.place-search input')",'mobile input focus');
 if(publicUi)await until("document.querySelector('.search-provider-info-body')?.textContent.includes('Do not enter personal data')&&document.querySelector('.search-provider-info-body')?.textContent.includes('1 request/s')&&!document.querySelector('.search-provider-info').open",'public English privacy and policy');
 await enter('.place-search input','Tula');
 await until("!document.querySelector('.place-search-submit').disabled",'mobile configured');
 await delay(1100);
 await click('.place-search-submit');
 await until("document.querySelector('.place-search li button')?.textContent.includes('Tula')",'English results');
 assert.ok(await evaluate("(()=>{const b=document.querySelector('.place-search').getBoundingClientRect();return b.left>=0&&b.right<=innerWidth+1&&document.documentElement.scrollWidth<=document.documentElement.clientWidth+1})()"));
 assert.ok(await evaluate("(()=>{const p=document.querySelector('.place-search').getBoundingClientRect();const others=[document.querySelector('.drawing-tools'),document.querySelector('.map-top'),...document.querySelectorAll('.map-controls > .tool-stack')].filter(Boolean).map(e=>e.getBoundingClientRect());return others.every(b=>p.right<=b.left||b.right<=p.left||p.bottom<=b.top||b.bottom<=p.top)})()"),'mobile search does not cover map/drawing controls');
 await screenshot(publicUi?'place-search-public-en-mobile':'place-search-en-mobile');
 await evaluate("document.querySelector('.place-search input').focus();true");
 await send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
 await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
 await until("!document.querySelector('.place-search')&&document.activeElement===document.querySelector('button[aria-label=\"Find a place\"]')",'escape closes and restores focus');
 assert.deepEqual(exceptions,[]);
 console.log('PLACE SEARCH BROWSER PASS: explicit Enter/button, native result fit, project unchanged, mobile EN and Escape.');
 }
}finally{
 if(socket)socket.close();child.kill();await delay(400);await rm(profile,{recursive:true,force:true});
}
