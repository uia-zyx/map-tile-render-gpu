import {type ObliqueCamera,obliqueParams} from "./ObliqueControls";
import {ViewportPngExport} from "./ViewportPngExport";
import {MapAttribution} from "./MapAttribution";
import {StudioToolbarGroup} from "../layout/StudioGlassControls";
import {useTranslation,translateIssue} from "../../i18n";
import {PlaceSearch,type Place} from "./PlaceSearch";
import {useEffect,useLayoutEffect,useRef,useState,forwardRef,useImperativeHandle} from 'react';
import {Map as LibreMap,ScaleControl,addProtocol,setWorkerUrl,getVersion,type StyleSpecification,type LayerSpecification,type GeoJSONSource,type MapMouseEvent,type LngLatBoundsLike} from 'maplibre-gl';
import 'maplibre-gl/dist/maplibre-gl.css';
import workerUrl from 'maplibre-gl/dist/maplibre-gl-worker.mjs?url';
import {fromLonLat,toLonLat} from 'ol/proj';
import {Plus,Minus,Home,SquareDashed,LocateFixed,Layers3,Mountain,LoaderCircle,AlertTriangle} from 'lucide-react';
import type {Bounds,HomeView,Layer,Renderer,DrawingGeometry} from '../../domain/types';
import {clampBounds,HALF,tileUrl,layerAtZoom,tileScaleDenominator,hex} from '../../domain';
import {compositeBody,compositeTileUrl,compositeIsDraft,type SharedComposite} from '../../domain/render/sharedComposite';
import {DirectionalPrefetch,tileTemplateUrl,type PrefetchView,type PrefetchTile} from '../../domain/render/directionalPrefetch';
import {browserMetatileLoader,metatileUrl,type MetaSpan} from '../../domain/render/metatileDomain';
import type {TerrainPreview,ContourPreview} from '../../domain/map/terrainPreviewDomain';
import {vectorPreviewPlan,vectorZoomWindow,mvtTileUrl} from '../../domain/render/vectorPreviewDomain';
import {nativeToLibreZoom,libreToNativeZoom} from '../../domain/render/aggregateVectorStyle';
import {studioXyz256Paint} from '../../domain/render/studioXyz256Paint';
import {parseDiagnosticReport,receiptId,type DiagnosticReport} from '../../domain/render/renderDiagnosticsDomain';
import {fetchSharedTile} from '../../domain/render/sharedTileFetch';
import {viewportRenderSchedule} from '../../domain/render/viewportRenderSchedule';
import {RenderHttpError,renderHttpError,renderFailureMessage,type RenderFailure} from '../../domain/render/renderHttpError';
import {RenderHttpNotice} from './RenderHttpNotice';
import {parseObliqueBackend,obliqueBackendLabel,type ObliqueBackend} from '../../domain/render/obliqueBackend';
import {buildProjectedShape,shapePointCount,shapeTools,type DrawingTool} from '../../domain/map/drawingShapes';
setWorkerUrl(workerUrl);
type TileStats={loading:number;loaded:number;mvtLoaded:number;errors:number;detailReduced?:boolean;terrainFlat?:boolean;terrainApproximate?:boolean;gsdGround?:number;gsdLimited?:boolean;backend3d?:ObliqueBackend;blenderDevice?:string;lastError?:string;renderFailures?:ReadonlyMap<string,{failure:RenderFailure;zoom:number}>};
export type MapApi={extent:()=>Bounds|null;currentView:()=>HomeView|null;zoom:()=>number;home:()=>void;select:()=>void;fitTerrain:(extent:Bounds)=>void};
type Props={paused?:boolean;oblique?:ObliqueCamera;prefetchEnabled?:boolean;operatorPreviewBinding?:string;aggregate?:boolean;aggregateStyle?:StyleSpecification|null;onRaster?:()=>void;onSelectErrorLayer?:(id:string)=>void;onRetryRender?:()=>void;drawing?:DrawingGeometry;drawTool?:DrawingTool;onDrawInvalid?:()=>void;onDraw?:(geometry:unknown)=>void;onDrawCancel?:()=>void;metaSpan?:MetaSpan;recoverSources?:boolean;diagnosticFreshEpoch?:number|null;diagnosticGeneration?:string;onTileDiagnostic?:(key:string,report:DiagnosticReport|null|undefined,z:number,generation:string)=>void;inspect?:boolean;onInspect?:(coordinate:number[],resolution:number)=>void;inspectedFeature?:unknown;inspectFit?:boolean;vector?:boolean;vectorEnabled?:boolean;single:boolean;singleReason?:string;contours?:ContourPreview|null;terrainPreview?:TerrainPreview|null;terrainOpacity?:number;shared?:SharedComposite|null;prefix?:string;attribution?:string|null;layers:Layer[];renderer:Renderer;paper:boolean;home:HomeView;homeReady?:boolean;bounds:Bounds|null;selecting:boolean;onSelect:(b:Bounds)=>void;onSelecting:(b:boolean)=>void;onZoom:(z:number)=>void;refreshEpoch:number;loading:boolean;error?:string};

