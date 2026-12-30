// Actual managed OSM PBF -> PostGIS project, through the real built React/CDP UI.
import assert from 'node:assert/strict';import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,readFile,mkdir,writeFile,rm} from 'node:fs/promises';import {tmpdir} from 'node:os';import {join} from 'node:path';import {fileURLToPath} from 'node:url';
const [base,output]=process.argv.slice(2);assert.ok(base&&output);await mkdir(output,{recursive:true});
const project='/api/projects/source-groups';const create=await fetch(base+project,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({title:'Managed OSM source groups',clone_configured:true})});assert.ok(create.ok,await create.text());
const active=await (await fetch(base+project)).json(),inputs=await (await fetch(base+project+'/available-sources')).json();assert.ok(active.applied&&active.active.sources.length>30);
const physical=inputs.catalog.sources.flatMap(s=>s.tables.map(t=>[s.id,t.schema,t.table,t.geometry_column]));assert.deepEqual(physical.map(x=>x[2]).sort(),['planet_osm_line','planet_osm_point','planet_osm_polygon']);assert.ok(physical.every(x=>x[1].startsWith('map_region_')&&x[3]==='way'));
const papers=inputs.configured.filter(l=>['paper-color','paper-background'].includes(l.id));assert.equal(papers.length,2);assert.ok(papers.every(l=>l.data_source_kind==='generated'&&l.data_source_key===papers[0].data_source_key&&l.data_source_name==='paper-background.geojson'&&!('path' in l)&&!('dsn_env' in l)));assert.match(papers[0].data_source_key,/^file-\d+$/);
const leaves=active.active.nodes.flatMap(function visit(n){return n.kind==='group'?n.children.flatMap(visit):[n]});const aliases=active.active.sources;
const counts=Object.fromEntries(physical.map(([sid,schema,table,col])=>{const equivalent=inputs.catalog.sources.find(s=>s.id===sid).tables.filter(t=>t.schema===schema&&t.table===table&&t.geometry_column===col).map(t=>t.id);const ids=new Set(aliases.filter(a=>a.kind==='catalog'?a.source_id===sid&&equivalent.includes(a.table_id):inputs.configured.some(l=>l.id===a.layer_id&&l.source_id===sid&&equivalent.includes(l.table_id))).map(a=>a.id));return [table,{aliases:ids.size,layers:leaves.filter(n=>ids.has(n.source_id)).length}]}));
assert.ok(Object.values(counts).every(c=>c.aliases>0&&c.layers>0));assert.ok(counts.planet_osm_polygon.aliases>5&&counts.planet_osm_line.aliases>5);
function activateFull(path){const run=spawnSync('python3',[fileURLToPath(new URL('../examples/tests/tegola_regional_gate.py',import.meta.url)),base,path],{stdio:'inherit'});assert.equal(run.status,0,'full real regional Tegola activation');}
// Real imported OSM, actual persisted USGS project. Diagnose the exact
// same preset/cap pair which appears in the Studio user's blank map.
// Seeded project is used verbatim when present; otherwise the same preset
// constructor creates it. No style edits or automatic activation here.
const usgs='/api/projects/example-usgs-civil';
const listing=await (await fetch(base+'/api/projects')).json();
if(!listing.projects.some(p=>p.id==='example-usgs-civil')){
 const p=await fetch(base+usgs,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({title:'USGS Civil',preset:'usgs-civil'})});assert.ok(p.ok,await p.text());
}
const usgsSaved=await (await fetch(base+usgs)).json();assert.ok(usgsSaved.applied&&usgsSaved.revision);
const usgsPlans={};
for(const cap of [14,18,22]){
 const p=await fetch(base+usgs+'/tegola/plan',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({revision:usgsSaved.revision,cache_maxzoom:cap})});const raw=await p.text();assert.ok(p.ok,raw);
 const plan=JSON.parse(raw);usgsPlans[cap]=plan;
 console.log('ACTUAL_USGS_STOCK_PLAN',cap,JSON.stringify({compile_ready:plan.compile_ready,query_groups:plan.query_groups,issues:plan.issues,native_fidelity_issues:plan.native_fidelity_issues,maplibre_unsupported:plan.maplibre_unsupported,partial_preview_ready:plan.partial_preview_ready,native_confirmation_ready:plan.native_confirmation_ready}));
}
await writeFile(join(output,'usgs-stock-cap-plans.json'),JSON.stringify(usgsPlans,null,2));
assert.ok(usgsPlans[22].compile_ready&&usgsPlans[22].issues.length===0&&usgsPlans[22].native_confirmation_ready===true,'actual USGS complete managed confirmation policy: '+JSON.stringify(usgsPlans[22]));
assert.deepEqual((await (await fetch(base+usgs)).json()).active,usgsSaved.active);
activateFull(project);
const chrome=process.env.CHROME_PATH||['google-chrome','google-chrome-stable','chromium'].map(n=>spawnSync('which',[n],{encoding:'utf8'}).stdout.trim()).find(Boolean);assert.ok(chrome);
const sleep=ms=>new Promise(r=>setTimeout(r,ms));async function wait(fn,label,ms=30000){let last;const end=Date.now()+ms;while(Date.now()<end){try{if(await fn())return}catch(e){last=e}await sleep(150)}throw Error('Timed out: '+label+' '+(last?.message??''));}
const profile=await mkdtemp(join(tmpdir(),'managed-source-groups-'));const child=spawn(chrome,['--headless=new','--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:['ignore','ignore','pipe']});let socket,stderr='';child.stderr.on('data',d=>{stderr=(stderr+d.toString()).slice(-4000)});
try{
 let port;await wait(async()=>{port=Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0]);return port;},'CDP port');const pages=await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();socket=new WebSocket(pages.find(p=>p.type==='page').webSocketDebuggerUrl);await new Promise((ok,no)=>{socket.addEventListener('open',ok,{once:true});socket.addEventListener('error',no,{once:true})});
 let seq=0;const pending=new Map(),exceptions=[],usgsNetwork=[];const send=(method,params={})=>new Promise((resolve,reject)=>{const id=++seq,timer=setTimeout(()=>{pending.delete(id);reject(Error('CDP timeout '+method+' '+JSON.stringify(params).slice(0,200)))},20000);pending.set(id,{resolve,reject,timer});socket.send(JSON.stringify({id,method,params}))});
 socket.addEventListener('message',e=>{const m=JSON.parse(e.data);if(m.method==='Network.requestWillBeSent'&&m.params.request.url.includes(usgs))usgsNetwork.push({kind:'request',url:m.params.request.url,method:m.params.request.method});if(m.method==='Network.responseReceived'&&m.params.response.url.includes(usgs))usgsNetwork.push({kind:'response',url:m.params.response.url,status:m.params.response.status,mime:m.params.response.mimeType});if(m.method==='Runtime.exceptionThrown')exceptions.push(m.params.exceptionDetails?.exception?.description??m.params.exceptionDetails?.text);if(m.method==='Page.javascriptDialogOpening'){exceptions.push('Unexpected dialog '+m.params.message);void send('Page.handleJavaScriptDialog',{accept:false});}const p=pending.get(m.id);if(p){clearTimeout(p.timer);pending.delete(m.id);m.error?p.reject(Error(JSON.stringify(m.error))):p.resolve(m.result)}});
 const ev=async expression=>{const r=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});if(r.exceptionDetails)throw Error(r.exceptionDetails.exception?.description??r.exceptionDetails.text);return r.result?.value;};const until=(expression,label)=>wait(()=>ev(expression),label);
 const click=selector=>ev(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});if(!e||e.disabled||!e.getBoundingClientRect().height)throw Error('missing/disabled/invisible '+${JSON.stringify(selector)});e.click();return true;})()`);
 const shot=async n=>{await sleep(180);const r=await send('Page.captureScreenshot',{format:'png'});await writeFile(join(output,n+'.png'),Buffer.from(r.data,'base64'));};
 const size=(width,height,deviceScaleFactor=1)=>send('Emulation.setDeviceMetricsOverride',{width,height,deviceScaleFactor,mobile:width<600});
 const group=table=>`[data-source-physical-kind="postgis"][data-source-group*="${table}"]`;
 const checkCounts=async()=>{await until('document.querySelector("[data-testid=physical-source-count]")?.textContent==="3"','three true OSM sources, not thematic leaves');assert.equal(await ev('document.querySelectorAll(".data-sources-section [data-source-physical-kind=postgis]").length'),3);for(const [table,want] of Object.entries(counts)){const selector=group(table);assert.deepEqual(await ev(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});return {aliases:+e.dataset.sourceAliasCount,layers:+e.dataset.sourceLayerCount}})()`),want);}};
 await send('Page.enable');await send('Runtime.enable');await size(1440,900);await send('Page.navigate',{url:base+'/studio?project=source-groups&workspace=data&lang=ru'});await checkCounts();await shot('managed-three-physical-sources-desktop');
 const polygon=group('planet_osm_polygon');await click(polygon+' .structure-node');await until(`document.querySelector(${JSON.stringify(polygon+' .data-source-info')})?.textContent.includes('planet_osm_polygon') && !!document.querySelector(${JSON.stringify(polygon+' .source-attributes li')})`,'actual table, geometry and field schema');assert.ok(await ev(`document.querySelector(${JSON.stringify(polygon+' .data-source-info')}).textContent.includes('EPSG:3857')`));
 await click(polygon+' .source-field-list summary');await click(polygon+' .source-dependents summary');assert.equal(await ev(`document.querySelectorAll(${JSON.stringify(polygon+' [data-dependent-layer]')}).length`),counts.planet_osm_polygon.layers);await shot('managed-polygon-fields-and-style-dependents');
 const alias=await ev(`document.querySelector(${JSON.stringify(polygon+' select[aria-label="Привязка для операций"]')}).value`);const dep=leaves.find(n=>n.source_id===alias);assert.ok(dep);
 assert.ok(await ev(`!Array.from(document.querySelectorAll(${JSON.stringify(polygon+' button')})).some(b=>b.textContent.includes('Кеш PostGIS'))`));await shot('managed-context-no-legacy-cache');
 await ev('document.querySelector(".data-generated-section").scrollIntoView({block:"center"});true');await click('.data-generated-section summary');assert.equal(await ev('document.querySelector(".data-generated-section [data-source-physical-kind=generated]").dataset.sourceLayerCount'),'2');await shot('managed-paper-generated-separate');
 // Actual dependent navigation, preserving the original configured alias and filter.
 await ev(`document.querySelector(${JSON.stringify(polygon+' .structure-node')}).scrollIntoView({block:'center'});true`);const dependent=polygon+' [data-dependent-layer='+JSON.stringify(dep.id)+'] button';await click(dependent);await until('!!document.querySelector(".workspace-map .selected-title")','dependent thematic layer opens in Map');await click('.workspace-nav > button[title="Данные"]');await checkCounts();
 await size(390,844,2);await checkCounts();assert.ok(await ev('document.documentElement.scrollWidth<=innerWidth+1&&document.querySelector(".data-workspace").scrollWidth<=document.querySelector(".data-workspace").clientWidth+1'));await shot('managed-three-physical-sources-mobile');await click(group('planet_osm_line')+' .structure-node');await until(`document.querySelector(${JSON.stringify(group('planet_osm_line')+' .data-source-info')})?.textContent.includes('planet_osm_line')`,'actual line metadata mobile');await shot('managed-line-mobile');
 const after=await (await fetch(base+project)).json();assert.equal(after.revision,active.revision,'data presentation must not mutate SQL/aliases/styles');assert.deepEqual(after.active,active.active);assert.deepEqual(exceptions,[]);await writeFile(join(output,'physical-source-witness.json'),JSON.stringify({physical,counts,original_aliases:aliases.length,original_style_layers:leaves.length,generated_aliases:papers.length,revision_unchanged:true},null,2));
 console.log('ACTUAL MANAGED OSM PHYSICAL SOURCE UI PASS',counts,'separate paper, original aliases/filter revision unchanged');
 // Load the user's exact stock preset without a style edit. Require the
 // explicit UI confirmation, never accept warnings automatically.
 await send('Network.enable');await size(1440,900);
 await send('Page.navigate',{url:base+'/studio?project=example-usgs-civil&workspace=settings&lang=ru'});
 await until('document.querySelector("#health")?.dataset.status==="ok" && !!document.querySelector("#live-vector-cache select")','USGS saved project settings ready');
 await ev(`(()=>{const e=document.querySelector('#live-vector-cache select');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,'22');e.dispatchEvent(new Event('change',{bubbles:true}));return true;})()`);
 await until('!!document.querySelector("#live-vector-cache button.primary:not([disabled])")','USGS prepare enabled');await click('#live-vector-cache button.primary');
 await wait(()=>ev(`Array.from(document.querySelectorAll('#live-vector-cache button')).some(b=>!b.disabled&&b.textContent.includes('Подтвердить точность и активировать PNG'))`),'confirmed-cap plan requiring explicit action',120000);
 const beforeStatus=await (await fetch(base+usgs+'/tegola/status')).json();assert.ok(!beforeStatus.selected&&!beforeStatus.available,beforeStatus);
 assert.ok(!usgsNetwork.some(r=>r.kind==='request'&&r.url.includes('/tegola/activate')),'automatic fidelity downgrade');
 assert.ok(!usgsNetwork.some(r=>r.kind==='request'&&(/\/composite\/|\/tiles\/|\/mvt-composite\//).test(r.url)),'native tiles requested before a verified generation');
 await shot('usgs-stock-confirmation');
 await ev(`(()=>{const e=Array.from(document.querySelectorAll('#live-vector-cache button')).find(b=>!b.disabled&&b.textContent.includes('Подтвердить точность и активировать PNG'));if(!e)throw Error('missing confirmation');e.click();return true;})()`);
 await wait(()=>ev(`document.querySelector('#live-vector-cache')?.textContent.includes('Tegola активен')`),'USGS verified native activation',180000);
 const usgsActive=await (await fetch(base+usgs+'/tegola/status')).json();assert.equal(usgsActive.style_revision,usgsSaved.revision);assert.equal(usgsActive.maxzoom,22);assert.ok(usgsActive.available&&usgsActive.maplibre_unsupported,usgsActive);
 assert.ok(usgsNetwork.some(r=>r.kind==='request'&&r.url.includes('/tegola/activate')&&r.method==='POST'));
 await send('Page.navigate',{url:base+'/studio?project=example-usgs-civil&lang=ru'});
 await wait(()=>ev(`!!document.querySelector('#tileStatus')?.innerText.match(/^PNG · [1-9]/)&&!!document.querySelector('#map canvas.maplibregl-canvas')`),'USGS actual PNG on MapLibre canvas',180000);
 assert.ok(usgsNetwork.some(r=>r.kind==='response'&&r.status===200&&r.url.includes('/composite/')&&r.mime==='image/png'),usgsNetwork.slice(-30));
 assert.equal((await (await fetch(base+usgs)).json()).revision,usgsSaved.revision);
 assert.deepEqual((await (await fetch(base+usgs)).json()).active,usgsSaved.active);
 await shot('usgs-stock-verified-native-png');assert.deepEqual(exceptions,[]);
 await writeFile(join(output,'usgs-stock-activation-witness.json'),JSON.stringify({revision:usgsSaved.revision,maxzoom:usgsActive.maxzoom,pngResponses:usgsNetwork.filter(r=>r.kind==='response'&&r.status===200&&r.url.includes('/composite/')&&r.mime==='image/png').length},null,2));
 console.log('ACTUAL_USGS_STOCK_EXPLICIT_CONFIRM_PNG_PASS unchanged saved style, no premature tile requests, actual cap22 verified, no automatic downgrade');

}catch(e){console.error(stderr,e);throw e;}finally{socket?.close();child.kill();await sleep(200);await rm(profile,{recursive:true,force:true});}

// Full actual regional base and Soviet preset coverage is a blocking gate.
// Never omit an unsupported native leaf or call a blocked plan success.
async function tegolaCoverage(path,label,head,draft){
 const response=await fetch(base+path+'/tegola/plan',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({revision:head,cache_maxzoom:22})});
 const raw=await response.text();assert.ok(response.ok,raw);const plan=JSON.parse(raw);
 const all=draft.nodes.flatMap(function visit(n){return n.kind==='group'?n.children.flatMap(visit):[n]});
 assert.equal(plan.postgis_leaves+plan.native_passthrough.length,all.length);
 assert.ok(Array.isArray(plan.issues)&&Array.isArray(plan.maplibre_unsupported)&&plan.active===false);
 assert.ok(plan.issues.every(x=>typeof x.id==='string'&&typeof x.reason==='string'&&(x.id==='project'||all.some(n=>n.id===x.id))));
 await writeFile(join(output,'tegola-'+label+'-coverage.json'),JSON.stringify({realStyleLeaves:all.length,plan},null,2));
 assert.ok(plan.compile_ready&&plan.issues.length===0,'full compiler must cover all actual layers: '+JSON.stringify(plan.issues));
 console.log('ACTUAL REGIONAL TEGOLA COVERAGE',label,'leaves',all.length,'postgis',plan.postgis_leaves,'exact groups',plan.query_groups,'blocked',plan.issues.length,'maplibre incompatible',plan.maplibre_unsupported.length);
}
await tegolaCoverage(project,'base',active.revision,active.active);
const soviet='/api/projects/tegola-audit-soviet';
const preset=await fetch(base+soviet,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({title:'Tegola actual Soviet coverage',preset:'soviet-civil'})});
assert.ok(preset.ok,await preset.text());
const sovietActive=await (await fetch(base+soviet)).json();assert.ok(sovietActive.applied&&sovietActive.revision);
await tegolaCoverage(soviet,'soviet',sovietActive.revision,sovietActive.active);activateFull(soviet);
