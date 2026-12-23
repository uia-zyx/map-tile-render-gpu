import type {Bounds,ExportCaps,Layer,Renderer,Rgba,Style,Template,TileRange} from './types';
export const HALF=20037508.342789244,WORLD=HALF*2,MAX_ZOOM=22;
export const clamp=(n:number,min:number,max:number)=>Math.max(min,Math.min(max,n));
export const STYLE_KEY='map-tile-gpu.styles.v1';
export function normalizeStyle(raw:unknown):Style|null{
 if(!raw||typeof raw!=='object')return null;
 const o=raw as Record<string,unknown>,rgba=(v:unknown):v is Rgba=>Array.isArray(v)&&v.length===4&&v.every(n=>typeof n==='number'&&Number.isFinite(n)&&n>=0&&n<=1),size=(v:unknown):v is number=>typeof v==='number'&&Number.isFinite(v)&&v>=0&&v<=64;
 if(!rgba(o.fill)||!rgba(o.stroke)||!rgba(o.point)||!size(o.width)||!size(o.radius)||typeof o.generalize!=='boolean')return null;
 const value:Style={fill:[...o.fill],stroke:[...o.stroke],point:[...o.point],width:o.width,radius:o.radius,generalize:o.generalize};
 if(o.dash===null)value.dash=null;
 else if(Array.isArray(o.dash)&&o.dash.length===2&&o.dash.every(n=>typeof n==='number'&&Number.isFinite(n)&&n>=.5&&n<=256))value.dash=[o.dash[0],o.dash[1]];
 if(o.label===null)value.label=null;
 else if(o.label&&typeof o.label==='object'){
  const l=o.label as unknown as NonNullable<Style['label']>;
  if(typeof l.field==='string'&&l.field.trim()&&typeof l.suffix==='string'&&rgba(l.color)&&rgba(l.halo)&&['auto','point','line','polygon'].includes(l.placement)&&Number.isFinite(l.size)&&l.size>=8&&l.size<=32&&Number.isFinite(l.halo_width)&&l.halo_width>=0&&l.halo_width<=3&&Number.isFinite(l.repeat_distance)&&(l.repeat_distance===0||l.repeat_distance>=96&&l.repeat_distance<=1024)&&Number.isInteger(l.min_zoom)&&Number.isInteger(l.max_zoom)&&l.min_zoom>=0&&l.max_zoom<=22&&l.min_zoom<=l.max_zoom)value.label={field:l.field,size:l.size,color:[...l.color],halo:[...l.halo],halo_width:l.halo_width,placement:l.placement,suffix:l.suffix,...(typeof l.priority_field==="string"&&l.priority_field.trim()?{priority_field:l.priority_field}:{}),repeat_distance:l.repeat_distance,min_zoom:l.min_zoom,max_zoom:l.max_zoom};
 }
 if(o.casing===null)value.casing=null;
 else if(o.casing&&typeof o.casing==='object'){const c=o.casing as NonNullable<Style['casing']>;if(rgba(c.color)&&size(c.width)&&c.width>=value.width)value.casing={color:[...c.color],width:c.width};}
 if(o.symbol===null)value.symbol=null;
 else if(o.symbol&&typeof o.symbol==='object'){const s=o.symbol as NonNullable<Style['symbol']>;if(['circle','square','triangle','diamond'].includes(s.shape)&&['center','bottom'].includes(s.anchor))value.symbol={shape:s.shape,anchor:s.anchor};}
 if(o.hatch===null)value.hatch=null;
 else if(o.hatch&&typeof o.hatch==='object'){const h=o.hatch as NonNullable<Style['hatch']>;if(rgba(h.color)&&Number.isFinite(h.spacing)&&h.spacing>=2&&h.spacing<=64&&Number.isFinite(h.width)&&h.width>=.5&&h.width<=8&&h.width<=h.spacing&&Number.isFinite(h.angle)&&h.angle>=0&&h.angle<=180)value.hatch={color:[...h.color],spacing:h.spacing,width:h.width,angle:h.angle};}
 return value;
}
export function normalizeLayers(raw:unknown,previous:Layer[]):Layer[]{
 if(!Array.isArray(raw))throw Error('Сервер вернул непонятный список слоёв');
 const seen=new Set<string>(),prior=new Map(previous.map(l=>[l.id,l]));
 const next:Layer[]=raw.flatMap(o=>{
  if(!o||typeof o.id!=='string'||!o.id||seen.has(o.id)||typeof o.title!=='string')return [];
  seen.add(o.id);const p=prior.get(o.id),style=normalizeStyle(o.style),min=clamp(Number.isInteger(o.min_zoom)?o.min_zoom:0,0,MAX_ZOOM),max=clamp(Number.isInteger(o.max_zoom)?o.max_zoom:MAX_ZOOM,min,MAX_ZOOM);
  return [{id:o.id,title:o.title,kind:typeof o.kind==='string'?o.kind:'unknown',visible:p?.visible??o.visible!==false,opacity:p?.opacity??clamp(Number.isFinite(o.opacity)?o.opacity:1,0,1),min_zoom:min,max_zoom:max,style,override:style?p?.override??null:null,geometry_type:typeof o.geometry_type==='string'?o.geometry_type:undefined,feature_count:Number.isSafeInteger(o.feature_count)&&o.feature_count>=0?o.feature_count:undefined,source_id:typeof o.source_id==='string'?o.source_id:undefined,table_id:typeof o.table_id==='string'?o.table_id:undefined,filter:o.filter}];
 });
 const index=new Map(previous.map((l,i)=>[l.id,i]));return next.sort((a,b)=>(index.get(a.id)??1e9)-(index.get(b.id)??1e9));
}
export const kindLabel:Record<string,string>={geojson:'GeoJSON',vector:'Вектор GDAL',postgis:'PostGIS',raster:'Растр GDAL',hillshade:'Рельеф / DEM',unknown:'Неизвестный источник'};
export const hex=(v:Rgba)=>'#'+v.slice(0,3).map(n=>Math.round(n*255).toString(16).padStart(2,'0')).join('');
export const rgba=(v:string,a:number):Rgba=>[parseInt(v.slice(1,3),16)/255,parseInt(v.slice(3,5),16)/255,parseInt(v.slice(5,7),16)/255,a];
export function topoStyle(l:Layer):Style{
 const key=(l.id+' '+l.title+' '+l.kind).toLowerCase();
 let fill='#d7cfb1',stroke='#555143',point='#7b6751',width=1.3,fa=.8;
 if(/water|river|lake|гидр|вод|рек|озер/.test(key)){fill='#b7d6e5';stroke='#397caa';point=stroke;width=1.5;fa=.93}
 else if(/contour|relief|изолин|горизонтал|рельеф/.test(key)){fill='#d8bea0';stroke='#a47b51';point=stroke;width=.85;fa=0}
 else if(/forest|wood|park|лес|раститель|парк/.test(key)){fill='#bacc9d';stroke='#72905c';point=stroke;width=.7;fa=.9}
 else if(/build|settlement|house|здани|построй|населен|квартал/.test(key)){fill='#c5aa86';stroke='#5f5143';point=stroke;width=1.2;fa=.95}
 else if(/road|highway|street|дорог|улиц|шоссе/.test(key)){fill='#d9bb8f';stroke='#a8794b';point=stroke;width=2.2}
 return {fill:rgba(fill,fa),stroke:rgba(stroke,1),point:rgba(point,1),width,radius:3,generalize:true};
}
/** AI/topographic presets change the basic six fields only. Keep explicit
 * advanced symbology valid when the basic line width changes. */