type TileLoad=(coord:PrefetchTile,signal:AbortSignal)=>Promise<ArrayBuffer>;
let serial=0;
const registeredTiles=new Map<string,TileLoad>();
const aborted=()=>new DOMException('Aborted','AbortError');
// The protocol owns only our registered same-origin templates; callers cannot
// pass arbitrary URLs or bypass the existing POST/partial-render validation.
addProtocol('rms-tile',async({url},controller)=>{
 const match=/^rms-tile:\/\/(\d+)\/(\d+)\/(\d+)\/(\d+)$/.exec(url);
 if(!match||controller.signal.aborted)throw aborted();
 const load=registeredTiles.get(match[1]),z=Number(match[2]),x=Number(match[3]),y=Number(match[4]);
 if(!load||z>22||x>=2**z||y>=2**z)throw aborted();
 const data=await load([z,x,y],controller.signal);
 if(controller.signal.aborted)throw aborted();
 return {data};
});
const empty=():GeoJSON.FeatureCollection=>({type:'FeatureCollection',features:[]});
const feature=(geometry:GeoJSON.Geometry):GeoJSON.Feature=>({type:'Feature',properties:{},geometry});
const asLngLat=(p:number[]):[number,number]=>[p[0],p[1]];
const toBounds=(b:Bounds):LngLatBoundsLike=>[asLngLat(toLonLat(b.slice(0,2))),asLngLat(toLonLat(b.slice(2)))];
const boundsOf=(m:LibreMap):Bounds|null=>{const b=m.getBounds();return clampBounds([...fromLonLat([b.getWest(),b.getSouth()]),...fromLonLat([b.getEast(),b.getNorth()])]);};
const verifiedBlenderDevice=(value:string|null)=>value&&['cpu','cuda','optix','hip','oneapi','metal','graphics-auto'].includes(value)?value.toUpperCase():undefined;
const nativeZoom=(m:LibreMap)=>Math.min(22,Math.max(0,Math.round(libreToNativeZoom(m.getZoom()))));
const lat=(n:number)=>Math.max(-85.05112878,Math.min(85.05112878,n));
const background=(paper:boolean):StyleSpecification=>({version:8,sources:{},layers:[{id:'rms-background',type:'background',paint:{'background-color':paper?'#f4eddd':'#e5e9e9'}}]});
const REGION='rms-ui-region',HIGHLIGHT='rms-ui-highlight',SKETCH='rms-ui-sketch',CONTOURS='rms-ui-contours',RELIEF='rms-ui-relief';
type Entry={id:string;identity:string;tileUrl:string;dispose:()=>void;pause:()=>void};
type Config={id:string;url:string;visible:boolean;opacity:number;min_zoom:number;max_zoom:number;body?:string;kind:'raster'|'vector';layer?:Layer};
const boxGeometry=(b:Bounds):GeoJSON.Polygon=>{
 const [a,c]=toBounds(b) as [[number,number],[number,number]];
 return {type:'Polygon',coordinates:[[a,[c[0],a[1]],c,[a[0],c[1]],a]]};
};
function geometryBounds(raw:unknown):Bounds|null{
 const points:number[][]=[];
 const scan=(v:unknown)=>{if(!Array.isArray(v))return;if(v.length>=2&&typeof v[0]==='number'&&typeof v[1]==='number'&&Number.isFinite(v[0])&&Number.isFinite(v[1]))points.push(v as number[]);else v.forEach(scan);};
 const visit=(v:unknown)=>{if(!v||typeof v!=='object')return;const o=v as Record<string,unknown>;if(o.type==='FeatureCollection'&&Array.isArray(o.features))o.features.forEach(visit);else if(o.type==='Feature')visit(o.geometry);else if(o.type==='GeometryCollection'&&Array.isArray(o.geometries))o.geometries.forEach(visit);else scan(o.coordinates);};
 visit(raw);if(!points.length)return null;
 let w=Infinity,s=Infinity,e=-Infinity,n=-Infinity;for(const p of points){w=Math.min(w,p[0]);e=Math.max(e,p[0]);s=Math.min(s,p[1]);n=Math.max(n,p[1]);}
 // A point also deserves a useful extent for fitBounds.
 const a=fromLonLat([w,lat(s)]),b=fromLonLat([e,lat(n)]);
 return clampBounds([a[0]-.05,a[1]-.05,b[0]+.05,b[1]+.05]);
}
function drawingGeometry(kind:DrawingGeometry,tool:DrawingTool,points:[number,number][],preview=false):GeoJSON.Geometry|null{
 if(tool!=='free'){
  const shape=buildProjectedShape(tool,points.map(p=>fromLonLat(p)));
  if(!shape)return preview&&points.length>=2?{type:'LineString',coordinates:points}:null;
  return shape.type==='Polygon'?{type:'Polygon',coordinates:shape.coordinates.map(r=>r.map(p=>toLonLat(p)))}:{type:'LineString',coordinates:shape.coordinates.map(p=>toLonLat(p))};
 }
 if(kind==='point')return points.length?{type:'Point',coordinates:points[0]}:null;
 if(kind==='line')return points.length>=2?{type:'LineString',coordinates:points}:null;
 if(points.length<3)return preview&&points.length>=2?{type:'LineString',coordinates:points}:null;
 const projected=points.map(p=>fromLonLat(p));const a=projected[0];
 const area=projected.reduce((sum,p,i)=>{const q=projected[(i+1)%projected.length];return sum+(p[0]-a[0])*(q[1]-a[1])-(p[1]-a[1])*(q[0]-a[0]);},0);
 if(!Number.isFinite(area)||Math.abs(area)<.0001)return null;
 return {type:'Polygon',coordinates:[[...points,points[0]]]};
}
function vectorPaint(l:Layer,source:string,z:number):LayerSpecification[]{
 const s=l.style;if(!s)return [];
 const common={source,'source-layer':'data',minzoom:Math.max(0,nativeToLibreZoom(z)-.499),maxzoom:nativeToLibreZoom(z)+.5};
 const out:LayerSpecification[]=[];
 // At z0 MapLibre layers' minzoom cannot be negative: omit the gate.
 const base=z===0?{source,'source-layer':'data'}:common;
 if(s.fill[3]>0)out.push({...base,id:source+'-fill',type:'fill',filter:['==',['geometry-type'],'Polygon'],paint:{'fill-color':hex(s.fill),'fill-opacity':s.fill[3]*l.opacity}});
 if(s.width>0&&s.stroke[3]>0)out.push({...base,id:source+'-line',type:'line',filter:['any',['==',['geometry-type'],'Polygon'],['==',['geometry-type'],'LineString']],layout:{'line-cap':'round','line-join':'round'},paint:{'line-color':hex(s.stroke),'line-width':s.width,'line-opacity':s.stroke[3]*l.opacity}});
 if(s.radius>0&&s.point[3]>0)out.push({...base,id:source+'-point',type:'circle',filter:['==',['geometry-type'],'Point'],paint:{'circle-color':hex(s.point),'circle-radius':s.radius,'circle-opacity':s.point[3]*l.opacity}});
 return out;
}

