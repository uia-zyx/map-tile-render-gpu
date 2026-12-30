import {useTranslation,translateIssue} from "../../i18n";
import {PlaceSearch,type Place} from "./PlaceSearch";
import {useEffect,useRef,useState,forwardRef,useImperativeHandle} from 'react';
import OLMap from 'ol/Map';
import View from 'ol/View';
import XYZ from 'ol/source/XYZ';
import ImageStatic from 'ol/source/ImageStatic';
import ImageLayer from 'ol/layer/Image';
import ImageTile from 'ol/ImageTile';
import TileState from 'ol/TileState';
import TileLayer from 'ol/layer/Tile';
import VectorLayer from 'ol/layer/Vector';
import VectorSource from 'ol/source/Vector';
import Feature from 'ol/Feature';
import GeoJSON from 'ol/format/GeoJSON';
import Polygon,{fromExtent} from 'ol/geom/Polygon';
import LineString from 'ol/geom/LineString';
import {Fill,Stroke,Text,Circle as CircleStyle,Style as OlStyle} from 'ol/style';
import {fromLonLat,toLonLat} from 'ol/proj';
import {DragBox,DragPan,defaults as interactions} from 'ol/interaction';
import Draw,{type GeometryFunction} from 'ol/interaction/Draw';
import {always,never} from 'ol/events/condition';
import {defaults as controls,ScaleLine} from 'ol/control';
import {unByKey} from 'ol/Observable';
import {Plus,Minus,Home,SquareDashed,LocateFixed,Layers3,Mountain,LoaderCircle,AlertTriangle} from 'lucide-react';
import type {Bounds,HomeView,Layer,Renderer,DrawingGeometry} from '../../domain/types';
import {clampBounds,HALF,tileUrl,layerAtZoom,tileScaleDenominator} from '../../domain';
import {compositeBody,compositeTileUrl,compositeIsDraft,type SharedComposite} from '../../domain/render/sharedComposite';
import {DirectionalPrefetch,tileTemplateUrl,type PrefetchView} from '../../domain/render/directionalPrefetch';
import {browserMetatileLoader,metatileUrl,type MetaSpan} from '../../domain/render/metatileDomain';
import type {TerrainPreview,ContourPreview} from '../../domain/map/terrainPreviewDomain';
import {vectorPreviewPlan,vectorZoomWindow} from '../../domain/render/vectorPreviewDomain';
import {createMvtPreviewLayer} from '../../domain/render/mvtPreviewLayer';
import {parseDiagnosticReport,receiptId,type DiagnosticReport} from '../../domain/render/renderDiagnosticsDomain';
import {fetchSharedTile} from '../../domain/render/sharedTileFetch';
import {RenderHttpError,renderHttpError,renderFailureMessage,type RenderFailure} from '../../domain/render/renderHttpError';
import {RenderHttpNotice} from './RenderHttpNotice';
import {buildProjectedShape,shapePointCount,shapeTools,type DrawingTool} from '../../domain/map/drawingShapes';
type TileStats={loading:number;loaded:number;mvtLoaded:number;errors:number;lastError?:string;renderFailures?:ReadonlyMap<string,{failure:RenderFailure;zoom:number}>};
export type MapApi={extent:()=>Bounds|null;currentView:()=>HomeView|null;zoom:()=>number;home:()=>void;select:()=>void;fitTerrain:(extent:Bounds)=>void};
type Props={onSelectErrorLayer?:(id:string)=>void;onRetryRender?:()=>void;drawing?:DrawingGeometry;drawTool?:DrawingTool;onDrawInvalid?:()=>void;onDraw?:(geometry:unknown)=>void;onDrawCancel?:()=>void;metaSpan?:MetaSpan;recoverSources?:boolean;operatorPreviewBinding?:string;diagnosticFreshEpoch?:number|null;diagnosticGeneration?:string;onTileDiagnostic?:(key:string,report:DiagnosticReport|null|undefined,z:number,generation:string)=>void;inspect?:boolean;onInspect?:(coordinate:number[],resolution:number)=>void;inspectedFeature?:unknown;inspectFit?:boolean;vector?:boolean;vectorEnabled?:boolean;single:boolean;singleReason?:string;contours?:ContourPreview|null;terrainPreview?:TerrainPreview|null;terrainOpacity?:number;shared?:SharedComposite|null;prefix?:string;attribution?:string|null;layers:Layer[];renderer:Renderer;paper:boolean;home:HomeView;bounds:Bounds|null;selecting:boolean;onSelect:(b:Bounds)=>void;onSelecting:(b:boolean)=>void;onZoom:(z:number)=>void;refreshEpoch:number;loading:boolean;error?:string};
export const MapCanvas=forwardRef<MapApi,Props>(function MapCanvas(props,ref){
 const {t,language,setLanguage}=useTranslation();
 const host=useRef<HTMLDivElement>(null),map=useRef<OLMap|null>(null),box=useRef<DragBox|null>(null),region=useRef<VectorSource|null>(null);
 const highlight=useRef<VectorSource|null>(null);
 const reliefLayer=useRef<ImageLayer<ImageStatic>|null>(null);
 const sources=useRef(new Map<string,{layer:TileLayer<XYZ>;url:string;epoch:number;refresh:()=>void;off:()=>void;pause?:()=>void}>());
 const vectorSources=useRef(new Map<string,ReturnType<typeof createMvtPreviewLayer>&{identity:string}>());
 const counters=useRef<TileStats>({loading:0,loaded:0,mvtLoaded:0,errors:0}),raf=useRef(0),[stats,setStats]=useState(counters.current),[zoom,setZoom]=useState(props.home.zoom),[coords,setCoords]=useState([props.home.lon,props.home.lat]);
 const callbacks=useRef(props),sourceSerial=useRef(0);callbacks.current=props;
 const vectorPlan=props.vector?vectorPreviewPlan(props.layers,props.vectorEnabled===true,zoom):null;
 const publish=()=>{if(!raf.current)raf.current=requestAnimationFrame(()=>{raf.current=0;setStats({...counters.current});});};
 useEffect(()=>{
  if(!host.current)return;
  const source=new VectorSource(),overlay=new VectorLayer({source,style:new OlStyle({fill:new Fill({color:'rgba(30,112,231,.12)'}),stroke:new Stroke({color:'#2563eb',width:2,lineDash:[7,4]})}),zIndex:10000});
  region.current=source;
  const hs=new VectorSource(),hi=new VectorLayer({source:hs,zIndex:10001,style:new OlStyle({fill:new Fill({color:"rgba(249,115,22,.20)"}),stroke:new Stroke({color:"#f97316",width:3}),image:new CircleStyle({radius:8,fill:new Fill({color:"rgba(249,115,22,.35)"}),stroke:new Stroke({color:"#f97316",width:3})})})});highlight.current=hs;
  const view=new View({center:fromLonLat([callbacks.current.home.lon,callbacks.current.home.lat]),zoom:callbacks.current.home.zoom,minZoom:0,maxZoom:22,constrainResolution:true,multiWorld:false,extent:[-HALF,-HALF,HALF,HALF],showFullExtent:true});
  const m=new OLMap({target:host.current,layers:[overlay,hi],view,maxTilesLoading:6,controls:controls({zoom:false,rotate:false,attribution:false}).extend([new ScaleLine({units:'metric'})]),interactions:interactions({altShiftDragRotate:false,pinchRotate:false})});
  map.current=m;
  const drag=new DragBox({condition:always,className:'ol-region-box'});drag.setActive(false);m.addInteraction(drag);box.current=drag;
  const extentKey=drag.on('boxend',()=>{const b=clampBounds(drag.getGeometry().getExtent());if(b)callbacks.current.onSelect(b);callbacks.current.onSelecting(false);});
  const inspectKey=m.on("singleclick",ev=>{const p=callbacks.current;const res=view.getResolution();if(p.inspect&&!p.selecting&&!p.drawing&&res)p.onInspect?.(ev.coordinate,res);});
  const pointerKey=m.on('pointermove',ev=>{setCoords(toLonLat(ev.coordinate));});
  const motionKey=m.on('moveend',()=>{const z=Math.round(view.getZoom()??2);setZoom(z);callbacks.current.onZoom(z);setCoords(toLonLat(view.getCenter()??[0,0]));});
  const resize=new ResizeObserver(()=>m.updateSize());resize.observe(host.current);
  return()=>{resize.disconnect();unByKey([extentKey,pointerKey,motionKey,inspectKey]);for(const l of sources.current.values()){m.removeLayer(l.layer);l.off();}sources.current.clear();for(const l of vectorSources.current.values()){m.removeLayer(l.layer);l.off();}vectorSources.current.clear();m.setTarget(undefined);m.dispose();map.current=null;cancelAnimationFrame(raf.current);};
 },[]);
 useEffect(()=>{
  const m=map.current;if(!m||!props.drawing)return;
  const tool=props.drawTool??'free';
  if(tool!=='free'&&!shapeTools(props.drawing).includes(tool)){callbacks.current.onDrawInvalid?.();return;}
  let validShape=tool==='free';
  const geometryFunction:GeometryFunction|undefined=tool==='free'?undefined:(coordinates,geometry)=>{
    // Draw LineString mode supplies fixed controls plus the current hover
    // vertex; finishDrawing removes its duplicate terminal preview vertex.
    const controls=coordinates as number[][];
    const shape=buildProjectedShape(tool,controls);validShape=!!shape;
    const a=controls[0]??[0,0];
    if(tool==='arc'){const line=geometry instanceof LineString?geometry:new LineString([]);line.setCoordinates(shape?.type==='LineString'?shape.coordinates:[a,a]);return line;}
    const polygon=geometry instanceof Polygon?geometry:new Polygon([]);polygon.setCoordinates(shape?.type==='Polygon'?shape.coordinates:[[a,a,a,a]]);return polygon;
  };
  const type=tool==='free'?({point:'Point',line:'LineString',polygon:'Polygon'} as const)[props.drawing]:'LineString';
  const draw=new Draw({type,stopClick:true,...(tool==='free'?{}:{geometryFunction,minPoints:shapePointCount(tool),maxPoints:shapePointCount(tool),freehandCondition:never,snapTolerance:1})});
  m.addInteraction(draw);
  const key=draw.on('drawend',e=>{const geometry=e.feature.getGeometry();if(!geometry||!validShape){callbacks.current.onDrawInvalid?.();return;}callbacks.current.onDraw?.(new GeoJSON().writeGeometryObject(geometry,{featureProjection:'EPSG:3857',dataProjection:'EPSG:4326'}));});
  const keyboard=(e:KeyboardEvent)=>{if((e.target as HTMLElement|null)?.closest('input,textarea,select,[contenteditable=true]'))return;if(e.key==='Escape'){e.preventDefault();draw.abortDrawing();callbacks.current.onDrawCancel?.();}else if(e.key==='Backspace'){e.preventDefault();draw.removeLastPoint();}};
  window.addEventListener('keydown',keyboard);
  return()=>{window.removeEventListener('keydown',keyboard);unByKey(key);draw.abortDrawing();m.removeInteraction(draw);};
 },[props.drawing,props.drawTool]);
 useEffect(()=>{const src=highlight.current;src?.clear();if(src&&props.inspectedFeature){try{src.addFeatures(new GeoJSON().readFeatures(props.inspectedFeature,{dataProjection:'EPSG:4326',featureProjection:'EPSG:3857'}));const extent=src.getExtent();if(props.inspectFit&&extent&&src.getFeatures().length&&map.current)map.current.getView().fit(extent,{maxZoom:Math.max(14,map.current.getView().getZoom()??14),padding:[60,60,60,60],duration:180});}catch{/* Unavailable geometry stays unhighlighted. */}}},[props.inspectedFeature,props.inspectFit]);
 useEffect(()=>{if(host.current)host.current.style.cursor=props.inspect||props.drawing?'crosshair':'';},[props.inspect,props.drawing]);
 useEffect(()=>{
  const m=map.current;if(!m)return;
  const metaSpan=props.single?props.metaSpan??1:1;
  const configured:({id:string;url:string;visible:boolean;opacity:number;min_zoom:number;max_zoom:number;body?:string})[]=props.single
   ?(props.shared?[{id:'@shared',url:metaSpan!==1?metatileUrl(props.shared,metaSpan,props.prefix):compositeTileUrl(props.shared,props.renderer,props.prefix,false,props.recoverSources,props.operatorPreviewBinding),body:metaSpan!==1?undefined:compositeBody(props.shared,props.renderer,props.recoverSources),visible:true,opacity:1,min_zoom:0,max_zoom:22}]:[])
   :(vectorPlan?(vectorPlan.reason?[]:vectorPlan.rasters):props.layers).map(l=>({...l,url:tileUrl(l,props.renderer,false,props.prefix)}));
  const desired=new Set(configured.map(l=>l.id));
  for(const [id,value] of sources.current){if(!desired.has(id)){m.removeLayer(value.layer);value.off();sources.current.delete(id);}}
  configured.forEach((l,index)=>{
   const url=l.url, exact=props.vector||metaSpan!==1?vectorZoomWindow(zoom):null, diagnosticGeneration=l.id==='@shared'&&props.recoverSources?props.diagnosticGeneration??'':'', identity=url+'\n'+(l.body??'')+(exact?'\nexact-png:'+exact.z+':'+props.refreshEpoch:'')+(diagnosticGeneration?'\ndiagnostic:'+diagnosticGeneration:'');
   let entry=sources.current.get(l.id);
   if(!entry||entry.url!==identity){
    if(entry){m.removeLayer(entry.layer);entry.off();}
    if(l.id==='@shared'){counters.current.lastError=undefined;counters.current.renderFailures=undefined;counters.current.errors=0;publish();}
    const pending=new Map<object,AbortController>(),urls=new Map<string,()=>void>(),inFlight=new Set<object>();
    let disposed=false;
    // Fatal errors belong to a source generation and exact tile. Replaced or
    // recovered tiles must not keep warnings from older requests or scales.
    const errorPrefix=String(++sourceSerial.current)+':';
    const forgetError=(key?:string)=>{const previous=counters.current.renderFailures;if(!previous?.size)return;const next=new Map(previous);if(key!==undefined)next.delete(key);else for(const id of next.keys())if(id.startsWith(errorPrefix))next.delete(id);if(next.size!==previous.size){counters.current.renderFailures=next;publish();}};
    const noteError=(key:string,failure:RenderFailure,z:number)=>{const next=new Map(counters.current.renderFailures);next.delete(key);next.set(key,{failure,zoom:z});while(next.size>128)next.delete(next.keys().next().value!);counters.current.renderFailures=next;publish();};
    const retire=(tile:ImageTile)=>{if(inFlight.delete(tile)){counters.current.loading=Math.max(0,counters.current.loading-1);publish();}if(tile.getState()===TileState.LOADING)tile.setState(TileState.EMPTY);};
    const lanes:Promise<void>[]=[Promise.resolve(),Promise.resolve()];let nextLane=0;
    const groupLoader=metaSpan!==1&&l.id==='@shared'?browserMetatileLoader(url,metaSpan,props.layers):null;
    const viewport=():PrefetchView|null=>{
     const v=m.getView(),center=v.getCenter(),size=m.getSize();if(!center||!size||!size[0]||!size[1])return null;
     return {z:Math.round(v.getZoom()??0),center:[...center],extent:v.calculateExtent(size)};
    };
    const eligible=l.id==='@shared'&&!groupLoader&&!props.vector&&!props.operatorPreviewBinding&&!compositeIsDraft(props.shared);
    const prefetch=eligible?new DirectionalPrefetch({
      ready:()=>{const p=callbacks.current;return !disposed&&inFlight.size===0&&counters.current.loading===0&&!p.loading&&!p.selecting&&!p.drawing&&!p.inspect&&p.diagnosticFreshEpoch!==p.refreshEpoch&&document.visibilityState==='visible'&&!m.getView().getAnimating()&&!m.getView().getInteracting()&&!(navigator as Navigator&{connection?:{saveData?:boolean}}).connection?.saveData;},
      request:async(coord,signal)=>{
       // Identical URL/body to the visible saved tile, only a server
       // best-effort admission hint; no fresh/draft request or retry.
       const headers:Record<string,string>={'X-Map-Prefetch':'1'};
       if(l.body)headers['Content-Type']='application/json';
       const response=await fetch(tileTemplateUrl(url,coord),{signal,headers,cache:'no-store',...(l.body?{method:'POST',body:l.body}:{})});
       const ok=response.ok&&response.headers.get('content-type')?.includes('image/png')&&response.headers.get('x-map-partial')!=='true';
       // Server already completed PNG; discard bytes instead of caching an
       // unverified copy in the browser or creating an OpenLayers tile.
       try{await response.body?.cancel();}catch{/* disconnected */}
       return !!ok;
      },
    },l.min_zoom,l.max_zoom):null;
    prefetch?.reset(viewport());
    const motionKeys=prefetch?[m.on('movestart',()=>prefetch.pause()),m.on('moveend',()=>{const v=viewport();if(v)prefetch.moved(v);})]:[];
    const hidden=()=>{if(document.visibilityState!=='visible')prefetch?.pause();};
    if(prefetch)document.addEventListener('visibilitychange',hidden);
    const source=new XYZ({url,minZoom:exact?.z??l.min_zoom,maxZoom:exact?.z??l.max_zoom,wrapX:false,transition:exact?0:120,crossOrigin:'anonymous',tileSize:256,tileLoadFunction:(tile,src)=>{
      if(disposed){retire(tile as ImageTile);return;}
      pending.get(tile)?.abort();const ctrl=new AbortController();pending.set(tile,ctrl);
      const errorKey=errorPrefix+src;
      const current=()=>!disposed&&!ctrl.signal.aborted&&pending.get(tile)===ctrl&&tile.getState()===TileState.LOADING;
      const run=async()=>{
       try{
        if(!current())return;
        let blob:Blob;
        if(groupLoader){const [z,x,y]=tile.getTileCoord();blob=await groupLoader.tile(z,x,y,ctrl.signal);}
        else{
        const p=callbacks.current,recover=l.id==='@shared'&&p.recoverSources===true;
        const body=l.body&&recover&&!p.operatorPreviewBinding&&p.diagnosticFreshEpoch===p.refreshEpoch?JSON.stringify({...JSON.parse(l.body),fresh:true}):l.body;
        const options:RequestInit={signal:ctrl.signal,...(body?{method:'POST',headers:{'Content-Type':'application/json'},body}: {})};
        const response=l.id==='@shared'?await fetchSharedTile(()=>fetch(src,options),ctrl.signal,current):await fetch(src,options);
        if(!response||!current())return;
        if(!response.ok||!response.headers.get('content-type')?.includes('image/png')){throw await renderHttpError(response,p.layers,l.id==='@shared'?undefined:l.id);}
        if(response.headers.get('x-map-partial')==='true')prefetch?.failVisible();
        blob=await response.blob();
        if(recover&&current()){
         const coord=tile.getTileCoord(),partial=response.headers.get('x-map-partial')==='true';
         if(!partial){callbacks.current.onTileDiagnostic?.(src,null,coord[0],diagnosticGeneration);}
         else{
          // A receipt is metadata, not a second render. A failed/expired
          // diagnostic must still display the valid partial PNG as partial.
          let report:DiagnosticReport|undefined;const id=receiptId(response.headers.get('x-map-diagnostic'));
          if(id){const detailCtrl=new AbortController(),cancel=()=>detailCtrl.abort();ctrl.signal.addEventListener('abort',cancel,{once:true});const timer=setTimeout(cancel,3000);
           try{const detail=await fetch((p.prefix??'')+(p.operatorPreviewBinding?'/tegola/preview/diagnostics/'+id+'?binding='+encodeURIComponent(p.operatorPreviewBinding):'/diagnostics/'+id),{signal:detailCtrl.signal,cache:'no-store'});if(detail.ok){const parsed=parseDiagnosticReport(await detail.json(),p.layers.map(l=>l.id));if(parsed&&parsed.tile.z===coord[0]&&parsed.tile.x===coord[1]&&parsed.tile.y===coord[2])report=parsed;}}catch{/* keep unmistakable partial warning even without metadata */}finally{clearTimeout(timer);ctrl.signal.removeEventListener('abort',cancel);}
          }
          if(current())callbacks.current.onTileDiagnostic?.(src,report,coord[0],diagnosticGeneration);
         }
        }
        }
        // OpenLayers may evict/dispose an ImageTile while response/blob is
        // pending. Its image is then null; do not attach listeners to the
        // retired object or report this cancellation as a server failure.
        if(!current())return;
        forgetError(errorKey);
        const image=(tile as ImageTile).getImage() as HTMLImageElement|null;
        if(!image){retire(tile as ImageTile);return;}
        const obj=URL.createObjectURL(blob);
        const onRetire=()=>{if(tile.getState()===TileState.EMPTY)revoke();};
        const revoke=()=>{if(!urls.delete(obj))return;tile.removeEventListener('change',onRetire);image.removeEventListener('load',revoke);image.removeEventListener('error',revoke);URL.revokeObjectURL(obj);};
        urls.set(obj,revoke);
        try{tile.addEventListener('change',onRetire);image.addEventListener('load',revoke,{once:true});image.addEventListener('error',revoke,{once:true});image.src=obj;}catch(error){revoke();throw error;}
       }catch(error){if(current()){if(error instanceof RenderHttpError){noteError(errorKey,error.detail,tile.getTileCoord()[0]);}else if(l.id==='@shared'){counters.current.lastError='Тайл недоступен';publish();}tile.setState(TileState.ERROR);}}
       finally{if(pending.get(tile)===ctrl){pending.delete(tile);if(tile.getState()===TileState.EMPTY)retire(tile as ImageTile);}}
      };
      if(l.id==='@shared'&&!groupLoader){const lane=(nextLane++)%lanes.length;lanes[lane]=lanes[lane].then(run,run);}
      else void run();
    }});
    const settle=(tile:object,error:boolean)=>{if(!inFlight.delete(tile))return;counters.current.loading=Math.max(0,counters.current.loading-1);if(error)counters.current.errors++;else counters.current.loaded++;publish();const [z,x,y]=(tile as ImageTile).getTileCoord();prefetch?.visibleDone([z,x,y],!error);};
    const keys=[source.on('tileloadstart',e=>{if(inFlight.has(e.tile))return;inFlight.add(e.tile);counters.current.loading++;prefetch?.visibleStarted();publish();}),source.on('tileloadend',e=>settle(e.tile,false)),source.on('tileloaderror',e=>settle(e.tile,true))];
    const cancel=()=>{
      forgetError();
      // A discarded source owns queued/active ImageTiles. Aborting fetch alone
      // leaves their OpenLayers state LOADING and occupies TileQueue slots.
      // Retire canceled loads as EMPTY (dispose unlistens image then releases),
      // after clearing accounting so cancellation is never a tile error/retry.
      const retired=new Set([...pending.keys(),...inFlight]);
      for(const ctrl of pending.values())ctrl.abort();pending.clear();groupLoader?.clear();
      counters.current.loading=Math.max(0,counters.current.loading-inFlight.size);inFlight.clear();
      for(const item of retired){const tile=item as ImageTile;if(tile.getState()===TileState.LOADING)tile.dispose();}
      for(const revoke of urls.values())revoke();urls.clear();publish();
    };
    const tile=new TileLayer({source,visible:l.visible,opacity:l.opacity,minZoom:exact?.minZoom??l.min_zoom-.01,maxZoom:exact?.maxZoom??l.max_zoom+.01,preload:0,cacheSize:exact?32:128});
    entry={layer:tile,url:identity,epoch:props.refreshEpoch,pause:()=>prefetch?.pause(),refresh:()=>{prefetch?.reset(viewport());cancel();source.refresh();},off:()=>{disposed=true;prefetch?.dispose();unByKey(motionKeys);if(prefetch)document.removeEventListener('visibilitychange',hidden);unByKey(keys);cancel();tile.dispose();source.dispose();}};sources.current.set(l.id,entry);m.addLayer(tile);
   }
   entry.layer.setVisible(l.visible&&(l.id==="@shared"||layerAtZoom(l,zoom)));entry.layer.setOpacity(l.opacity);entry.layer.setZIndex(vectorPlan?props.layers.findIndex(x=>x.id===l.id):index);
  });
 },[props.layers,props.renderer,props.prefix,props.shared,props.single,props.vector,props.vectorEnabled,props.metaSpan,props.refreshEpoch,zoom,props.recoverSources,props.diagnosticGeneration,props.operatorPreviewBinding]);
 useEffect(()=>{
  const m=map.current;if(!m)return;
  // Every vector mode generation gets a fresh exact-zoom source. No interim
  // parent/child tiles and no fallback to PNG on a failed vector request.
  const selected=vectorPlan&&!vectorPlan.reason?vectorPlan.vectors:[];
  const desired=new Set(selected.map(l=>l.id));
  for(const [id,entry] of vectorSources.current)if(!desired.has(id)){m.removeLayer(entry.layer);entry.off();vectorSources.current.delete(id);}
  selected.forEach(l=>{
   const identity=JSON.stringify([props.prefix,zoom,props.refreshEpoch,l.style]);
   let entry=vectorSources.current.get(l.id);
   if(!entry||entry.identity!==identity){
    if(entry){m.removeLayer(entry.layer);entry.off();}
    const created=createMvtPreviewLayer(l,zoom,props.prefix??'',{
     start:()=>{counters.current.loading++;publish();},
     settle:error=>{counters.current.loading=Math.max(0,counters.current.loading-1);if(error){counters.current.errors++;counters.current.lastError=error;}else counters.current.mvtLoaded++;publish();},
     retire:n=>{counters.current.loading=Math.max(0,counters.current.loading-n);publish();},
    });
    entry={...created,identity};vectorSources.current.set(l.id,entry);m.addLayer(entry.layer);
   }
   entry.layer.setOpacity(l.opacity);entry.layer.setZIndex(props.layers.findIndex(x=>x.id===l.id));
  });
 },[props.layers,props.prefix,props.vector,props.vectorEnabled,props.refreshEpoch,zoom]);
 useEffect(()=>{if(props.selecting||props.drawing||props.inspect||props.loading)for(const e of sources.current.values())e.pause?.();},[props.selecting,props.drawing,props.inspect,props.loading]);
 useEffect(()=>{counters.current.loaded=0;counters.current.mvtLoaded=0;counters.current.errors=0;counters.current.lastError=undefined;counters.current.renderFailures=undefined;publish();},[props.single,props.vector,props.refreshEpoch,props.vector?zoom:undefined]);
 useEffect(()=>{
  const m=map.current,preview=props.terrainPreview;if(!m||!preview||vectorPlan?.reason)return;
  const url=URL.createObjectURL(preview.blob);
  const source=new ImageStatic({url,imageExtent:preview.extent,projection:'EPSG:3857'});
  const layer=new ImageLayer({source,zIndex:9000,opacity:callbacks.current.terrainOpacity??.85});
  reliefLayer.current=layer;m.addLayer(layer);
  return()=>{m.removeLayer(layer);layer.dispose();source.dispose();URL.revokeObjectURL(url);if(reliefLayer.current===layer)reliefLayer.current=null;};
 },[props.terrainPreview,vectorPlan?.reason]);
 useEffect(()=>{
  const m=map.current,contours=props.contours;if(!m||!contours||vectorPlan?.reason)return;
  const source=new VectorSource({features:new GeoJSON().readFeatures(contours.geojson,{dataProjection:'EPSG:4326',featureProjection:'EPSG:3857'})});
  const thin=new OlStyle({stroke:new Stroke({color:'rgba(133,86,52,.7)',width:1})});
  const major=new Map<string,OlStyle>();
  const layer=new VectorLayer({source,zIndex:9001,declutter:true,style:(feature)=>{
   if(!feature.get('index'))return thin;
   const elevation=String(feature.get('ELEV'));
   if(!major.has(elevation))major.set(elevation,new OlStyle({stroke:new Stroke({color:'#875332',width:1.75}),text:new Text({text:elevation,placement:'line',repeat:220,font:'11px sans-serif',fill:new Fill({color:'#875332'}),stroke:new Stroke({color:'#fff8e9',width:3})})}));
   return major.get(elevation)!;
  }});
  m.addLayer(layer);return()=>{m.removeLayer(layer);layer.dispose();source.dispose();};
 },[props.contours,vectorPlan?.reason]);
 useEffect(()=>{reliefLayer.current?.setOpacity(props.terrainOpacity??.85);},[props.terrainOpacity]);
 useEffect(()=>{for(const entry of sources.current.values())if(entry.epoch!==props.refreshEpoch){entry.epoch=props.refreshEpoch;entry.refresh();}},[props.refreshEpoch]);
 useEffect(()=>{const v=map.current?.getView();if(!v)return;v.setCenter(fromLonLat([props.home.lon,props.home.lat]));v.setZoom(props.home.zoom);},[props.home]);
 useEffect(()=>{const s=region.current;if(!s)return;s.clear();if(props.bounds)s.addFeature(new Feature(fromExtent(props.bounds)));},[props.bounds]);
 useEffect(()=>{box.current?.setActive(props.selecting);map.current?.getInteractions().forEach(i=>{if(i instanceof DragPan)i.setActive(!props.selecting);});},[props.selecting]);
 const home=()=>{const v=map.current?.getView();if(v)v.animate({center:fromLonLat([props.home.lon,props.home.lat]),zoom:props.home.zoom,duration:180});};
 useImperativeHandle(ref,()=>({extent:()=>{const m=map.current;return m?clampBounds(m.getView().calculateExtent(m.getSize())):null;},currentView:()=>{const v=map.current?.getView(),center=v?.getCenter();if(!v||!center)return null;const [lon,lat]=toLonLat(center);return {lon,lat,zoom:Math.round(v.getZoom()??zoom)};},zoom:()=>Math.round(map.current?.getView().getZoom()??zoom),home,select:()=>callbacks.current.onSelecting(true),fitTerrain:extent=>map.current?.getView().fit(extent,{size:map.current.getSize(),padding:[65,40,65,40],maxZoom:19,duration:250})}));
 const shiftZoom=(delta:number)=>{const v=map.current?.getView();if(v)v.animate({zoom:Math.min(22,Math.max(0,(v.getZoom()??zoom)+delta)),duration:150});};
 const renderFailure=[...(stats.renderFailures?.values()??[])].reverse().find(item=>item.zoom===zoom)?.failure;
 const noLayers=!props.contours&&!(props.terrainPreview&&(props.terrainOpacity??.85)>0)&&!props.layers.some(l=>l.visible&&l.opacity>0&&layerAtZoom(l,zoom));
 return <section className={'map-panel'+(props.paper?' paper':'')} aria-label={t("Интерактивная карта")}>
  <div id="map" ref={host} className={'map-canvas'+(props.selecting?' selecting':'')} tabIndex={0} aria-label={t("Карта EPSG:3857")}/>
  <div className="map-top"><div className="map-chip"><span className="status-dot"/><strong id="zoomLabel">z{zoom}</strong><span title={t("Номинальный масштаб XYZ, пиксель 0,28 мм")}>1:{Math.round(tileScaleDenominator(zoom)).toLocaleString(language==="en"?"en-US":"ru-RU")}</span><span>EPSG:3857</span></div><div className={"map-tile-indicator tile-chip"+(stats.loading||stats.errors?" active":"")} id="tileStatus" role="status" aria-live="polite"><span className="studio-visually-hidden">{stats.loading?t("Загрузка · ")+stats.loading:props.vector?'MVT · '+stats.mvtLoaded+' · PNG · '+stats.loaded:'PNG · '+stats.loaded+t(" получено")}{stats.errors>0&&<> {t("· ошибок")} {stats.errors}</>}</span>{stats.loading>0&&<LoaderCircle className="spinning" size={16} aria-hidden="true"/>}{stats.errors>0&&<span className="tile-error-icon" role="img" aria-label={t("· ошибок")+" "+stats.errors} title={renderFailure?t(renderFailureMessage(renderFailure)):stats.lastError?translateIssue(t,stats.lastError):t("· ошибок")+" "+stats.errors}><AlertTriangle size={17} aria-hidden="true"/></span>}</div>{props.single&&props.shared&&props.metaSpan&&props.metaSpan>1&&<div className="map-chip">{t("Метатайлы")} {props.metaSpan}×{props.metaSpan}</div>}{props.contours&&<div className="map-chip">{t("Горизонтали ·")} {props.contours.interval} {t("м")}</div>}{props.terrainPreview&&<div className="map-chip" aria-label={t("Наложение рельефа")}><Mountain size={14}/> {t("Отмывка рельефа")}</div>}</div>
  <div className="map-controls">
   <PlaceSearch onChoose={(place:Place)=>{const m=map.current,v=m?.getView();if(!m||!v)return;const lat=(n:number)=>Math.max(-85.05112878,Math.min(85.05112878,n));if(place.bbox){const [w,s,e,n]=place.bbox,sw=fromLonLat([w,lat(s)]),ne=fromLonLat([e,lat(n)]);if(sw[1]<ne[1]){v.fit([sw[0],sw[1],ne[0],ne[1]],{size:m.getSize(),padding:[45,45,45,45],maxZoom:17,duration:260});return}}v.animate({center:fromLonLat([place.lon,lat(place.lat)]),zoom:16,duration:260});}}/>
   <div className="tool-stack"><button title={t("Приблизить")} aria-label={t("Приблизить")} onClick={()=>shiftZoom(1)}><Plus/></button><button title={t("Отдалить")} aria-label={t("Отдалить")} onClick={()=>shiftZoom(-1)}><Minus/></button></div>
   <div className="tool-stack"><button title={t("Исходный вид")} aria-label={t("Исходный вид")} onClick={home}><Home/></button><button title={t("Выбрать прямоугольник")} id="regionTool" aria-label={t("Выбрать область")} aria-pressed={props.selecting} onClick={()=>props.onSelecting(!props.selecting)}><SquareDashed/></button></div>
  </div>
  {props.selecting&&<div className="map-instruction"><LocateFixed size={16}/> {t("Протяните прямоугольник на карте")} <button onClick={()=>props.onSelecting(false)}>{t("Отмена")}</button></div>}
  {props.vector&&stats.lastError&&!renderFailure&&!vectorPlan?.reason&&<div className="map-tile-error" role="alert">MVT: {translateIssue(t,stats.lastError)}{t(". Замена вектора на PNG не выполнялась.")}</div>}
  {props.vector&&vectorPlan?.reason&&!props.selecting&&<div className="map-empty" role="alert"><Layers3 size={27}/><strong>{t("Векторный режим недоступен")}</strong><span>{vectorPlan.reason}</span></div>}
  {renderFailure&&<RenderHttpNotice failure={renderFailure} layers={props.layers} composite={props.single} busy={stats.loading>0} onRetry={props.onRetryRender} onSelect={props.onSelectErrorLayer}/>}
  {props.single&&props.shared&&stats.lastError&&!renderFailure&&<div className="map-tile-error" role="alert">{t("Единый тайл:")} {translateIssue(t,stats.lastError)}{t(". Раздельные запросы не выполняются.")}</div>}
  {props.single&&props.singleReason&&!noLayers&&!props.selecting&&<div className="map-empty" role="alert"><Layers3 size={27}/><strong>{t("Единая карта недоступна")}</strong><span>{props.singleReason} {t("Раздельные запросы не выполняются.")}</span></div>}
  {noLayers&&!props.selecting&&!vectorPlan?.reason&&<div className="map-empty"><Layers3 size={27}/><strong>{props.loading?t("Загрузка каталога"):props.error?t("Каталог недоступен"):t("На этом масштабе нет видимых слоёв")}</strong><span>{(props.error?t(props.error):"")||t("Включите слои или измените масштаб.")}</span></div>}
  {props.attribution&&<div className="map-attribution" aria-label={t("Источники карты")}>{props.attribution.includes('OpenStreetMap')&&props.attribution.includes('Copernicus')?<details><summary>© OpenStreetMap contributors · Copernicus DEM</summary><div>{props.attribution}</div></details>:props.attribution}</div>}
  <div className="map-coords" id="coords">{Math.abs(coords[1]).toFixed(5)}° {coords[1]<0?t("ю.ш."):t("с.ш.")} · {Math.abs(coords[0]).toFixed(5)}° {coords[0]<0?t("з.д."):t("в.д.")}</div>
 </section>;
});
