import type {StyleSpecification,LayerSpecification} from 'maplibre-gl';
import type {Layer,Rgba,Style} from '../types';
import {layerAtZoom} from '..';
import {normalizeBlendMode} from '../style/blendDomain';
import {translate} from '../../i18n';
export const MAX_AGGREGATE_VECTOR_LAYERS=16;
// Native XYZ/OpenLayers use a 256px world tile, while MapLibre cameras use
// 512px zoom. The source TileJSON advertises 256px so covering tiles still
// request the identical native XYZ level at the equivalent geographic view.
export const nativeToLibreZoom=(z:number)=>z-1;
export const libreToNativeZoom=(z:number)=>z+1;
export const aggregateSourceLayer=(id:string)=>'l_'+[...new TextEncoder().encode(id)].map(b=>b.toString(16).padStart(2,'0')).join('');
const rgb=(rgba:Rgba)=>'#'+rgba.slice(0,3).map(v=>Math.round(Math.max(0,Math.min(1,v))*255).toString(16).padStart(2,'0')).join('');
const visiblePaint=(s:Style)=>[s.fill[3]>0,s.width>0&&s.stroke[3]>0,s.radius>0&&s.point[3]>0];
// A single saved style is shared across renderers. The 3D-only extension
// does not affect geometry eligibility or public MapLibre paint.
const PAINT=new Set(['fill','stroke','point','width','radius','scene3d']);
const stable=(value:unknown):unknown=>Array.isArray(value)?value.map(stable):value&&typeof value==='object'?Object.fromEntries(Object.entries(value).sort(([a],[b])=>a.localeCompare(b)).map(([k,v])=>[k,stable(v)])):value;
/** The native endpoint uses saved visibility/filter/generalization and may omit
 * geometry with no visible saved paint, so only paint-only changes preserving
 * the geometry membership may be previewed without a new saved revision. */
export function compatiblePaintOverride(saved:Style,override:Style){
 const native=(s:Style)=>stable(Object.fromEntries(Object.entries(s).filter(([k])=>!PAINT.has(k))));
 return override.width<=128&&override.radius<=64&&JSON.stringify(native(saved))===JSON.stringify(native(override))&&visiblePaint(saved).every((v,i)=>!visiblePaint(override)[i]||v);
}
const safeAttribution=(value:string)=>value.replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]!));
export function aggregateVectorStyle(layers:Layer[],enabled:boolean,prefix:string,origin:string,revision:string,attribution?:string,paper=false){
 const active=layers.filter(l=>l.visible&&l.opacity>0),incompatible=active.filter(l=>!l.aggregateMvtEligible||!l.style||['raster','hillshade'].includes(l.kind)||normalizeBlendMode(l.blend_mode)!=='normal'||normalizeBlendMode(l.serverBlendMode)!=='normal'||!/^[-_a-zA-Z0-9]{1,80}$/.test(l.id)||(l.serverMinZoom!==undefined&&l.min_zoom!==l.serverMinZoom)||(l.serverMaxZoom!==undefined&&l.max_zoom!==l.serverMaxZoom)||(l.serverMinScale!==undefined&&(l.min_scale_denominator??null)!==l.serverMinScale)||(l.serverMaxScale!==undefined&&(l.max_scale_denominator??null)!==l.serverMaxScale)||(l.override&&!compatiblePaintOverride(l.style!,l.override)));
 const reason=!enabled?translate('Объединённый PBF пока недоступен на сервере.'):!active.length?translate('Нет видимых слоёв.'):active.length>MAX_AGGREGATE_VECTOR_LAYERS?translate('В одном PBF поддерживается не более {count} слоёв.',{count:MAX_AGGREGATE_VECTOR_LAYERS}):incompatible.length?translate('Эти слои требуют серверный PNG: {layers}',{layers:incompatible.map(l=>l.title).join(', ')}):'';
 if(reason)return {reason,style:null as StyleSpecification|null};
 const source='map-data',url=origin+prefix+'/mvt-composite/{z}/{x}/{y}.pbf?layers='+encodeURIComponent(active.map(l=>l.id).join(','))+'&rev='+encodeURIComponent(revision);
 const out:LayerSpecification[]=[{id:'map-background',type:'background',paint:{'background-color':paper?'#f0e9d8':'#e5e9e9'}}];
 for(const l of active){
  const z=Array.from({length:23},(_,i)=>i).filter(i=>layerAtZoom(l,i));if(!z.length)continue;
  // The server filters every actual XYZ tile using saved native visibility. MapLibre’s worker evaluates source tile zoom (XYZ z) while its painter uses camera z−1; a shared min/max gate would discard exact-z features in the worker. Do not double-filter this authoritative native source.
  const s=l.override??l.style!,common={source,'source-layer':aggregateSourceLayer(l.id),metadata:{'rustmap:native-xyz-zoom-range':[z[0],z.at(-1)!]}};
  if(s.fill[3]>0)out.push({...common,id:l.id+':fill',type:'fill',filter:['==',['geometry-type'],'Polygon'],paint:{'fill-color':rgb(s.fill),'fill-opacity':s.fill[3]*l.opacity}});
  if(s.width>0&&s.stroke[3]>0)out.push({...common,id:l.id+':line',type:'line',filter:['any',['==',['geometry-type'],'Polygon'],['==',['geometry-type'],'LineString']],layout:{'line-cap':'round','line-join':'round'},paint:{'line-color':rgb(s.stroke),'line-width':s.width,'line-opacity':s.stroke[3]*l.opacity}});
  if(s.radius>0&&s.point[3]>0)out.push({...common,id:l.id+':circle',type:'circle',filter:['==',['geometry-type'],'Point'],paint:{'circle-color':rgb(s.point),'circle-radius':s.radius,'circle-opacity':s.point[3]*l.opacity}});
 }
 // A self-contained TileJSON source URL retains the absolute server template
 // in the downloaded JSON, without reflecting request Host headers. MapLibre
 // v6's TileJSON loader supports tileSize; inline vector options reject 256.
 const tileJSON={tilejson:'3.0.0',name:'RustMap Studio · XYZ256',scheme:'xyz',tiles:[url],tileSize:256,minzoom:0,maxzoom:22,vector_layers:active.map(l=>({id:aggregateSourceLayer(l.id),fields:{},minzoom:l.min_zoom,maxzoom:l.max_zoom})),...(attribution?{attribution:safeAttribution(attribution)}:{})};
 const style:StyleSpecification={version:8,name:'RustMap Studio · aggregate geometry-only PBF',metadata:{'rustmap:geometry-only':true,'rustmap:xyz-tile-size':256,'rustmap:maplibre-camera-zoom-offset':-1,'rustmap:profile':'saved server filter and geometry; basic fill, line, circle paint only; no attributes/IDs; use PNG for unsupported native styling'},sources:{[source]:{type:'vector',url:'data:application/json,'+encodeURIComponent(JSON.stringify(tileJSON)),scheme:'xyz',minzoom:0,maxzoom:22,...(attribution?{attribution:safeAttribution(attribution)}:{})}},layers:out};
 return {reason:'',style};
}