export const MapCanvas=forwardRef<MapApi,Props>(function MapCanvas(props,ref){
 const {t,language}=useTranslation();
 const mapStatusRef=useRef<HTMLDivElement>(null);
 useLayoutEffect(()=>{const status=mapStatusRef.current,panel=status?.parentElement;if(!status||!panel)return;const measure=()=>{const bottom=Math.ceil(status.offsetTop+status.offsetHeight);const next=bottom+'px';if(panel.style.getPropertyValue('--map-status-bottom')!==next)panel.style.setProperty('--map-status-bottom',next);};const ro=new ResizeObserver(measure);ro.observe(status);ro.observe(panel);measure();return()=>{ro.disconnect();panel.style.removeProperty('--map-status-bottom');};},[]);
 const host=useRef<HTMLDivElement>(null),map=useRef<LibreMap|null>(null),appliedHome=useRef<HomeView|null>(null),callbacks=useRef(props);callbacks.current=props;
 const records=useRef(new Map<string,Entry>()),styleIdentity=useRef(''),lastSourceData=useRef(new Map<string,{source:GeoJSONSource;data:unknown}>());
 const counters=useRef<TileStats>({loading:0,loaded:0,mvtLoaded:0,errors:0}),raf=useRef(0),[stats,setStats]=useState(counters.current),[zoom,setZoom]=useState(props.home.zoom),[coords,setCoords]=useState([props.home.lon,props.home.lat]);
 const [vectorStatus,setVectorStatus]=useState<'loading'|'ready'|'error'>('loading'),[vectorDetail,setVectorDetail]=useState(''),[initializationError,setInitializationError]=useState(false);
 const viewportMode=Boolean(props.oblique?.blenderViewport&&['cycles','eevee'].includes(props.oblique.renderer??''));
 const [viewportImage,setViewportImage]=useState<{url:string;blob:Blob;bounds:Bounds;identity:string}|null>(null);
 const [viewportStatus,setViewportStatus]=useState<'idle'|'rendering'|'ready'|'cancelled'|'error'>('idle');
 const viewportCancel=useRef<AbortController|null>(null);
 const [viewportEpoch,retryViewport]=useState(0);
 const [mapReady,setMapReady]=useState(false);
 const viewportSettings=viewportMode&&props.oblique?obliqueParams(props.oblique,props.layers.filter(l=>l.visible&&l.opacity>0).map(l=>l.id)).toString():'';
 useEffect(()=>{
  const m=map.current;if(!m||!mapReady||!viewportMode||props.paused){setViewportImage(null);setViewportStatus('idle');return;}
  let active=true;
  const scheduler=viewportRenderSchedule(()=>{
    const bounds=boundsOf(m);if(!bounds)return null;
    const z=nativeZoom(m),canvas=m.getCanvas();
    const width=Math.max(1,Math.round(canvas.clientWidth)),height=Math.max(1,Math.round(canvas.clientHeight));
    if(z<10||width>4096||height>4096){setViewportStatus('error');counters.current.lastError='Рендер экрана доступен при z10–22 и размере до 4096 px';counters.current.errors=1;counters.current.loading=0;publish();return null;}
    const next=JSON.stringify([bounds,z,width,height,viewportSettings,props.prefix,props.refreshEpoch,viewportEpoch]);
    return {key:next,value:{bounds,z,width,height}};
   },async({bounds,z,width,height},next,ctrl)=>{
    viewportCancel.current=ctrl;
    setViewportStatus('rendering');counters.current.loading=1;counters.current.errors=0;counters.current.lastError=undefined;counters.current.renderFailures=undefined;publish();
    const q=new URLSearchParams(viewportSettings);q.set('viewport_bbox',bounds.join(','));q.set('viewport_width',String(width));q.set('viewport_height',String(height));
    const valid=()=>active&&!ctrl.signal.aborted&&scheduler.current()===ctrl;
    try{
     const response=await fetch((props.prefix??'')+'/viewport3d/'+z+'?'+q.toString(),{signal:ctrl.signal,cache:'no-store'});
     if(!valid())return;
     if(!response.ok||!response.headers.get('content-type')?.includes('image/png'))throw await renderHttpError(response,callbacks.current.layers,'@viewport');
     if(response.headers.get('x-map-3d-render-mode')!=='viewport'||response.headers.get('x-map-3d-viewport-size')!==width+'x'+height)throw Error('Сервер не подтвердил режим и размер кадра');
     const blob=await response.blob();if(!valid())return;
     const mode=response.headers.get('x-map-3d-terrain-grounding');counters.current.terrainFlat=mode==='no-measured-facets';counters.current.terrainApproximate=mode==='approximate-dsm';
     counters.current.backend3d=parseObliqueBackend(response.headers.get('x-map-3d-backend'))??undefined;counters.current.blenderDevice=verifiedBlenderDevice(response.headers.get('x-map-3d-device'));
     const gsd=Number(response.headers.get('x-map-3d-gsd-effective-ground-m'));counters.current.gsdGround=gsd>0?gsd:undefined;counters.current.gsdLimited=response.headers.get('x-map-3d-gsd-limit')!=='none';
     setViewportImage({url:URL.createObjectURL(blob),blob,bounds,identity:next});setViewportStatus('ready');counters.current.loaded=1;
    }catch(error){if(!valid())return;setViewportStatus('error');counters.current.errors=1;counters.current.lastError=error instanceof Error?error.message:String(error);if(error instanceof RenderHttpError)counters.current.renderFailures=new Map([['@viewport',{failure:error.detail,zoom:z}]]);}
    finally{if(valid()){viewportCancel.current=null;counters.current.loading=0;publish();}}
   },()=>m.isMoving());
  const moved=scheduler.schedule;
  const cancelMoving=()=>{
   // MapLibre.resize emits synthetic movestart/moveend even if its dimensions
   // are unchanged. Only a genuinely moving camera should abort right away.
   const rendering=Boolean(scheduler.current());
   if(!scheduler.moving())return;
   if(rendering)setViewportStatus('idle');
   viewportCancel.current=null;counters.current.loading=0;publish();
  };
  m.on('movestart',cancelMoving);m.on('moveend',moved);m.on('resize',moved);moved();
  return()=>{active=false;scheduler.dispose();viewportCancel.current=null;m.off('movestart',cancelMoving);m.off('moveend',moved);m.off('resize',moved);counters.current.loading=0;publish();};
 },[mapReady,viewportMode,props.paused,props.prefix,props.refreshEpoch,viewportSettings,viewportEpoch]);
 useEffect(()=>{const url=viewportImage?.url;return()=>{if(url)URL.revokeObjectURL(url);};},[viewportImage?.url]);
 const [terrainImage,setTerrainImage]=useState<{blob:Blob;url:string}|null>(null);
 const points=useRef<[number,number][]>([]),drawingData=useRef<GeoJSON.GeoJSON>(empty()),dragData=useRef<GeoJSON.GeoJSON|null>(null);
 const vectorPlan=props.vector&&!props.aggregate?vectorPreviewPlan(props.layers,props.vectorEnabled===true,zoom):null;
 const publish=()=>{if(!raf.current)raf.current=requestAnimationFrame(()=>{raf.current=0;setStats({...counters.current});});};
 const viewport=():PrefetchView|null=>{const m=map.current,b=m&&boundsOf(m);if(!m||!b)return null;return {z:nativeZoom(m),center:fromLonLat(m.getCenter().toArray()),extent:b};};
 const regionData=useRef<GeoJSON.GeoJSON>(empty());const inspectedData=useRef<GeoJSON.GeoJSON>(empty());
 const overlay=(id:string,data:GeoJSON.GeoJSON)=>{const src=map.current?.getSource<GeoJSONSource>(id);if(!src)return;const last=lastSourceData.current.get(id);if(last?.source!==src||last.data!==data){lastSourceData.current.set(id,{source:src,data});src.setData(data);}};
 const sync=()=>{overlay(REGION,dragData.current??regionData.current);overlay(HIGHLIGHT,inspectedData.current);overlay(SKETCH,drawingData.current);};
 const sketch=(hover?:[number,number])=>{const p=callbacks.current,all=hover?[...points.current,hover]:points.current;const geom=p.drawing?drawingGeometry(p.drawing,p.drawTool??'free',all,true):null;
  drawingData.current=geom?feature(geom):empty();overlay(SKETCH,drawingData.current);
 };
 const clearDrawing=()=>{points.current=[];drawingData.current=empty();overlay(SKETCH,drawingData.current);};
 const finishDrawing=()=>{const p=callbacks.current,geom=p.drawing?drawingGeometry(p.drawing,p.drawTool??'free',points.current):null;clearDrawing();if(geom)p.onDraw?.(geom);else p.onDrawInvalid?.();};
 const addDrawPoint=(ev:MapMouseEvent)=>{const p=callbacks.current;if(!p.drawing||p.selecting)return;
  const point=asLngLat(ev.lngLat.wrap().toArray()),last=points.current.at(-1),tool=p.drawTool??'free';
  if(!point.every(Number.isFinite)||Math.abs(point[1])>85.05112878)return;
  if(!last||Math.hypot(last[0]-point[0],last[1]-point[1])>1e-10)points.current.push(point);
  if(p.drawing==='point'||tool!=='free'&&points.current.length>=shapePointCount(tool))finishDrawing();else sketch();
 };
 useEffect(()=>{
  if(!host.current)return;const target=host.current;let m:LibreMap|undefined;let active=true;
  const start=callbacks.current.home;
  try{
   m=new LibreMap({container:target,style:background(callbacks.current.paper),center:[start.lon,start.lat],zoom:nativeToLibreZoom(start.zoom),minZoom:nativeToLibreZoom(0),maxZoom:nativeToLibreZoom(22),zoomSnap:1,renderWorldCopies:false,dragRotate:false,pitchWithRotate:false,boxZoom:false,attributionControl:false,fadeDuration:0,maxPitch:0});
   map.current=m;setMapReady(true);appliedHome.current=start;m.touchZoomRotate.disableRotation();m.addControl(new ScaleControl({unit:'metric'}),'bottom-left');
   m.on('error',e=>{const event=e as unknown as {sourceId?:string;error?:{status?:number}};if(active&&callbacks.current.aggregate&&callbacks.current.aggregateStyle&&(!event.sourceId||event.sourceId==='map-data')){setVectorStatus('error');const status=event.error?.status;setVectorDetail(typeof status==='number'&&Number.isInteger(status)&&status>=400&&status<=599?'HTTP '+status+' · PBF':'Тайл PBF недоступен');}});
   m.on('idle',()=>{if(active&&callbacks.current.aggregate&&callbacks.current.aggregateStyle&&m!.isSourceLoaded('map-data'))setVectorStatus(s=>s==='error'?'error':'ready');});
   m.on('styledata',sync);m.on('style.load',sync);
   m.on('mousemove',ev=>{setCoords(ev.lngLat.wrap().toArray());if(callbacks.current.drawing&&points.current.length)sketch(asLngLat(ev.lngLat.wrap().toArray()));});
   m.on('moveend',()=>{if(active){const z=nativeZoom(m!);setZoom(z);callbacks.current.onZoom(z);setCoords(m!.getCenter().wrap().toArray());}});
   m.on('click',ev=>{
    const p=callbacks.current;if(p.drawing){addDrawPoint(ev);return;}
    if(p.inspect&&!p.selecting&&!p.aggregate)p.onInspect?.(fromLonLat(ev.lngLat.wrap().toArray()),2*HALF/(256*2**libreToNativeZoom(m!.getZoom())));
   });
   m.on('dblclick',ev=>{if(callbacks.current.drawing&&(callbacks.current.drawTool??'free')==='free'&&callbacks.current.drawing!=='point'){ev.preventDefault();finishDrawing();}});
  }catch{setInitializationError(true);setVectorStatus('error');setVectorDetail('WebGL недоступен');}
  // Region selection uses the same camera as both server PNG and PBF. No
  // hidden OL map/secondary camera or duplicated request is involved.
  let startPoint:[number,number]|null=null,pointer:number|null=null;
  const lnglat=(e:PointerEvent):[number,number]=>{const r=target.getBoundingClientRect();return asLngLat(m!.unproject([e.clientX-r.left,e.clientY-r.top]).wrap().toArray());};
  const box=(a:[number,number],b:[number,number]):Bounds|null=>{const x=fromLonLat(a),y=fromLonLat(b);return clampBounds([Math.min(x[0],y[0]),Math.min(x[1],y[1]),Math.max(x[0],y[0]),Math.max(x[1],y[1])]);};
  const down=(e:PointerEvent)=>{if(!m||!callbacks.current.selecting||e.button!==0)return;e.preventDefault();e.stopPropagation();startPoint=lnglat(e);pointer=e.pointerId;try{target.setPointerCapture(pointer);}catch{}};
  const move=(e:PointerEvent)=>{if(!startPoint||e.pointerId!==pointer||!m)return;e.preventDefault();e.stopPropagation();const b=box(startPoint,lnglat(e));if(b){dragData.current=feature(boxGeometry(b));overlay(REGION,dragData.current);}};
  const end=(e:PointerEvent)=>{if(!startPoint||e.pointerId!==pointer||!m)return;e.preventDefault();e.stopPropagation();const b=e.type==='pointerup'?box(startPoint,lnglat(e)):null;startPoint=null;pointer=null;dragData.current=null;overlay(REGION,regionData.current);if(b)callbacks.current.onSelect(b);callbacks.current.onSelecting(false);};
  target.addEventListener('pointerdown',down,true);target.addEventListener('pointermove',move,true);target.addEventListener('pointerup',end,true);target.addEventListener('pointercancel',end,true);
  const keyboard=(e:KeyboardEvent)=>{if((e.target as HTMLElement|null)?.closest('input,textarea,select,[contenteditable=true]'))return;const p=callbacks.current;
   if(e.key==='Escape'){if(p.drawing){e.preventDefault();clearDrawing();p.onDrawCancel?.();}else if(p.selecting){e.preventDefault();startPoint=null;pointer=null;dragData.current=null;overlay(REGION,regionData.current);p.onSelecting(false);}}
   else if(p.drawing&&e.key==='Backspace'){e.preventDefault();points.current.pop();sketch();}
   else if(p.drawing&&(p.drawTool??'free')==='free'&&e.key==='Enter'){e.preventDefault();finishDrawing();}
  };
  window.addEventListener('keydown',keyboard);
  const observer=new ResizeObserver(()=>m?.resize());observer.observe(target);
  return()=>{active=false;observer.disconnect();window.removeEventListener('keydown',keyboard);target.removeEventListener('pointerdown',down,true);target.removeEventListener('pointermove',move,true);target.removeEventListener('pointerup',end,true);target.removeEventListener('pointercancel',end,true);for(const r of records.current.values())r.dispose();records.current.clear();m?.remove();map.current=null;appliedHome.current=null;lastSourceData.current.clear();cancelAnimationFrame(raf.current);};
 },[]);
 useEffect(()=>{const m=map.current;if(!m)return;
  if(props.drawing&&props.drawTool&&props.drawTool!=='free'&&!shapeTools(props.drawing).includes(props.drawTool)){callbacks.current.onDrawInvalid?.();return;}
  clearDrawing();if(props.drawing)m.doubleClickZoom.disable();else m.doubleClickZoom.enable();
 },[props.drawing,props.drawTool]);
 useEffect(()=>{const m=map.current;if(!m)return;
  if(props.selecting)m.dragPan.disable();else m.dragPan.enable();
  m.getCanvas().style.cursor=props.selecting||props.inspect||props.drawing?'crosshair':'';
  if(!props.selecting){dragData.current=null;overlay(REGION,regionData.current);}
 },[props.selecting,props.inspect,props.drawing]);
 useEffect(()=>{regionData.current=props.bounds?feature(boxGeometry(props.bounds)):empty();overlay(REGION,dragData.current??regionData.current);},[props.bounds]);
 useEffect(()=>{inspectedData.current=empty();if(props.inspectedFeature&&typeof props.inspectedFeature==='object'){
  const raw=props.inspectedFeature as GeoJSON.GeoJSON;if(['FeatureCollection','Feature','Point','MultiPoint','LineString','MultiLineString','Polygon','MultiPolygon','GeometryCollection'].includes(raw.type))inspectedData.current=raw;
 }
 overlay(HIGHLIGHT,inspectedData.current);
 const m=map.current,b=props.inspectFit?geometryBounds(props.inspectedFeature):null;if(m&&b)m.fitBounds(toBounds(b),{maxZoom:nativeToLibreZoom(Math.max(14,nativeZoom(m))),padding:60,duration:180});
 },[props.inspectedFeature,props.inspectFit]);
 useEffect(()=>{if(!props.terrainPreview){setTerrainImage(null);return;}const blob=props.terrainPreview.blob,url=URL.createObjectURL(blob);setTerrainImage({blob,url});return()=>URL.revokeObjectURL(url);},[props.terrainPreview]);
 useEffect(()=>{
  const m=map.current;if(!m)return;
  const previewBinding=props.operatorPreviewBinding,metaSpan=props.oblique||previewBinding?1:props.single?props.metaSpan??1:1,exact=!props.oblique&&(props.vector||metaSpan!==1)?vectorZoomWindow(zoom):null;
  const obliqueUrl=props.oblique&&!viewportMode?(props.prefix??'')+'/tiles3d/{z}/{x}/{y}.png?'+obliqueParams(props.oblique,props.layers.filter(l=>l.visible&&l.opacity>0).map(l=>l.id)).toString():null;
  const configured:Config[]=props.paused||viewportMode?[]:obliqueUrl?[{id:'@oblique',url:obliqueUrl,visible:true,opacity:1,min_zoom:0,max_zoom:22,kind:'raster'}]:props.aggregate?[]:props.single||previewBinding
   ?(props.shared?[{id:'@shared',url:previewBinding?(props.prefix??'')+'/tegola/preview/composite/{z}/{x}/{y}.png?binding='+encodeURIComponent(previewBinding):metaSpan!==1?metatileUrl(props.shared,metaSpan,props.prefix):compositeTileUrl(props.shared,props.renderer,props.prefix,false,props.recoverSources),body:metaSpan!==1?undefined:compositeBody(props.shared,props.renderer,props.recoverSources||!!previewBinding),visible:true,opacity:1,min_zoom:0,max_zoom:22,kind:'raster'}]:[])
   :(vectorPlan?(vectorPlan.reason?[]:vectorPlan.rasters):props.layers).filter(l=>l.visible&&l.opacity>0&&layerAtZoom(l,zoom)).map(l=>({...l,kind:'raster' as const,url:tileUrl(l,props.renderer,false,props.prefix)}));
  if(!props.paused&&!props.oblique&&!previewBinding&&!props.aggregate&&vectorPlan&&!vectorPlan.reason)for(const l of vectorPlan.vectors)configured.push({id:l.id,url:mvtTileUrl(l.id,props.prefix),visible:true,opacity:l.opacity,min_zoom:0,max_zoom:22,kind:'vector',layer:l});
  if(!props.single&&configured.length>1){const ranks=new Map(props.layers.map((l,i)=>[l.id,i]));configured.sort((a,b)=>(ranks.get(a.id)??-1)-(ranks.get(b.id)??-1));}
  const wanted=new Set(configured.map(l=>l.id));for(const [id,r] of records.current)if(!wanted.has(id)){r.dispose();records.current.delete(id);}
  const style:StyleSpecification=!props.paused&&props.aggregateStyle&&props.aggregate?{...props.aggregateStyle,sources:{...props.aggregateStyle.sources},layers:[...props.aggregateStyle.layers]}:background(props.paper);
  for(const l of configured){
   const shared=l.id==='@shared',oblique=l.id==='@oblique',diagnosticGeneration=shared&&(props.recoverSources||previewBinding)?props.diagnosticGeneration??'':'';
   const identity=JSON.stringify([l.kind,l.url,l.body,exact?.z,props.refreshEpoch,diagnosticGeneration,metaSpan]);
   let record=records.current.get(l.id);
   if(!record||record.identity!==identity){
    record?.dispose();
    if(shared){counters.current.lastError=undefined;counters.current.renderFailures=undefined;counters.current.errors=0;publish();}
    const id=String(++serial),tileUrl='rms-tile://'+id+'/{z}/{x}/{y}',pending=new Set<AbortController>();
    let disposed=false;const errorPrefix=id+':';
    const clearError=(key?:string)=>{const current=counters.current.renderFailures;if(!current?.size)return;const next=new Map(current);if(key)next.delete(key);else for(const k of next.keys())if(k.startsWith(errorPrefix))next.delete(k);if(next.size!==current.size){counters.current.renderFailures=next;publish();}};
    const note=(key:string,failure:RenderFailure,z:number)=>{const next=new Map(counters.current.renderFailures);next.delete(key);next.set(key,{failure,zoom:z});while(next.size>128)next.delete(next.keys().next().value!);counters.current.renderFailures=next;publish();};
    const groupLoader=metaSpan!==1&&shared?browserMetatileLoader(l.url,metaSpan,props.layers):null;
    const eligible=shared&&!previewBinding&&!groupLoader&&!props.vector&&!compositeIsDraft(props.shared);
    const prefetch=eligible?new DirectionalPrefetch({
     ready:()=>{const p=callbacks.current;return p.prefetchEnabled!==false&&!disposed&&pending.size===0&&counters.current.loading===0&&!p.loading&&!p.selecting&&!p.drawing&&!p.inspect&&p.diagnosticFreshEpoch!==p.refreshEpoch&&document.visibilityState==='visible'&&!m.isMoving()&&!(navigator as Navigator&{connection?:{saveData?:boolean}}).connection?.saveData;},
     request:async(coord,signal)=>{const headers:Record<string,string>={'X-Map-Prefetch':'1'};if(l.body)headers['Content-Type']='application/json';const response=await fetch(tileTemplateUrl(l.url,coord),{signal,headers,cache:'no-store',...(l.body?{method:'POST',body:l.body}:{})});const ok=response.ok&&response.headers.get('content-type')?.includes('image/png')&&response.headers.get('x-map-partial')!=='true';try{await response.body?.cancel();}catch{}return !!ok;}
    },l.min_zoom,l.max_zoom):null;
    prefetch?.reset(viewport());
    const moving=()=>prefetch?.pause(),moved=()=>{if(callbacks.current.prefetchEnabled===false)return;const v=viewport();if(v)prefetch?.moved(v);},hidden=()=>{if(document.visibilityState!=='visible')prefetch?.pause();};
    if(prefetch){m.on('movestart',moving);m.on('moveend',moved);document.addEventListener('visibilitychange',hidden);}
    const blender=oblique&&(props.oblique?.renderer==='cycles'||props.oblique?.renderer==='eevee');
    const lanes:Promise<void>[]=blender?[Promise.resolve()]:[Promise.resolve(),Promise.resolve()];let nextLane=0;
    registeredTiles.set(id,async(coord,signal)=>{
     if(disposed||signal.aborted)throw aborted();
     const ctrl=new AbortController(),cancel=()=>ctrl.abort();signal.addEventListener('abort',cancel,{once:true});if(signal.aborted)ctrl.abort();pending.add(ctrl);
     const current=()=>!disposed&&!ctrl.signal.aborted&&pending.has(ctrl),src=tileTemplateUrl(l.url,coord),key=errorPrefix+src;
     counters.current.loading++;prefetch?.visibleStarted();publish();
     let success=false;
     const run=async()=>{
      if(!current())throw aborted();
      if(groupLoader)return (await groupLoader.tile(...coord,ctrl.signal)).arrayBuffer();
      const p=callbacks.current,recover=shared&&(p.recoverSources===true||!!previewBinding);
      const body=l.body&&recover&&!previewBinding&&p.diagnosticFreshEpoch===p.refreshEpoch?JSON.stringify({...JSON.parse(l.body),fresh:true}):l.body;
      const opts:RequestInit={signal:ctrl.signal,...(body?{method:'POST',headers:{'Content-Type':'application/json'},body}: {})};
      const response=await fetchSharedTile(()=>fetch(src,opts),ctrl.signal,current);
      if(!response||!current())throw aborted();
      const contentType=response.headers.get('content-type')??'';
      if(!response.ok||!contentType.includes(l.kind==='vector'?'application/vnd.mapbox-vector-tile':'image/png'))throw await renderHttpError(response,p.layers,shared?undefined:l.id);
      if(response.headers.get('x-map-partial')==='true')prefetch?.failVisible();
      if(oblique&&current()){
       if(response.headers.get('x-map-3d-detail-profile')==='reduced-decoration')counters.current.detailReduced=true;
       if(coord[0]===nativeZoom(m)){const actualBackend=parseObliqueBackend(response.headers.get('x-map-3d-backend'));if(actualBackend)counters.current.backend3d=actualBackend;counters.current.blenderDevice=verifiedBlenderDevice(response.headers.get('x-map-3d-device'));const mode=response.headers.get('x-map-3d-terrain-grounding');if(mode==='no-measured-facets')counters.current.terrainFlat=true;if(mode==='approximate-dsm')counters.current.terrainApproximate=true;}
       const raw=response.headers.get('x-map-3d-gsd-effective-ground-m'),value=raw===null?NaN:Number(raw);
       if(Number.isFinite(value)&&value>0){counters.current.gsdGround=value;counters.current.gsdLimited=response.headers.get('x-map-3d-gsd-limit')!=='none'}
      }

      const data=await response.arrayBuffer();
      if(l.kind==='vector'&&data.byteLength>4*1024*1024)throw Error('MVT payload exceeds budget');
      if(recover&&current()){
       const partial=response.headers.get('x-map-partial')==='true';
       if(!partial)callbacks.current.onTileDiagnostic?.(src,null,coord[0],diagnosticGeneration);
       else{
        let report:DiagnosticReport|undefined;const receipt=receiptId(response.headers.get('x-map-diagnostic'));
        if(receipt){const detailCtrl=new AbortController(),stop=()=>detailCtrl.abort();ctrl.signal.addEventListener('abort',stop,{once:true});const timer=setTimeout(stop,3000);
         try{const detail=await fetch((p.prefix??'')+(previewBinding?'/tegola/preview/diagnostics/'+receipt+'?binding='+encodeURIComponent(previewBinding):'/diagnostics/'+receipt),{signal:detailCtrl.signal,cache:'no-store'});if(detail.ok){const parsed=parseDiagnosticReport(await detail.json(),p.layers.map(row=>row.id));if(parsed&&parsed.tile.z===coord[0]&&parsed.tile.x===coord[1]&&parsed.tile.y===coord[2])report=parsed;}}catch{}finally{clearTimeout(timer);ctrl.signal.removeEventListener('abort',stop);}
        }
        if(current())callbacks.current.onTileDiagnostic?.(src,report,coord[0],diagnosticGeneration);
       }
      }
      return data;
     };
     try{
      let data:ArrayBuffer;
      if((shared||oblique)&&!groupLoader){const lane=nextLane++%lanes.length;const job=lanes[lane].then(run,run);lanes[lane]=job.then(()=>{},()=>{});data=await job;}else data=await run();
      if(!current())throw aborted();clearError(key);success=true;if(l.kind==='vector')counters.current.mvtLoaded++;else counters.current.loaded++;return data;
     }catch(error){if(current()){if(error instanceof RenderHttpError)note(key,error.detail,coord[0]);else counters.current.lastError='Тайл недоступен';counters.current.errors++;}throw error;}
     finally{signal.removeEventListener('abort',cancel);if(pending.delete(ctrl)){counters.current.loading=Math.max(0,counters.current.loading-1);if(!ctrl.signal.aborted&&!disposed)prefetch?.visibleDone(coord,success);publish();}}
    });
    record={id,identity,tileUrl,pause:moving,dispose:()=>{disposed=true;registeredTiles.delete(id);clearError();prefetch?.dispose();if(prefetch){m.off('movestart',moving);m.off('moveend',moved);document.removeEventListener('visibilitychange',hidden);}groupLoader?.clear();counters.current.loading=Math.max(0,counters.current.loading-pending.size);for(const c of pending)c.abort();pending.clear();publish();}};
    records.current.set(l.id,record);
   }
   const id='rms-tile-'+record.id;
   const minzoom=exact?.z??l.min_zoom,maxzoom=exact?.z??l.max_zoom;
   if(l.kind==='raster'){
    style.sources[id]={type:'raster',tiles:[record.tileUrl],tileSize:256,scheme:'xyz',minzoom,maxzoom};
    style.layers.push({id,type:'raster',source:id,...(exact&&exact.z>0?{minzoom:Math.max(0,nativeToLibreZoom(exact.z)-.499),maxzoom:nativeToLibreZoom(exact.z)+.5}:{}),paint:{'raster-opacity':l.opacity,'raster-fade-duration':0,'raster-resampling':'nearest'}});
   }else if(l.layer){
    // Vector TileJSON's advertised native tile size is necessary with a
    // 512px MapLibre zoom camera; inline vector tileSize is invalid spec.
    const tileJSON={tilejson:'3.0.0',scheme:'xyz',tiles:[record.tileUrl],tileSize:256,minzoom,maxzoom,vector_layers:[{id:'data',fields:{},minzoom,maxzoom}]};
    style.sources[id]={type:'vector',url:'data:application/json,'+encodeURIComponent(JSON.stringify(tileJSON)),scheme:'xyz',minzoom,maxzoom};
    style.layers.push(...vectorPaint(l.layer,id,minzoom));
   }
  }
  if(!props.paused&&viewportMode&&viewportImage){const [sw,ne]=toBounds(viewportImage.bounds) as [[number,number],[number,number]];style.sources['rms-blender-viewport']={type:'image',url:viewportImage.url,coordinates:[[sw[0],ne[1]],ne,[ne[0],sw[1]],sw]};style.layers.push({id:'rms-blender-viewport',type:'raster',source:'rms-blender-viewport',paint:{'raster-fade-duration':0}});}
  if(!props.paused&&!props.oblique&&!props.aggregate&&props.terrainPreview&&terrainImage?.blob===props.terrainPreview.blob&&!vectorPlan?.reason){const [sw,ne]=toBounds(props.terrainPreview.extent) as [[number,number],[number,number]];style.sources[RELIEF]={type:'image',url:terrainImage.url,coordinates:[[sw[0],ne[1]],ne,[ne[0],sw[1]],sw]};style.layers.push({id:RELIEF,type:'raster',source:RELIEF,paint:{'raster-opacity':props.terrainOpacity??.85,'raster-fade-duration':0}});}
  if(!props.paused&&!props.oblique&&!props.aggregate&&props.contours&&!vectorPlan?.reason){style.sources[CONTOURS]={type:'geojson',data:props.contours.geojson as GeoJSON.GeoJSON,maxzoom:22,tolerance:0};style.layers.push({id:CONTOURS,type:'line',source:CONTOURS,paint:{'line-color':'#875332','line-width':['case',['to-boolean',['get','index']],1.75,1],'line-opacity':['case',['to-boolean',['get','index']],1,.7]}},{id:CONTOURS+'-label',type:'symbol',source:CONTOURS,filter:['to-boolean',['get','index']],layout:{'symbol-placement':'line','symbol-spacing':220,'text-field':['to-string',['get','ELEV']],'text-size':11,'text-font':['sans-serif']},paint:{'text-color':'#875332','text-halo-color':'#fff8e9','text-halo-width':1.5}});}
  for(const [id,color,opacity] of [[REGION,'#2563eb',.12],[HIGHLIGHT,'#f97316',.20],[SKETCH,'#2563eb',.15]] as const){
   style.sources[id]={type:'geojson',data:empty(),maxzoom:22,tolerance:0};
   style.layers.push({id:id+'-fill',type:'fill',source:id,filter:['==',['geometry-type'],'Polygon'],paint:{'fill-color':color,'fill-opacity':opacity}},{id:id+'-line',type:'line',source:id,filter:['any',['==',['geometry-type'],'Polygon'],['==',['geometry-type'],'LineString']],paint:{'line-color':color,'line-width':id===HIGHLIGHT?3:2,...(id===REGION?{'line-dasharray':[3.5,2]}:{})}},{id:id+'-point',type:'circle',source:id,filter:['==',['geometry-type'],'Point'],paint:{'circle-color':color,'circle-radius':id===HIGHLIGHT?8:4,'circle-opacity':.7,'circle-stroke-width':2,'circle-stroke-color':color}});
  }
  const displayStyle=studioXyz256Paint(style,getVersion());
  const next=JSON.stringify(displayStyle);
  if(next!==styleIdentity.current){styleIdentity.current=next;lastSourceData.current.clear();
   setVectorStatus('loading');setVectorDetail('');
   try{m.setStyle(displayStyle,{diff:true});sync();}catch{setInitializationError(true);}
  }
 },[props.paused,props.oblique,props.layers,props.renderer,props.prefix,props.shared,props.single,props.vector,props.vectorEnabled,props.metaSpan,props.refreshEpoch,zoom,props.recoverSources,props.diagnosticGeneration,props.aggregate,props.aggregateStyle,props.operatorPreviewBinding,props.paper,props.terrainPreview,props.terrainOpacity,terrainImage,props.contours,viewportMode,viewportImage]);
 useEffect(()=>{if(props.prefetchEnabled===false||props.selecting||props.drawing||props.inspect||props.loading)for(const e of records.current.values())e.pause();},[props.prefetchEnabled,props.selecting,props.drawing,props.inspect,props.loading]);
 useEffect(()=>{counters.current.loaded=0;counters.current.mvtLoaded=0;counters.current.errors=0;counters.current.detailReduced=undefined;counters.current.terrainFlat=undefined;counters.current.terrainApproximate=undefined;counters.current.gsdGround=undefined;counters.current.gsdLimited=undefined;counters.current.backend3d=undefined;counters.current.blenderDevice=undefined;counters.current.lastError=undefined;counters.current.renderFailures=undefined;publish();},[props.oblique,props.single,props.vector,props.refreshEpoch,props.aggregate,(props.vector||props.oblique)?zoom:undefined]);
 useEffect(()=>{const m=map.current;if(m){m.jumpTo({center:[props.home.lon,lat(props.home.lat)],zoom:nativeToLibreZoom(props.home.zoom)});appliedHome.current=props.home;}},[props.home]);
 const fitTerrain=(extent:Bounds)=>map.current?.fitBounds(toBounds(extent),{padding:{top:65,bottom:65,left:40,right:40},maxZoom:nativeToLibreZoom(19),duration:250});
 const home=()=>map.current?.easeTo({center:[callbacks.current.home.lon,lat(callbacks.current.home.lat)],zoom:nativeToLibreZoom(callbacks.current.home.zoom),duration:180});
 // Workspace transitions and atlas extent must not snapshot the provisional
 // world camera while initial health delivers the configured project view,
 // or while a new home prop is waiting for its MapLibre jump.
 const configuredCameraReady=()=>callbacks.current.homeReady!==false&&appliedHome.current===callbacks.current.home;
 useImperativeHandle(ref,()=>({extent:()=>map.current&&configuredCameraReady()?boundsOf(map.current):null,currentView:()=>{const m=map.current;if(!m||!configuredCameraReady())return null;const p=m.getCenter().wrap();return {lon:p.lng,lat:p.lat,zoom:nativeZoom(m)};},zoom:()=>map.current?nativeZoom(map.current):callbacks.current.home.zoom,home,select:()=>{if(callbacks.current.aggregate)callbacks.current.onRaster?.();else callbacks.current.onSelecting(true);},fitTerrain}),[]);
 const shiftZoom=(delta:number)=>{const m=map.current;if(m)m.easeTo({zoom:nativeToLibreZoom(Math.max(0,Math.min(22,nativeZoom(m)+delta))),duration:150});};
 const renderFailure=[...(stats.renderFailures?.values()??[])].reverse().find(item=>item.zoom===zoom)?.failure;
 const noLayers=!props.aggregate&&!props.contours&&!(props.terrainPreview&&(props.terrainOpacity??.85)>0)&&!props.layers.some(l=>l.visible&&l.opacity>0&&layerAtZoom(l,zoom));
 return <section className={'map-panel maplibre-panel'+(props.paper?' paper':'')} aria-label={t("Интерактивная карта")}>
  <div id="map" ref={host} className={'map-canvas maplibre-host'+(props.selecting?' selecting':'')} tabIndex={0} aria-label={t("Карта EPSG:3857")}/>
  <div ref={mapStatusRef} className="map-top"><div className="map-chip"><span className="status-dot"/><strong id="zoomLabel">z{zoom}</strong><span title={t("Номинальный масштаб XYZ, пиксель 0,28 мм")}>1:{Math.round(tileScaleDenominator(zoom)).toLocaleString(language==="en"?"en-US":"ru-RU")}</span><span>EPSG:3857</span></div>{viewportMode&&!props.paused&&<div className="map-chip viewport-render-chip" role="status">{t(viewportStatus==='rendering'?'Рендер всего экрана…':viewportStatus==='ready'?'Весь экран · готово':viewportStatus==='error'?'Ошибка кадра':viewportStatus==='cancelled'?'Кадр отменён':'Весь экран')}{viewportStatus==='rendering'?<button className="secondary" type="button" onClick={()=>{viewportCancel.current?.abort();setViewportStatus('cancelled');counters.current.loading=0;publish();}}>{t('Отмена')}</button>:<button className="secondary" type="button" onClick={()=>retryViewport(v=>v+1)}>{t('Повторить')}</button>}</div>}{props.oblique&&!props.paused&&stats.backend3d&&<div className="map-chip" title={t(obliqueBackendLabel(stats.backend3d).message)} aria-label={t(obliqueBackendLabel(stats.backend3d).message)}>{obliqueBackendLabel(stats.backend3d).short}{stats.blenderDevice&&stats.backend3d.startsWith('blender-')&&<> · {stats.blenderDevice==='GRAPHICS-AUTO'?t('драйвер авто'):stats.blenderDevice}</>}</div>}{props.oblique&&stats.gsdGround!==undefined&&<div className="map-chip" title={t(stats.gsdLimited?'Детализация ограничена исходной выборкой или бюджетом':'Фактический наземный шаг сенсора на опорной широте')}>GSD {stats.gsdGround.toFixed(2)} {t('м/пикс.')}{stats.gsdLimited?' ⓘ':''}</div>}{props.oblique&&(stats.terrainFlat||stats.terrainApproximate)&&<div className="map-chip" title={t(stats.terrainFlat?'На этом масштабе нет измеренных граней рельефа; показаны реальные векторные данные без высот.':'Приближённая привязка объектов к грубой модели поверхности, не к измеренной земле.')}>ⓘ {t(stats.terrainFlat?'Плоский обзор':'Приближённый рельеф')}</div>}{props.oblique&&stats.detailReduced&&<div className="map-chip" title={t('Декоративная геометрия упрощена в пределах бюджета; исходные контуры сохранены.')} aria-label={t('Адаптивная детализация')}>ⓘ {t('Адаптивная детализация')}</div>}<div className={"map-tile-indicator tile-chip"+(stats.loading||stats.errors?" active":"")} id="tileStatus" role="status" aria-live="polite"><span className="studio-visually-hidden">{stats.loading?t("Загрузка · ")+stats.loading:props.vector?'MVT · '+stats.mvtLoaded+' · PNG · '+stats.loaded:'PNG · '+stats.loaded+t(" получено")}{stats.errors>0&&<> {t("· ошибок")} {stats.errors}</>}</span>{stats.loading>0&&<LoaderCircle className="spinning" size={16} aria-hidden="true"/>}{stats.errors>0&&<span className="tile-error-icon" role="img" aria-label={t("· ошибок")+" "+stats.errors} title={renderFailure?t(renderFailureMessage(renderFailure)):stats.lastError?translateIssue(t,stats.lastError):t("· ошибок")+" "+stats.errors}><AlertTriangle size={17} aria-hidden="true"/></span>}</div>{!props.oblique&&!props.aggregate&&props.single&&props.shared&&props.metaSpan&&props.metaSpan>1&&<div className="map-chip">{t("Метатайлы")} {props.metaSpan}×{props.metaSpan}</div>}{!props.oblique&&!props.aggregate&&props.contours&&<div className="map-chip">{t("Горизонтали ·")} {props.contours.interval} {t("м")}</div>}{!props.oblique&&!props.aggregate&&props.terrainPreview&&<div className="map-chip" aria-label={t("Наложение рельефа")}><Mountain size={14}/> {t("Отмывка рельефа")}</div>}</div>
  <div className="map-controls">
   {props.oblique&&!props.paused&&<ViewportPngExport frameReady={viewportMode&&viewportStatus==='ready'} onOpen={()=>{const cameraPanel=host.current?.closest('.map-viewport')?.querySelector<HTMLDetailsElement>('.oblique-controls');if(cameraPanel)cameraPanel.open=false;}} snapshot={()=>{const m=map.current;if(!m||!mapReady||!props.oblique||m.isMoving())return null;const b=m.getBounds(),c=m.getCenter(),z=nativeZoom(m),canvas=m.getCanvas(),bounds=boundsOf(m);
    const identity=JSON.stringify([bounds,z,Math.max(1,Math.round(canvas.clientWidth)),Math.max(1,Math.round(canvas.clientHeight)),viewportSettings,props.prefix,props.refreshEpoch,viewportEpoch]);
    return {selection:{z,west:b.getWest(),south:b.getSouth(),east:b.getEast(),north:b.getNorth(),lon:c.lng,lat:c.lat},prefix:props.prefix??'',query:obliqueParams(props.oblique,props.layers.filter(l=>l.visible&&l.opacity>0).map(l=>l.id)).toString(),layers:props.layers,frame:viewportMode&&viewportStatus==='ready'&&viewportImage?.identity===identity?viewportImage.blob:null};}}/>}
   <PlaceSearch onChoose={(place:Place)=>{const m=map.current;if(!m)return;if(place.bbox){const [w,s,e,n]=place.bbox;if(s<n){m.fitBounds([[w,lat(s)],[e,lat(n)]],{padding:45,maxZoom:nativeToLibreZoom(17),duration:260});return;}}m.easeTo({center:[place.lon,lat(place.lat)],zoom:nativeToLibreZoom(16),duration:260});}}/>
   <StudioToolbarGroup className="tool-stack" label={t("Приблизить")} vertical><button data-tool-help="zoom-in" title={t("Приблизить")} aria-label={t("Приблизить")} onClick={()=>shiftZoom(1)}><Plus/></button><button data-tool-help="zoom-out" title={t("Отдалить")} aria-label={t("Отдалить")} onClick={()=>shiftZoom(-1)}><Minus/></button></StudioToolbarGroup>
   <StudioToolbarGroup className="tool-stack" label={t("Выбрать область")} vertical><button data-tool-help="home" title={t("Исходный вид")} aria-label={t("Исходный вид")} onClick={home}><Home/></button><button data-tool-help="region" title={t("Выбрать прямоугольник")} id="regionTool" aria-label={t("Выбрать область")} aria-pressed={props.selecting} onClick={()=>props.aggregate?props.onRaster?.():props.onSelecting(!props.selecting)}><SquareDashed/></button></StudioToolbarGroup>
  </div>
  {props.selecting&&<div className="map-instruction"><LocateFixed size={16}/> {t("Протяните прямоугольник на карте")} <button onClick={()=>props.onSelecting(false)}>{t("Отмена")}</button></div>}
  {props.vector&&stats.lastError&&!renderFailure&&!vectorPlan?.reason&&<div className="map-tile-error" role="alert">MVT: {translateIssue(t,stats.lastError)}{t(". Замена вектора на PNG не выполнялась.")}</div>}
  {props.vector&&vectorPlan?.reason&&!props.selecting&&<div className="map-empty" role="alert"><Layers3 size={27}/><strong>{t("Векторный режим недоступен")}</strong><span>{vectorPlan.reason}</span></div>}
  {renderFailure&&<RenderHttpNotice failure={renderFailure} layers={props.layers} composite={props.single} busy={stats.loading>0} onRetry={props.onRetryRender} onSelect={props.onSelectErrorLayer}/>}
  {!props.aggregate&&props.single&&props.shared&&stats.lastError&&!renderFailure&&<div className="map-tile-error" role="alert">{t("Единый тайл:")} {translateIssue(t,stats.lastError)}{t(". Раздельные запросы не выполняются.")}</div>}
  {!props.aggregate&&props.single&&props.singleReason&&!noLayers&&!props.selecting&&<div className="map-empty" role="alert"><Layers3 size={27}/><strong>{t("Единая карта недоступна")}</strong><span>{props.singleReason} {t("Раздельные запросы не выполняются.")}</span></div>}
  {noLayers&&!props.selecting&&!vectorPlan?.reason&&<div className="map-empty"><Layers3 size={27}/><strong>{props.loading?t("Загрузка каталога"):props.error?t("Каталог недоступен"):t("На этом масштабе нет видимых слоёв")}</strong><span>{(props.error?t(props.error):"")||t("Включите слои или измените масштаб.")}</span></div>}
  {props.aggregate&&props.aggregateStyle&&<div className="maplibre-state" role={vectorStatus==='error'?'alert':'status'} data-vector-state={vectorStatus}>{vectorStatus==='error'?<><strong>{t("Не удалось отрисовать PBF.")}</strong><small>{t(vectorDetail)}</small><button className="secondary" onClick={props.onRaster}>{t("Вернуться к серверному PNG")}</button></>:vectorStatus==='ready'?'MapLibre GL · PBF':t("Загружаем PBF…")}</div>}
  {initializationError&&<div className="map-empty" role="alert"><strong>MapLibre GL</strong><span>WebGL 2</span></div>}
  {props.attribution&&<MapAttribution attribution={props.attribution}/>}
  <div className="map-coords" id="coords">{Math.abs(coords[1]).toFixed(5)}° {coords[1]<0?t("ю.ш."):t("с.ш.")} · {Math.abs(coords[0]).toFixed(5)}° {coords[0]<0?t("з.д."):t("в.д.")}</div>
 </section>;
});
