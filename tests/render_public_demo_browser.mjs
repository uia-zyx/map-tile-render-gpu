// Real OpenLayers production view against the CPU/memory-constrained image.
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join,dirname} from 'node:path';
import assert from 'node:assert/strict';
const base=process.argv[2]??'http://127.0.0.1:10000';
const output=process.argv[3]??null;
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium','chromium-browser'].map(name=>spawnSync('which',[name],{encoding:'utf8'}).stdout?.trim()).find(Boolean);
assert.ok(chrome,'A system Chrome/Chromium is required for the actual public-view browser smoke');
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function waitFor(fn,label,seconds=180){
 const until=Date.now()+seconds*1000;let last;
 while(Date.now()<until){try{const result=await fn();if(result)return result;}catch(error){last=error;}await delay(400);}
 throw Error('Timed out: '+label+(last?' ('+last.message+')':''));
}
const profile=await mkdtemp(join(tmpdir(),'render-demo-chrome-'));
const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--no-first-run','--no-default-browser-check','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});
let stderr='',socket;
child.stderr.on('data',data=>{stderr=(stderr+data.toString()).slice(-8000);});
try{
 const port=await waitFor(async()=>Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0]),'CDP port',30);
 const pages=await (await fetch('http://127.0.0.1:'+port+'/json/list')).json();
 const page=pages.find(item=>item.type==='page');
 assert.ok(page?.webSocketDebuggerUrl);
 socket=new WebSocket(page.webSocketDebuggerUrl);
 await new Promise((resolve,reject)=>{socket.addEventListener('open',resolve,{once:true});socket.addEventListener('error',reject,{once:true});});
 let seq=0;const pending=new Map(),exceptions=[];
 socket.addEventListener('message',event=>{
  const msg=JSON.parse(event.data);
  if(msg.method==='Runtime.exceptionThrown')exceptions.push(msg.params?.exceptionDetails?.exception?.description??msg.params?.exceptionDetails?.text??'unknown exception');
  const promise=pending.get(msg.id);
  if(promise){pending.delete(msg.id);clearTimeout(promise.timer);msg.error?promise.reject(Error(JSON.stringify(msg.error))):promise.resolve(msg.result);}
 });
 function send(method,params={}){
  return new Promise((resolve,reject)=>{const id=++seq,timer=setTimeout(()=>{pending.delete(id);reject(Error('CDP timeout: '+method));},20000);pending.set(id,{resolve,reject,timer});socket.send(JSON.stringify({id,method,params}));});
 }
 async function evaluate(expression){
  const result=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});
  if(result.exceptionDetails)throw Error(result.exceptionDetails.exception?.description??result.exceptionDetails.text);
  return result.result?.value;
 }
 await send('Page.enable');await send('Runtime.enable');
 await send('Emulation.setDeviceMetricsOverride',{width:1024,height:640,deviceScaleFactor:1,mobile:false});
 const start=Date.now();
 await send('Page.navigate',{url:base+'/studio'});
 const actual=await waitFor(()=>evaluate(`(()=>{
  const tile=document.querySelector('#tileStatus')?.textContent??'';
  const zoom=document.querySelector('#zoomLabel')?.textContent??'';
  if(!/^PNG · [1-9][0-9]* получено$/.test(tile)||zoom!=='z15'||document.querySelector('.map-tile-error'))return null;
  const attribution=document.querySelector('.map-attribution')?.textContent??'';
  if(!attribution.includes('OpenStreetMap')||!attribution.includes('Copernicus'))return null;
  const canvas=document.querySelector('#map canvas');
  if(!canvas||!canvas.width||!canvas.height)return null;
  const data=canvas.getContext('2d').getImageData(0,0,canvas.width,canvas.height).data;
  const colors=new Set();
  for(let offset=0;offset<data.length;offset+=64){if(data[offset+3])colors.add(data[offset]+','+data[offset+1]+','+data[offset+2]);if(colors.size>20)break;}
  return colors.size>20?{tile,zoom,colors:colors.size}:null;
 })()`),'real Monaco tiles and nontrivial canvas',180);
 assert.deepEqual(exceptions,[],'no unhandled browser exceptions');
 assert.ok(await evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1'));
 assert.ok(await evaluate('!!document.querySelector(".guide-launch")'));
 if(output){await mkdir(dirname(output),{recursive:true});const image=await send('Page.captureScreenshot',{format:'png'});await writeFile(output,Buffer.from(image.data,'base64'));}
 console.log('PUBLIC DEMO BROWSER PASS: '+JSON.stringify(actual)+' in '+((Date.now()-start)/1000).toFixed(3)+'s on constrained renderer');
}catch(error){console.error(stderr);throw error;}
finally{
 socket?.close();child.kill('SIGTERM');
 if(child.exitCode===null)await Promise.race([new Promise(resolve=>child.once('exit',resolve)),delay(2000)]);
 if(child.exitCode===null)child.kill('SIGKILL');
 await rm(profile,{recursive:true,force:true}).catch(()=>{});
}