export function mergeBasicStyle(old:Style,next:Style):Style {
 return {...old,...next,label:old.label,dash:old.dash,casing:old.casing?{...old.casing,width:Math.max(old.casing.width,next.width)}:old.casing,symbol:old.symbol,hatch:old.hatch};
}
export function readTemplates():Template[]{try{const raw=JSON.parse(localStorage.getItem(STYLE_KEY)||'[]');if(!Array.isArray(raw))return [];return raw.slice(0,100).flatMap(t=>{const style=normalizeStyle(t?.style);return style&&typeof t.name==='string'&&t.name.trim()?[{name:t.name.slice(0,80),style}]:[]});}catch{return [];}}
export function saveTemplates(t:Template[]){try{localStorage.setItem(STYLE_KEY,JSON.stringify(t.slice(0,100)));return true;}catch{return false;}}
export function tileUrl(l:Layer,renderer:Renderer,absolute=false){const q=new URLSearchParams();if(renderer!=='auto')q.set('renderer',renderer);if(l.override)q.set('style',JSON.stringify(l.override));return (absolute?location.origin:'')+'/tiles/'+encodeURIComponent(l.id)+'/{z}/{x}/{y}.png'+(q.size?'?'+q:'');}
export function validBounds(b:unknown):b is Bounds{return Array.isArray(b)&&b.length===4&&b.every(v=>Number.isFinite(v)&&v>=-HALF&&v<=HALF)&&b[0]<b[2]&&b[1]<b[3];}
export function clampBounds(b:number[]):Bounds|null{const v=b.map(n=>clamp(n,-HALF,HALF));return validBounds(v)?v:null;}
export function tileRange(b:Bounds,z:number):TileRange{const n=2**z,span=WORLD/n;return {x_min:clamp(Math.floor((b[0]+HALF)/span),0,n-1),x_max:clamp(Math.ceil((b[2]+HALF)/span)-1,0,n-1),y_min:clamp(Math.floor((HALF-b[3])/span),0,n-1),y_max:clamp(Math.ceil((HALF-b[1])/span)-1,0,n-1)};}
export const tileCount=(t:TileRange)=>(t.x_max-t.x_min+1)*(t.y_max-t.y_min+1);
export function exportPart(range:TileRange,layerCount:number,maxTiles:number,index:number){
 const nx=range.x_max-range.x_min+1,ny=range.y_max-range.y_min+1,budget=Math.floor(maxTiles/layerCount);
 if(!Number.isFinite(budget)||budget<1)throw Error('Лимит экспорта меньше числа слоёв');
 const w=Math.min(nx,budget,Math.max(1,Math.floor(Math.sqrt(budget)))),h=Math.min(ny,Math.max(1,Math.floor(budget/w))),columns=Math.ceil(nx/w),rows=Math.ceil(ny/h),parts=columns*rows;
 const i=clamp(Math.floor(index),0,parts-1),x=range.x_min+(i%columns)*w,y=range.y_min+Math.floor(i/columns)*h;
 return {parts,range:{x_min:x,x_max:Math.min(range.x_max,x+w-1),y_min:y,y_max:Math.min(range.y_max,y+h-1)}};
}
export function validCaps(raw:unknown):raw is ExportCaps{if(!raw||typeof raw!=='object')return false;const r=raw as ExportCaps;return r.format==='zip'&&[r.max_tiles,r.max_layers,r.max_bytes,r.max_seconds,r.max_concurrent].every(n=>Number.isSafeInteger(n)&&n>0);}
export function download(blob:Blob,name:string){const url=URL.createObjectURL(blob),a=document.createElement('a');a.href=url;a.download=name;document.body.appendChild(a);a.click();a.remove();setTimeout(()=>URL.revokeObjectURL(url),2000);}
