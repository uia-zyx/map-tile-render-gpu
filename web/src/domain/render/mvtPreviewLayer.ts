import VectorTileLayer from 'ol/layer/VectorTile';
import VectorTileSource from 'ol/source/VectorTile';
import VectorTile from 'ol/VectorTile';
import RenderFeature from 'ol/render/Feature';
import MVT from 'ol/format/MVT';
import TileState from 'ol/TileState';
import {createXYZ} from 'ol/tilegrid';
import {Circle as CircleStyle,Fill,Stroke,Style as OlStyle} from 'ol/style';
import {unByKey} from 'ol/Observable';
import type {Layer,Rgba} from '../types';
import {mvtTileUrl,vectorZoomWindow} from './vectorPreviewDomain';
const MAX_TILE_BYTES=4*1024*1024;
const color=(rgba:Rgba)=>[Math.round(rgba[0]*255),Math.round(rgba[1]*255),Math.round(rgba[2]*255),rgba[3]];
export type MvtCallbacks={start:()=>void;settle:(error?:string)=>void;retire:(n:number)=>void};
/** One exact zoom and immutable source generation. Recreate instead of
 * refreshing in place, to prevent OL interim tiles from prior zoom/revision
 * showing geometry filtered out by the saved server rules. */
export function createMvtPreviewLayer(l:Layer,zoom:number,prefix:string,callbacks:MvtCallbacks){
 if(!l.style)throw Error('Missing saved vector style');
 const s=l.style,{z,minZoom,maxZoom}=vectorZoomWindow(zoom);
 const stroke=s.width>0&&s.stroke[3]>0?new Stroke({color:color(s.stroke),width:s.width,lineCap:'round',lineJoin:'round'}):undefined;
 const polygon=new OlStyle({fill:s.fill[3]>0?new Fill({color:color(s.fill)}):undefined,stroke});
 const line=new OlStyle({stroke});
 const point=new OlStyle({image:s.radius>0&&s.point[3]>0?new CircleStyle({radius:s.radius,fill:new Fill({color:color(s.point)})}):undefined});
 const format=new MVT({layers:['data']});
 const pending=new Map<VectorTile<RenderFeature>,AbortController>(),inFlight=new Set<VectorTile<RenderFeature>>();
 const source=new VectorTileSource<RenderFeature>({format,url:mvtTileUrl(l.id,prefix),tileGrid:createXYZ({minZoom:z,maxZoom:z,tileSize:256}),wrapX:false,transition:0,tileLoadFunction:(raw,url)=>{
  const tile=raw as VectorTile<RenderFeature>;
  tile.setLoader((extent,_resolution,projection)=>{void(async()=>{
   pending.get(tile)?.abort();const ctrl=new AbortController();pending.set(tile,ctrl);
   try{
    const fetchTile=()=>fetch(url,{signal:ctrl.signal,cache:'no-store'});
    let response=await fetchTile();
    if(response.status===503){await new Promise(r=>setTimeout(r,200));if(ctrl.signal.aborted)return;response=await fetchTile();}
    if(!response.ok||response.headers.get('content-type')?.split(';')[0]!=='application/vnd.mapbox-vector-tile')throw Error('HTTP '+response.status+' · ожидается MVT');
    const length=response.headers.get('content-length');if(length!==null&&Number(length)>MAX_TILE_BYTES)throw Error('Превышен размер MVT');
    const bytes=await response.arrayBuffer();if(ctrl.signal.aborted)return;if(bytes.byteLength>MAX_TILE_BYTES)throw Error('Превышен размер MVT');
    const features=bytes.byteLength?format.readFeatures(bytes,{extent,featureProjection:projection}):[];
    if(features.length>20000||features.some(f=>f.getId()!=null||Object.keys(f.getProperties()).some(k=>k!=='layer')||f.get('layer')!=='data'))throw Error('Несовместимый профиль MVT');
    tile.setFeatures(features);
   }catch(error){if(!ctrl.signal.aborted&&pending.get(tile)===ctrl){errors.set(tile,error instanceof Error?error.message:'Тайл MVT недоступен');tile.onError();}}
   finally{if(pending.get(tile)===ctrl)pending.delete(tile);}
  })();});
 }});
 const errors=new Map<VectorTile<RenderFeature>,string>();
 const settle=(raw:object,failed:boolean)=>{const tile=raw as VectorTile<RenderFeature>;if(!inFlight.delete(tile))return;callbacks.settle(failed?(errors.get(tile)??'Тайл MVT недоступен'):undefined);errors.delete(tile);};
 const keys=[source.on('tileloadstart',e=>{const t=e.tile as VectorTile<RenderFeature>;if(!inFlight.has(t)){inFlight.add(t);callbacks.start();}}),source.on('tileloadend',e=>settle(e.tile,false)),source.on('tileloaderror',e=>settle(e.tile,true))];
 const layer=new VectorTileLayer({source,visible:true,opacity:l.opacity,minZoom,maxZoom,renderMode:'vector',renderBuffer:64,preload:0,cacheSize:32,useInterimTilesOnError:false,style:f=>{
  switch(f.getGeometry()?.getType()){
   case 'Point':case 'MultiPoint':return point;
   case 'LineString':case 'MultiLineString':return line;
   case 'Polygon':case 'MultiPolygon':return polygon;
   default:return undefined;
  }
 }});
 return {layer,off:()=>{
  unByKey(keys);const retired=new Set([...pending.keys(),...inFlight]);
  for(const ctrl of pending.values())ctrl.abort();pending.clear();callbacks.retire(inFlight.size);inFlight.clear();errors.clear();
  // Retire source tile loads as empty successful payloads after removing our
  // event accounting, so VectorRenderTile's internal loading count settles.
  for(const tile of retired)if(tile.getState()===TileState.LOADING)tile.setFeatures([]);
  layer.dispose();source.dispose();
 }};
}
