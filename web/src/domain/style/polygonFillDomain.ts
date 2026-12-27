import type {Rgba,Style} from '../types';
export type PolygonFill={kind:'solid';color:Rgba}|{kind:'linear';start:Rgba;end:Rgba;angle:number;length_px:number}|{kind:'hatch';color:Rgba;spacing:number;width:number;angle:number};
export const POLYGON_FILL_LIMIT=4;
const color=(v:unknown):v is Rgba=>Array.isArray(v)&&v.length===4&&v.every(n=>typeof n==='number'&&Number.isFinite(n)&&n>=0&&n<=1);
const range=(v:unknown,min:number,max:number):v is number=>typeof v==='number'&&Number.isFinite(v)&&v>=min&&v<=max;
export function normalizePolygonFills(raw:unknown):PolygonFill[]|null {
 if(!Array.isArray(raw)||!raw.length||raw.length>POLYGON_FILL_LIMIT)return null;
 const result:PolygonFill[]=[];
 for(const v of raw){
  if(!v||typeof v!=='object'||Array.isArray(v))return null;
  const keys=(allowed:string[])=>Object.keys(v).every(k=>allowed.includes(k));
  if(v.kind==='solid'&&keys(['kind','color'])&&color(v.color))result.push({kind:'solid',color:[...v.color] as Rgba});
  else if(v.kind==='linear'&&keys(['kind','start','end','angle','length_px'])&&color(v.start)&&color(v.end)&&range(v.angle,0,360)&&range(v.length_px,128,4096))result.push({kind:'linear',start:[...v.start] as Rgba,end:[...v.end] as Rgba,angle:v.angle,length_px:v.length_px});
  else if(v.kind==='hatch'&&keys(['kind','color','spacing','width','angle'])&&color(v.color)&&range(v.spacing,2,64)&&range(v.width,.5,Math.min(8,v.spacing))&&range(v.angle,0,180))result.push({kind:'hatch',color:[...v.color] as Rgba,spacing:v.spacing,width:v.width,angle:v.angle});
  else return null;
 }
 return result;
}
export function polygonFillConflicts(s:Style){return !!(s.expressions||s.symbol_passes||s.feature_fill||s.spatial_mask||s.pattern||s.hatch||s.building_aggregation||s.generalization?.aggregate_buildings);}
export function validPolygonFillStyle(s:Style){return s.polygon_fills==null||normalizePolygonFills(s.polygon_fills)!==null&&!polygonFillConflicts(s);}
export function newPolygonFill(kind:PolygonFill['kind'],base:Rgba):PolygonFill{
 if(kind==='solid')return {kind,color:[...base]};
 if(kind==='linear')return {kind,start:[0.12,.25,.8,1],end:[.95,.72,.24,1],angle:0,length_px:256};
 return {kind,color:[.12,.16,.22,.85],spacing:9,width:1,angle:45};
}
const css=(c:Rgba)=>'rgba('+c.slice(0,3).map(n=>Math.round(n*255)).join(',')+','+c[3]+')';
export function polygonFillBackground(p:PolygonFill):string{
 if(p.kind==='solid')return css(p.color);
 if(p.kind==='linear')return 'linear-gradient('+(90+p.angle)+'deg,'+css(p.start)+','+css(p.end)+')';
 return 'repeating-linear-gradient('+(180+p.angle)+'deg,'+css(p.color)+' 0px '+p.width+'px,transparent '+p.width+'px '+p.spacing+'px)';
}
