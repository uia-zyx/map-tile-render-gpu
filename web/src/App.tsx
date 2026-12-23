import {useCallback,useEffect,useRef,useState} from 'react';
import {Activity,BookOpen,Cpu,Layers3,Map,PanelRightOpen,Sun,Moon,Download,Palette,RefreshCw,X,Box} from 'lucide-react';
import type {Bounds,Catalog,Health,HomeView,Layer,Renderer,Style,Template} from './types';
import {getJson,optionalJson} from './api';
import {kindLabel,normalizeLayers,readTemplates,saveTemplates,topoStyle,mergeBasicStyle} from './domain';
import {MapCanvas,type MapApi} from './components/MapCanvas';
import {LayerTree} from './components/LayerTree';
import {StyleEditor} from './components/StyleEditor';
import {MetadataPanel} from './components/MetadataPanel';
import {ExportPanel} from './components/ExportPanel';
const DEFAULT_HOME:HomeView={lon:0,lat:0,zoom:2};
const isHome=(h:HomeView|null|undefined):h is HomeView=>!!h&&Number.isFinite(h.lon)&&Math.abs(h.lon)<=180&&Number.isFinite(h.lat)&&Math.abs(h.lat)<=85.05112878&&Number.isInteger(h.zoom)&&h.zoom>=0&&h.zoom<=22;
type Drawer='layers'|'inspector'|null;
type Tab='style'|'export';
function storedTheme(){try{return localStorage.getItem('map-tile-gpu.theme')||'system';}catch{return 'system';}}
export function App(){
 const [layers,setLayers]=useState<Layer[]>([]),[health,setHealth]=useState<Health|null>(null),[catalog,setCatalog]=useState<Catalog|null>(null),[healthError,setHealthError]=useState(''),[loadError,setLoadError]=useState(''),[loading,setLoading]=useState(true),[renderer,setRenderer]=useState<Renderer>('auto'),[paper,setPaper]=useState(false),[selected,setSelected]=useState<string|null>(null),[tab,setTab]=useState<Tab>('style'),[drawer,setDrawer]=useState<Drawer>(null),[theme,setTheme]=useState(storedTheme),[home,setHome]=useState(DEFAULT_HOME),[zoom,setZoom]=useState(DEFAULT_HOME.zoom),[bounds,setBounds]=useState<Bounds|null>(null),[selecting,setSelecting]=useState(false),[refreshEpoch,setRefreshEpoch]=useState(0),[templates,setTemplates]=useState(readTemplates);
 const mapRef=useRef<MapApi>(null),initialHome=useRef(false),layerRequest=useRef<AbortController|null>(null),healthRequest=useRef<AbortController|null>(null);
 useEffect(()=>{document.documentElement.dataset.theme=theme;try{localStorage.setItem('map-tile-gpu.theme',theme);}catch{}},[theme]);
 const refreshHealth=useCallback(async()=>{healthRequest.current?.abort();const ctrl=new AbortController();healthRequest.current=ctrl;try{const info=await getJson<Health>('/healthz',ctrl.signal);if(!info||typeof info.status!=='string')throw Error('Неизвестный ответ');setHealth(info);setHealthError(info.status==='ok'?'':'Сервер не готов');if(info.gpu_available===false)setRenderer(r=>r==='gpu'?'auto':r);if(!initialHome.current&&isHome(info.view)){initialHome.current=true;setHome(info.view);setZoom(info.view.zoom);}}catch(e){if(!ctrl.signal.aborted)setHealthError('Сервер недоступен');}},[]);
 const refreshLayers=useCallback(async()=>{layerRequest.current?.abort();const ctrl=new AbortController();layerRequest.current=ctrl;setLoading(true);setLoadError('');try{
   const data=await getJson<unknown>('/layers',ctrl.signal);if(!Array.isArray(data))throw Error('Некорректный список');
   setLayers(previous=>normalizeLayers(data,previous));setRefreshEpoch(x=>x+1);
   optionalJson<Catalog>('/api/catalog',ctrl.signal).then(result=>{if(!ctrl.signal.aborted)setCatalog(result&&Array.isArray(result.sources)&&Array.isArray(result.trees)?result:null);}).catch(()=>{if(!ctrl.signal.aborted)setCatalog(null);});
 }catch(e){if(!ctrl.signal.aborted)setLoadError('Не удалось обновить каталог. Последние известные слои сохранены.');}finally{if(!ctrl.signal.aborted)setLoading(false);}},[]);
 useEffect(()=>{void refreshHealth();void refreshLayers();const timer=setInterval(refreshHealth,20000);return()=>{clearInterval(timer);layerRequest.current?.abort();healthRequest.current?.abort();};},[refreshHealth,refreshLayers]);
 useEffect(()=>{if(!selected||!layers.some(l=>l.id===selected)){setSelected(layers.at(-1)?.id??null);}},[layers,selected]);
 const current=layers.find(l=>l.id===selected);
 function patch(id:string,change:Partial<Layer>){setLayers(ls=>ls.map(l=>l.id===id?{...l,...change}:l));}
 function order(id:string,delta:number){setLayers(ls=>{const i=ls.findIndex(l=>l.id===id),j=i+delta;if(i<0||j<0||j>=ls.length)return ls;const next=[...ls];[next[i],next[j]]=[next[j],next[i]];return next;});}
 function all(ids:string[],visible:boolean){const set=new Set(ids);setLayers(ls=>ls.map(l=>set.has(l.id)?{...l,visible}:l));}
 function selectLayer(id:string){setSelected(id);setTab('style');setDrawer('inspector');}
 function openExport(){setTab('export');setDrawer('inspector');}
 function selectRegion(){setSelecting(v=>!v);if(!selecting)setDrawer(null);}
 function saveTemplate(template:Template){const next=[...templates.filter(t=>t.name!==template.name),template].slice(-100);if(!saveTemplates(next))return false;setTemplates(next);return true;}
 const healthOk=health?.status==='ok'&&!healthError,renderLabel=health?.backend??'неизвестно';
 return <div className="app-shell">
  <header className="topbar">
   <div className="brand"><div className="brand-icon"><Layers3 size={23}/></div><div><strong>Map Tile <span>Studio</span></strong><small>КАРТОГРАФИЧЕСКИЙ РЕНДЕРЕР</small></div></div>
   <div className="topbar-center"><div className="mode-control"><span><Cpu size={15}/> Рендерер</span><select id="renderer" aria-label="Рендерер" value={renderer} onChange={e=>setRenderer(e.target.value as Renderer)}><option value="auto">Авто</option><option value="cpu">CPU</option><option value="gpu" disabled={health?.gpu_available!==true}>GPU</option></select></div><label className="paper-toggle"><input type="checkbox" checked={paper} onChange={e=>setPaper(e.target.checked)}/> Бумажный фон</label></div>
   <div className="topbar-right"><button className="mobile-toggle icon-btn" id="mobileToggle" aria-label="Слои" onClick={()=>setDrawer(drawer==='layers'?null:'layers')}><Layers3 size={18}/></button><button className="mobile-toggle icon-btn" aria-label="Инспектор" onClick={()=>setDrawer(drawer==='inspector'?null:'inspector')}><PanelRightOpen size={18}/></button>
    <div id="health" data-status={healthOk?'ok':healthError?'error':'loading'} className={'health-pill '+(healthOk?'healthy':healthError?'unhealthy':'')} role="status" title={health?.adapter||renderLabel}><Activity size={15}/><span>{healthOk?'Сервер доступен':healthError||'Подключение'}</span><b>{healthOk?(health.software?'Software GPU':health.backend?.toUpperCase()||'OK'):''}</b></div>
    <a className="icon-btn docs-link" href="/docs" title="Документация" aria-label="Документация"><BookOpen size={18}/><span>Документация</span></a>
    <button className="icon-btn theme-toggle" aria-label="Сменить тему" title="Сменить тему" onClick={()=>setTheme(theme==='dark'||theme==='system'&&matchMedia('(prefers-color-scheme: dark)').matches?'light':'dark')}>{theme==='dark'?<Sun size={18}/>:<Moon size={18}/>}</button>
   </div>
  </header>
  <div className="workspace">
   {drawer&&<button className="drawer-backdrop" aria-label="Закрыть панель" onClick={()=>setDrawer(null)}/>}
   <div className={'left-dock'+(drawer==='layers'?' drawer-open':'')}><div className="drawer-heading"><strong>Слои карты</strong><button className="icon-btn" onClick={()=>setDrawer(null)} aria-label="Закрыть слои"><X size={18}/></button></div><LayerTree layers={layers} catalog={catalog} selected={selected} onSelect={selectLayer} onPatch={patch} onOrder={order} onRefresh={()=>{void refreshLayers();void refreshHealth();}} onToggleMany={all} loading={loading} error={loadError} zoom={zoom}/><div className="mobile-settings"><label className="field">Рендерер<select value={renderer} onChange={e=>setRenderer(e.target.value as Renderer)}><option value="auto">Авто</option><option value="cpu">CPU</option><option value="gpu" disabled={health?.gpu_available!==true}>GPU</option></select></label><label className="checkbox-row"><input type="checkbox" checked={paper} onChange={e=>setPaper(e.target.checked)}/> Бумажный фон</label></div><div className="left-actions"><button className="secondary wide" onClick={()=>{setLayers(ls=>ls.map(l=>l.style?{...l,override:mergeBasicStyle(l.override??l.style,topoStyle(l))}:l));setPaper(true);}}><Palette size={15}/> Топография</button><button className="text-button" onClick={()=>{setLayers(ls=>ls.map(l=>({...l,override:null})));setPaper(false);}}><RefreshCw size={13}/> Стили сервера</button></div></div>
   <main className="map-main"><MapCanvas ref={mapRef} attribution={health?.attribution} layers={layers} renderer={renderer} paper={paper} home={home} bounds={bounds} selecting={selecting} onSelect={b=>{setBounds(b);openExport();}} onSelecting={setSelecting} onZoom={setZoom} refreshEpoch={refreshEpoch} loading={loading} error={loadError}/>
    <div className="map-mobile-bottom"><button className="secondary" onClick={()=>setDrawer('layers')}><Layers3 size={17}/> Слои</button><button className="primary" onClick={openExport}><Download size={17}/> Экспорт</button></div>
   </main>
   <div className={'right-dock'+(drawer==='inspector'?' drawer-open':'')}>
    <div className="drawer-heading"><strong>Инспектор</strong><button className="icon-btn" onClick={()=>setDrawer(null)} aria-label="Закрыть инспектор"><X size={18}/></button></div>
    <div className="inspector-header"><div className="eyebrow"><Map size={15}/> ИНСПЕКТОР</div><div role="tablist" className="tabs"><button role="tab" aria-selected={tab==='style'} onClick={()=>setTab('style')}><Palette size={15}/> Стиль</button><button role="tab" aria-selected={tab==='export'} onClick={()=>setTab('export')}><Download size={15}/> Экспорт</button></div></div>
    <div className="inspector-scroll" role="tabpanel">
    {tab==='style'?current?<><div className="selected-title"><span className="tag">{kindLabel[current.kind]||current.kind}</span><h2>{current.title}</h2><p>{current.id}</p></div><StyleEditor key={current.id} layer={current} onApply={(s:Style|null)=>patch(current.id,{override:s})} templates={templates} onSaveTemplate={saveTemplate} labelSupport={health?.style_features?.labels===true||!!current.style?.label} dashSupport={health?.style_features?.dash===true||!!current.style?.dash} casingSupport={health?.style_features?.casing===true||!!current.style?.casing} symbolSupport={health?.style_features?.symbol===true||!!current.style?.symbol} hatchSupport={health?.style_features?.hatch===true||!!current.style?.hatch}/><MetadataPanel key={'meta-'+current.id} catalog={catalog} layer={current} onGeometry={geometry_type=>patch(current.id,{geometry_type})}/></>:<div className="empty-panel"><Palette size={27}/><p>Выберите слой в каталоге, чтобы настроить его стиль.</p></div>:<ExportPanel layers={layers} renderer={renderer} paper={paper} zoom={zoom} bounds={bounds} selecting={selecting} onBounds={setBounds} selectRegion={selectRegion} viewRegion={()=>{const b=mapRef.current?.extent();if(b)setBounds(b);}}/>}
    </div>
   </div>
  </div>
  <footer className="statusbar"><span><Box size={13}/> XYZ PNG · 256×256 · EPSG:3857</span><span className="backend-label">{health?.software?'Программный адаптер (не аппаратный GPU)':health?.adapter||health?.backend||'Адаптер не определён'}</span><span className="status-docs">WMS 1.1.1 / 1.3.0</span></footer>
 </div>;
}
