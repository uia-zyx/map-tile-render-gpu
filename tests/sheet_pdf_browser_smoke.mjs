// Real served Studio (not a mocked API) with system Chromium and CDP.
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm,copyFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';
const base=process.argv[2]??'http://127.0.0.1:8080',output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(n=>spawnSync('which',[n],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
assert.ok(chrome,'system Chromium required for PDF browser proof');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
async function waitFor(fn,label,attempts=240){for(let i=0;i<attempts;i++){try{const v=await fn();if(v)return v;}catch{}await sleep(250);}throw Error('Timed out: '+label);}
const profile=await mkdtemp(join(tmpdir(),'hybrid-sheet-browser-'));
const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});
let socket;
try{
 const port=await waitFor(async()=>Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0]),'CDP');
 const pages=await (await fetch('http://127.0.0.1:'+port+'/json/list')).json();
 socket=new WebSocket(pages.find(x=>x.type==='page').webSocketDebuggerUrl);
 await new Promise((resolve,reject)=>{socket.addEventListener('open',resolve,{once:true});socket.addEventListener('error',reject,{once:true});});
 let seq=0;const pending=new Map(),errors=[];
 socket.addEventListener('message',e=>{const m=JSON.parse(e.data);if(m.method==='Runtime.exceptionThrown')errors.push(m.params.exceptionDetails.text);const job=pending.get(m.id);if(job){clearTimeout(job.timer);pending.delete(m.id);m.error?job.reject(Error(JSON.stringify(m.error))):job.resolve(m.result);}});
 function send(method,params={}){return new Promise((resolve,reject)=>{const id=++seq,timer=setTimeout(()=>{pending.delete(id);reject(Error('CDP timeout '+method));},20000);pending.set(id,{resolve,reject,timer});socket.send(JSON.stringify({id,method,params}));});}
 async function evaluate(expression){const r=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});if(r.exceptionDetails)throw Error(r.exceptionDetails.text);return r.result?.value;}
 const until=(expression,label,attempts)=>waitFor(()=>evaluate(expression),label,attempts);
 const click=selector=>evaluate('(()=>{const e=document.querySelector('+JSON.stringify(selector)+');if(!e)throw Error("missing "+'+JSON.stringify(selector)+');e.click();return true})()');
 const clickText=(selector,needle)=>evaluate('(()=>{const e=Array.from(document.querySelectorAll('+JSON.stringify(selector)+')).find(x=>x.textContent.includes('+JSON.stringify(needle)+'));if(!e)throw Error("missing button");e.click();return true})()');
 const choose=(label,value)=>evaluate('(()=>{const e=Array.from(document.querySelectorAll("select")).find(x=>x.getAttribute("aria-label")==='+JSON.stringify(label)+');if(!e)throw Error("missing select");e.value='+JSON.stringify(value)+';e.dispatchEvent(new Event("change",{bubbles:true}));return true})()');
 const enter=(label,value)=>evaluate('(()=>{const e=Array.from(document.querySelectorAll("input")).find(x=>x.getAttribute("aria-label")==='+JSON.stringify(label)+');if(!e)throw Error("missing field");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(e,'+JSON.stringify(value)+');e.dispatchEvent(new Event("input",{bubbles:true}));return true})()');
 await send('Page.enable');await send('Runtime.enable');
 await send('Emulation.setDeviceMetricsOverride',{width:1440,height:900,deviceScaleFactor:1,mobile:false});
 if(output)await mkdir(output,{recursive:true});
 for(const lang of ['ru','en']){
  const ru=lang==='ru',url=base.replace(/\/$/,'')+'/studio?guide=export&lang='+lang;
  const lng=await send('Page.addScriptToEvaluateOnNewDocument',{source:'try{localStorage.setItem("map-tile-gpu.language",'+JSON.stringify(lang)+')}catch{}'});
  await send('Page.navigate',{url});
  await until('location.href==='+JSON.stringify(url)+' && document.readyState==="complete"','navigation '+lang);
  await until('!!document.querySelector(".studio-guide[open]")','export guide '+lang);
  await send('Page.removeScriptToEvaluateOnNewDocument',{identifier:lng.identifier});
  await clickText('.studio-guide-lesson button',ru?'Открыть экспорт':'Open export');
  await until('!!document.querySelector("#sheetPlan")','real sheet capability');
  await click('#viewRegion');
  await choose(ru?'Формат файла листа':'Sheet file format','pdf');
  await choose(ru?'Тип листа':'Sheet type','custom');
  await enter(ru?'Размер листа в пикселях':'Sheet size in pixels','1000');
  await enter(ru?'Плотность DPI':'DPI density','96');
  await enter(ru?'Долгота центра листа':'Sheet center longitude','37.6');
  await enter(ru?'Широта центра листа':'Sheet center latitude','55.75');
  await enter(ru?'Название картографического листа':'Map sheet title','PDF '+lang);
  await until('document.querySelector("#sheetPlan")?.disabled===false','valid PDF request '+lang);
  await click('#sheetPlan');
  await until('!!document.querySelector(".sheet-plan") && document.querySelector("#exportSheet")?.disabled===false','native PDF plan '+lang);
  assert.ok(await evaluate('document.querySelector("#exportSheet").textContent.includes("PDF")'));
  await evaluate('document.querySelector("#exportSheet").scrollIntoView({block:"center"});true');
  if(output){const image=await send('Page.captureScreenshot',{format:'png'});await writeFile(join(output,'sheet-pdf-'+lang+'.png'),Buffer.from(image.data,'base64'));}
  const downloadDir=join(profile,lang);await mkdir(downloadDir);await send('Page.setDownloadBehavior',{behavior:'allow',downloadPath:downloadDir});
  await click('#exportSheet');
  await until('document.querySelector(".sheet-panel .notice")?.textContent.includes('+JSON.stringify(ru?'Получен PDF':'PDF received')+')','real PDF download '+lang,1200);
  const filename=join(downloadDir,'topographic-soviet-25000-1000.pdf');
  const bytes=await waitFor(()=>readFile(filename),'PDF bytes '+lang);
  assert.equal(bytes.subarray(0,5).toString(),'%PDF-');assert.match(bytes.subarray(-4096).toString(),/%%EOF\s*$/);
  if(output)await copyFile(filename,join(output,'sheet-pdf-'+lang+'.pdf'));
  console.log('PASS actual served Studio PDF download',lang,bytes.length);
 }
 assert.deepEqual(errors,[]);
}catch(error){if(output && socket?.readyState===WebSocket.OPEN){console.error('Browser check error:',error.message);}throw error;}finally{socket?.close();child.kill();await sleep(250);await rm(profile,{recursive:true,force:true,maxRetries:3});}
