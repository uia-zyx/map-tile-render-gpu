import {lazy,Suspense,useCallback,useEffect,useRef,useState} from 'react';
import {Activity,BookOpen,Cpu,Layers3,Map,PanelRightOpen,Sun,Moon,Download,Palette,RefreshCw,X,Box,Mountain} from 'lucide-react';
import type {Bounds,Catalog,Health,HomeView,Layer,Renderer,Style,Template,ProjectDraft,ActiveProject} from './types';
import {getJson,optionalJson,putJson} from './api';
import {ProjectPicker} from './components/ProjectPicker';
import {ProjectStructureEditor} from './components/ProjectStructureEditor';
import {mergeProjectLayers,projectTree,projectOrder,moveProjectLayer} from './projectDomain';
import {kindLabel,normalizeLayers,readTemplates,saveTemplates,topoStyle,mergeBasicStyle} from './domain';
import {MapCanvas,type MapApi} from './components/MapCanvas';
import {CompositionOptions} from "./components/CompositionOptions";
import {LayerTree} from './components/LayerTree';
import {LegendPanel} from './components/LegendPanel';
import {StyleEditor} from './components/StyleEditor';
import {MetadataPanel} from './components/MetadataPanel';
import {applyProjectProposals,type ProjectProposal} from './projectAiDomain';
import {ExportPanel} from './components/ExportPanel';
import {TerrainPanel} from './components/TerrainPanel';
import type {TerrainPreview,ContourPreview} from './terrainPreviewDomain';
import {SharedCompositeControls} from './components/SharedCompositeControls';
import {sharedSelection} from './sharedComposite';
import {type MapMode,vectorPreviewPlan} from './vectorPreviewDomain';
import {StudioGuide} from './components/StudioGuide';
import {readGuideGoal,type GuideGoal,type GuideTarget} from './guideDomain';
const AssistantPanel=lazy(()=>import('./components/AssistantPanel').then(m=>({default:m.AssistantPanel})));
const DEFAULT_HOME:HomeView={lon:0,lat:0,zoom:2};
const isHome=(h:HomeView|null|undefined):h is HomeView=>!!h&&Number.isFinite(h.lon)&&Math.abs(h.lon)<=180&&Number.isFinite(h.lat)&&Math.abs(h.lat)<=85.05112878&&Number.isInteger(h.zoom)&&h.zoom>=0&&h.zoom<=22;
type Drawer='layers'|'inspector'|null;
type Tab='style'|'export'|'terrain'|'legend';
function storedTheme(){try{return localStorage.getItem('map-tile-gpu.theme')||'system';}catch{return 'system';}}
export function App(){
 const getScope=()=>{const v=new URLSearchParams(location.search).get('project')??'';return /^[A-Za-z0-9_-]{1,80}$/.test(v)&&v!=='status'?v:'';};
 const [scope,setScope]=useState(getScope);
 useEffect(()=>{const onPop=()=>setScope(getScope());window.addEventListener('popstate',onPop);return()=>window.removeEventListener('popstate',onPop);},[]);
 function choose(id:string){const url=new URL(location.href);if(id)url.searchParams.set('project',id);else url.searchParams.delete('project');history.pushState(null,'',url);setScope(id);}
 return <Studio key={scope?'project:'+scope:'legacy-demo'} scope={scope} onScope={choose}/>;
}
function Studio({scope,onScope}:{scope:string;onScope:(id:string)=>void}){
 const prefix=scope?'/api/projects/'+encodeURIComponent(scope):'';
 const [project,setProject]=useState<ProjectDraft|null>(null),[saving,setSaving]=useState(false),[projectNotice,setProjectNotice]=useState(''),[structure,setStructure]=useState(false),[assistantOpen,setAssistantOpen]=useState(false);
 const assistantDialog=useRef<HTMLDialogElement>(null),guideButton=useRef<HTMLButtonElement>(null),leftDock=useRef<HTMLDivElement>(null),rightDock=useRef<HTMLDivElement>(null);
 const [guide,setGuide]=useState<GuideGoal|null>(()=>readGuideGoal(location.search));
 useEffect(()=>{const onPop=()=>setGuide(readGuideGoal(location.search));window.addEventListener('popstate',onPop);return()=>window.removeEventListener('popstate',onPop);},[]);
 useEffect(()=>{const dialog=assistantDialog.current;if(assistantOpen&&dialog&&!dialog.open)dialog.showModal();return()=>{if(dialog?.open)dialog.close()}},[assistantOpen]);

 const [layers,setLayers]=useState<Layer[]>([]),[health,setHealth]=useState<Health|null>(null),[catalog,setCatalog]=useState<Catalog|null>(null),[healthError,setHealthError]=useState(''),[loadError,setLoadError]=useState(''),[loading,setLoading]=useState(true),[renderer,setRenderer]=useState<Renderer>('auto'),[paper,setPaper]=useState(false),[selected,setSelected]=useState<string|null>(null),[tab,setTab]=useState<Tab>('style'),[drawer,setDrawer]=useState<Drawer>(null),[theme,setTheme]=useState(storedTheme),[home,setHome]=useState(DEFAULT_HOME),[zoom,setZoom]=useState(DEFAULT_HOME.zoom),[bounds,setBounds]=useState<Bounds|null>(null),[selecting,setSelecting]=useState(false),[refreshEpoch,setRefreshEpoch]=useState(0),[templates,setTemplates]=useState(()=>readTemplates(scope));
 const [terrainPreview,setTerrainPreview]=useState<TerrainPreview|null>(null),[terrainOpacity,setTerrainOpacity]=useState(.85),[contours,setContours]=useState<ContourPreview|null>(null);
 const [mapMode,setMapMode]=useState<MapMode>('single'),[sharedBuffer,setSharedBuffer]=useState(4),[sharedPriorities,setSharedPriorities]=useState<Record<string,number>>({});
 const sharedEnabled=mapMode==='single';
 const vectorEnabled=health?.style_features?.vector_mvt===true&&!healthError;
 const vectorBadges=mapMode==='vector'&&!vectorPreviewPlan(layers,vectorEnabled,zoom).reason;
 const previewLimit=health?.style_features?.composite_preview===true?health.style_features.max_composite_layers:undefined;
 const selection=sharedEnabled&&health?.style_features?.shared_overlap===true?sharedSelection(layers,sharedPriorities,sharedBuffer,health.style_features?.max_shared_layers,previewLimit):{config:null,reason:'Сервер не подтвердил поддержку единого PNG.'};
 const shared=selection.config;
 const mapRef=useRef<MapApi>(null),initialHome=useRef(false),layerRequest=useRef<AbortController|null>(null),healthRequest=useRef<AbortController|null>(null);
 useEffect(()=>{document.documentElement.dataset.theme=theme;try{localStorage.setItem('map-tile-gpu.theme',theme);}catch{}},[theme]);
 const refreshHealth=useCallback(async()=>{healthRequest.current?.abort();const ctrl=new AbortController();healthRequest.current=ctrl;try{const info=await getJson<Health>(prefix+'/healthz',ctrl.signal);if(!info||typeof info.status!=='string')throw Error('Неизвестный ответ');setHealth(info);setHealthError(info.status==='ok'?'':'Сервер не готов');if(info.gpu_available===false)setRenderer(r=>r==='gpu'?'auto':r);if(!initialHome.current&&isHome(info.view)){initialHome.current=true;setHome(info.view);setZoom(info.view.zoom);}}catch(e){if(!ctrl.signal.aborted)setHealthError('Сервер недоступен');}},[prefix]);
 const refreshLayers=useCallback(async()=>{layerRequest.current?.abort();const ctrl=new AbortController();layerRequest.current=ctrl;setLoading(true);setLoadError('');try{
   const data=await getJson<unknown>(prefix+'/layers',ctrl.signal);if(!Array.isArray(data))throw Error('Некорректный список');
   setLayers(previous=>normalizeLayers(data,previous));setRefreshEpoch(x=>x+1);
   if(scope){const active=await getJson<ActiveProject>(prefix,ctrl.signal);if(!ctrl.signal.aborted&&active.applied)setProject(active.active);setCatalog(null);}
   else optionalJson<Catalog>('/api/catalog',ctrl.signal).then(result=>{if(!ctrl.signal.aborted)setCatalog(result&&Array.isArray(result.sources)&&Array.isArray(result.trees)?result:null);}).catch(()=>{if(!ctrl.signal.aborted)setCatalog(null);});
 }catch(e){if(!ctrl.signal.aborted)setLoadError('Не удалось обновить каталог. Последние известные слои сохранены.');}finally{if(!ctrl.signal.aborted)setLoading(false);}},[prefix,scope]);
 useEffect(()=>{void refreshHealth();void refreshLayers();const timer=setInterval(refreshHealth,20000);return()=>{clearInterval(timer);layerRequest.current?.abort();healthRequest.current?.abort();};},[refreshHealth,refreshLayers]);
 useEffect(()=>{if(!selected||!layers.some(l=>l.id===selected)){setSelected(layers.at(-1)?.id??null);}},[layers,selected]);
 const current=layers.find(l=>l.id===selected);
 async function persistProject(){
  if(!project||!scope||saving)return;
  setSaving(true);setProjectNotice('');
  try{
   const view=mapRef.current?.currentView();
   const next=mergeProjectLayers({...project,...(isHome(view)?{view}: {})},layers);
   const active=await putJson<ActiveProject>(prefix,next);
   if(!active.applied)throw Error('Сервер не подтвердил активацию');
   setProject(active.active);if(isHome(active.active.view))setHome(active.active.view);const positions=new globalThis.Map<string,number>(projectOrder(active.active.nodes).map((id,i)=>[id,i]));const savedLayers=new globalThis.Map(layers.map(l=>[l.id,l]));setLayers(ls=>ls.map(l=>{const saved=savedLayers.get(l.id);return saved?{...l,style:saved.override??saved.style,override:l.override===saved.override?null:l.override,serverOpacity:saved.opacity,serverBlendMode:saved.blend_mode??"normal",mvtEligible:false}:l;}).sort((a,b)=>(positions.get(a.id)??1e9)-(positions.get(b.id)??1e9)));setRefreshEpoch(x=>x+1);setProjectNotice('Настройки сохранены в проекте. WMS и XYZ используют новый стиль.');void refreshLayers();
  }catch(e){setProjectNotice('Не удалось сохранить: '+(e instanceof Error?e.message:'неизвестная ошибка'));}finally{setSaving(false);}
 }
 async function applyStructure(next:ProjectDraft){
  const active=await putJson<ActiveProject>(prefix,next);
  if(!active.applied||active.id!==scope)throw Error('Сервер не подтвердил активацию проекта');
  setProject(active.active);setStructure(false);setLayers([]);setSelected(null);setRefreshEpoch(x=>x+1);
  if(isHome(active.active.view))setHome(active.active.view);
  setProjectNotice('Источники, слои, группы и фильтры активированы. Обновляем карту.');
  void refreshLayers();
 }
 async function applyAiProject(rows:ProjectProposal[],expected:string,save:boolean){
  const next=applyProjectProposals(layers,rows,expected);
  if(!save){setLayers(next);return;}
  if(!project||!scope||saving)throw Error('Выберите активный проект для сохранения');
  setSaving(true);
  try{
   const current=await getJson<ActiveProject>(prefix);
   if(!current.applied||JSON.stringify(current.active)!==JSON.stringify(project))throw Error('Проект изменился на сервере. Обновите карту и повторите предложение.');
   const view=mapRef.current?.currentView();
   const draft=mergeProjectLayers({...project,...(isHome(view)?{view}:{})},next);
   const active=await putJson<ActiveProject>(prefix,draft);
   if(!active.applied||active.id!==scope)throw Error('Сервер не подтвердил сохранение');
   setProject(active.active);setLayers(next.map(l=>({...l,style:l.override??l.style,override:null,serverOpacity:l.opacity,serverBlendMode:l.blend_mode??"normal",mvtEligible:false})));setRefreshEpoch(x=>x+1);setProjectNotice('Стиль всего проекта сохранён. WMS и XYZ используют новые стили.');void refreshLayers();
  }finally{setSaving(false)}
 }
 function patch(id:string,change:Partial<Layer>){setLayers(ls=>ls.map(l=>l.id===id?{...l,...change}:l));}
 function order(id:string,delta:number){setLayers(ls=>{if(scope)return project?moveProjectLayer(project,ls,id,delta):ls;const i=ls.findIndex(l=>l.id===id),j=i+delta;if(i<0||j<0||j>=ls.length)return ls;const next=[...ls];[next[i],next[j]]=[next[j],next[i]];return next;});}
 function all(ids:string[],visible:boolean){const set=new Set(ids);setLayers(ls=>ls.map(l=>set.has(l.id)?{...l,visible}:l));}
 function selectLayer(id:string){setSelected(id);setTab('style');setDrawer('inspector');}
 function openExport(){setTab('export');setDrawer('inspector');}
 function closeGuide(restoreFocus=true){const url=new URL(location.href);if(url.searchParams.has('guide')){url.searchParams.delete('guide');history.replaceState(history.state,'',url);}setGuide(null);if(restoreFocus)requestAnimationFrame(()=>guideButton.current?.focus());}
 function openGuideTarget(target:GuideTarget){
  closeGuide(false);
  if(target==='data'&&project&&!saving){setDrawer(null);setStructure(true);return;}
  if(target==='ai'){setDrawer(null);setAssistantOpen(true);return;}
  if(target==='projects'||target==='data'||target==='layers'||target==='modes'){
   setDrawer('layers');requestAnimationFrame(()=>{const selector=target==='layers'?'input[aria-label="Поиск слоёв"]':target==='modes'?'select[aria-label="Режим карты"]':'select[aria-label="Выбрать проект"]';(leftDock.current?.querySelector<HTMLElement>(selector)??leftDock.current)?.focus();});return;
  }
  setTab(target);setDrawer('inspector');requestAnimationFrame(()=>{(rightDock.current?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')??rightDock.current)?.focus();});
 }
 function selectRegion(){setSelecting(v=>!v);if(!selecting)setDrawer(null);}
 function saveTemplate(template:Template){const next=[...templates.filter(t=>t.name!==template.name),template].slice(-100);if(!saveTemplates(next,scope))return false;setTemplates(next);return true;}
 const healthOk=health?.status==='ok'&&!healthError,renderLabel=health?.backend??'неизвестно';
 return <div className="app-shell">
  <header className="topbar">
   <a className="brand" href="/" title="На главную"><div className="brand-icon"><Layers3 size={23}/></div><div><strong>Map Tile <span>Studio</span></strong><small>КАРТОГРАФИЧЕСКИЙ РЕНДЕРЕР</small></div></a>
   <div className="topbar-center"><div className="mode-control"><span><Cpu size={15}/> {mapMode==='vector'?'Рендерер PNG':'Рендерер'}</span><select id="renderer" aria-label="Рендерер" value={renderer} onChange={e=>setRenderer(e.target.value as Renderer)}><option value="auto">Авто</option><option value="cpu">CPU</option><option value="gpu" disabled={health?.gpu_available!==true}>GPU</option></select></div><label className="paper-toggle"><input type="checkbox" checked={paper} onChange={e=>setPaper(e.target.checked)}/> Бумажный фон</label></div>
   <div className="topbar-right"><button className="icon-btn project-ai-launch" aria-label="ИИ · оформление всей карты" title="ИИ · оформление всей карты" onClick={()=>setAssistantOpen(true)}><Palette size={17}/><span>ИИ</span></button><button className="mobile-toggle icon-btn" id="mobileToggle" aria-label="Слои" onClick={()=>setDrawer(drawer==='layers'?null:'layers')}><Layers3 size={18}/></button><button className="mobile-toggle icon-btn" aria-label="Инспектор" onClick={()=>setDrawer(drawer==='inspector'?null:'inspector')}><PanelRightOpen size={18}/></button>
    <div id="health" data-status={healthOk?'ok':healthError?'error':'loading'} className={'health-pill '+(healthOk?'healthy':healthError?'unhealthy':'')} role="status" title={health?.adapter||renderLabel}><Activity size={15}/><span>{healthOk?'Сервер доступен':healthError||'Подключение'}</span><b>{healthOk?(health.software?'Software GPU':health.backend?.toUpperCase()||'OK'):''}</b></div>
    <button ref={guideButton} className="icon-btn docs-link guide-launch" type="button" aria-label="Гид и документация" title="Гид и документация" aria-haspopup="dialog" aria-expanded={guide!==null} onClick={()=>setGuide('projects')}><BookOpen size={18}/><span>Гид</span></button>
    <button className="icon-btn theme-toggle" aria-label="Сменить тему" title="Сменить тему" onClick={()=>setTheme(theme==='dark'||theme==='system'&&matchMedia('(prefers-color-scheme: dark)').matches?'light':'dark')}>{theme==='dark'?<Sun size={18}/>:<Moon size={18}/>}</button>
   </div>
  </header>
  <div className="workspace">
   {drawer&&<button className="drawer-backdrop" aria-label="Закрыть панель" onClick={()=>setDrawer(null)}/>}
   <div ref={leftDock} tabIndex={-1} className={'left-dock'+(drawer==='layers'?' drawer-open':'')}><div className="drawer-heading"><strong>Слои карты</strong><button className="icon-btn" onClick={()=>setDrawer(null)} aria-label="Закрыть слои"><X size={18}/></button></div><ProjectPicker selected={scope} onSelect={onScope} onSave={persistProject} onEdit={()=>setStructure(true)} saving={saving} canSave={!!project} notice={projectNotice}/><LayerTree vectorBadges={vectorBadges} projectNodes={project?projectTree(mergeProjectLayers(project,layers).nodes):undefined} canOrder={scope?(id,delta)=>!!project&&moveProjectLayer(project,layers,id,delta)!==layers:undefined} layers={layers} catalog={catalog} selected={selected} onSelect={selectLayer} onPatch={patch} onOrder={order} onRefresh={()=>{void refreshLayers();void refreshHealth();}} onToggleMany={all} loading={loading} error={loadError} zoom={zoom}/><details className="mobile-settings studio-more"><summary>Настройки отображения</summary><label className="field">Рендерер<select value={renderer} onChange={e=>setRenderer(e.target.value as Renderer)}><option value="auto">Авто</option><option value="cpu">CPU</option><option value="gpu" disabled={health?.gpu_available!==true}>GPU</option></select></label><label className="checkbox-row"><input type="checkbox" checked={paper} onChange={e=>setPaper(e.target.checked)}/> Бумажный фон</label></details><details className="studio-more quick-styles"><summary>Быстрые стили</summary><div className="studio-more-actions"><button className="secondary wide" onClick={()=>{setLayers(ls=>ls.map(l=>l.style&&!['raster','hillshade'].includes(l.kind)?{...l,override:mergeBasicStyle(l.override??l.style,topoStyle(l))}:l));setPaper(true);}}><Palette size={15}/> Топография</button><button className="text-button" onClick={()=>{setLayers(ls=>ls.map(l=>({...l,override:null})));setPaper(false);}}><RefreshCw size={13}/> Стили сервера</button></div></details>{<SharedCompositeControls attribution={health?.attribution??undefined} mvtEnabled={vectorEnabled} renderer={renderer} prefix={prefix} previewLimit={previewLimit} maxLayers={health?.style_features?.max_shared_layers} layers={layers} mode={mapMode} onMode={setMapMode} zoom={zoom} buffer={sharedBuffer} onBuffer={setSharedBuffer} priorities={sharedPriorities} onPriority={(id,v)=>setSharedPriorities(p=>({...p,[id]:v}))}/>}</div>
   <main className="map-main"><MapCanvas vector={mapMode==='vector'} vectorEnabled={vectorEnabled} single={sharedEnabled} singleReason={selection.reason} contours={sharedEnabled?null:contours} terrainPreview={sharedEnabled?null:terrainPreview} terrainOpacity={terrainOpacity} shared={shared} prefix={prefix} ref={mapRef} attribution={health?.attribution} layers={layers} renderer={renderer} paper={paper} home={home} bounds={bounds} selecting={selecting} onSelect={b=>{setBounds(b);openExport();}} onSelecting={setSelecting} onZoom={setZoom} refreshEpoch={refreshEpoch} loading={loading} error={loadError}/>
    <div className="map-mobile-bottom"><button className="secondary" onClick={()=>setDrawer('layers')}><Layers3 size={17}/> Слои</button><button className="primary" onClick={openExport}><Download size={17}/> Экспорт</button></div>
   </main>
   <div ref={rightDock} tabIndex={-1} className={'right-dock'+(drawer==='inspector'?' drawer-open':'')}>
    <div className="drawer-heading"><strong>Инспектор</strong><button className="icon-btn" onClick={()=>setDrawer(null)} aria-label="Закрыть инспектор"><X size={18}/></button></div>
    <div className="inspector-header"><div className="eyebrow"><Map size={15}/> ИНСПЕКТОР</div><div role="tablist" className="tabs"><button role="tab" aria-selected={tab==='style'} onClick={()=>setTab('style')}><Palette size={15}/> Стиль</button><button role="tab" aria-selected={tab==='terrain'} onClick={()=>setTab('terrain')}><Mountain size={15}/> Рельеф</button><button role="tab" aria-selected={tab==='export'} onClick={()=>setTab('export')}><Download size={15}/> Экспорт</button><button role="tab" aria-selected={tab==='legend'} onClick={()=>setTab('legend')}><Layers3 size={15}/> Легенда</button></div></div>
    <div className="inspector-scroll" role="tabpanel">
    {tab==='legend'?<LegendPanel layers={layers} zoom={zoom} prefix={prefix}/>:tab==='terrain'?<TerrainPanel single={sharedEnabled} contours={contours} onContours={value=>{setContours(value);mapRef.current?.fitTerrain(value.extent);setDrawer(null);}} onClearContours={()=>setContours(null)} onFitContours={()=>{if(contours){mapRef.current?.fitTerrain(contours.extent);setDrawer(null);}}} preview={terrainPreview} opacity={terrainOpacity} onPreview={value=>{setTerrainPreview(value);mapRef.current?.fitTerrain(value.extent);setDrawer(null);}} onOpacity={setTerrainOpacity} onClear={()=>setTerrainPreview(null)} onFit={()=>{if(terrainPreview){mapRef.current?.fitTerrain(terrainPreview.extent);setDrawer(null);}}}/>:tab==='style'?current?<><div className="selected-title"><span className="tag">{kindLabel[current.kind]||current.kind}</span><h2>{current.title}</h2><p>{current.id}</p></div>{health?.style_features?.layer_blend===true&&<CompositionOptions value={current.blend_mode} opacity={current.opacity} onChange={p=>patch(current.id,p)}/>}<StyleEditor key={current.id} layer={current} zoom={zoom} lineOptionsSupport={health?.style_features?.line_options===true} pointOutlineSupport={health?.style_features?.point_outline===true} featureFillSupport={health?.style_features?.feature_fill===true} spatialMaskSupport={health?.style_features?.spatial_mask===true} layers={layers} onApply={(s:Style|null)=>patch(current.id,{override:s})} templates={templates} onSaveTemplate={saveTemplate} labelFonts={health?.label_fonts} labelSupport={health?.style_features?.labels===true||!!current.style?.label} dashSupport={health?.style_features?.dash===true||!!current.style?.dash} casingSupport={health?.style_features?.casing===true||!!current.style?.casing} symbolSupport={health?.style_features?.symbol===true||!!current.style?.symbol} hatchSupport={health?.style_features?.hatch===true||!!current.style?.hatch} patternSupport={health?.style_features?.pattern===true} pointAssetSupport={health?.style_features?.point_asset===true} civilSymbolSupport={health?.style_features?.civil_symbols===true} patternPrefix={prefix}/><MetadataPanel key={'meta-'+scope+'-'+current.id+'-'+current.source_id+'-'+current.table_id} catalog={catalog} layer={current} project={project} prefix={prefix} onGeometry={geometry_type=>patch(current.id,{geometry_type})}/></>:<div className="empty-panel"><Palette size={27}/><p>Выберите слой в каталоге, чтобы настроить его стиль.</p></div>:<ExportPanel single={sharedEnabled} shared={shared} prefix={prefix} layers={layers} renderer={renderer} paper={paper} zoom={zoom} bounds={bounds} selecting={selecting} onBounds={setBounds} selectRegion={selectRegion} viewRegion={()=>{const b=mapRef.current?.extent();if(b)setBounds(b);}}/>}
    </div>
   </div>
  </div>
  {guide&&<StudioGuide key={guide} initial={guide} scope={scope} context={{hasProject:!!project&&!saving,hasLayer:!!current,hasVector:!!current&&!['raster','hillshade'].includes(current.kind)&&!!(current.override??current.style)}} onClose={()=>closeGuide()} onOpen={openGuideTarget}/>}
  {assistantOpen&&<dialog className="project-ai-dialog" ref={assistantDialog} aria-label="ИИ · оформление проекта" onCancel={e=>{e.preventDefault();setAssistantOpen(false)}}><header className="project-ai-dialog-head"><strong>ИИ · оформление проекта</strong><button className="icon-btn" aria-label="Закрыть ИИ" onClick={()=>setAssistantOpen(false)}><X size={18}/></button></header><div className="project-ai-dialog-scroll"><Suspense fallback={<p className="notice" role="status">Загрузка ИИ-редактора…</p>}><AssistantPanel key={scope||"demo"} prefix={prefix} active={true} layers={layers} selected={selected} onPatch={patch} onProjectApply={applyAiProject}/></Suspense></div></dialog>}
  {structure&&project&&<ProjectStructureEditor zoom={zoom} prefix={prefix} initial={mergeProjectLayers(project,layers)} onClose={()=>setStructure(false)} onApply={applyStructure}/>}
  <footer className="statusbar"><span><Box size={13}/> {mapMode==='vector'?'XYZ MVT + PNG':'XYZ PNG · 256×256'} · EPSG:3857</span><span className="backend-label">{health?.software?'Программный адаптер (не аппаратный GPU)':health?.adapter||health?.backend||'Адаптер не определён'}</span><span className="status-docs">WMS 1.1.1 / 1.3.0</span></footer>
 </div>;
}
