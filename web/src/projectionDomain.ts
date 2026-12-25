import type {Bounds} from './types';
import {HALF,validBounds,wmsSizeValid,type WmsLimits} from './domain';

export const PROJECTION_FAMILIES=['mercator','sk42','gsk2011','utm_wgs84','etrs89','nad83'] as const;
export type ProjectionFamily=typeof PROJECTION_FAMILIES[number];
export type ProjectionRecord={crs:string;family:ProjectionFamily;zone:number|null;projection:string;axis_order:'east_north'|'north_east';central_meridian:number|null;area:{west:number;south:number;east:number;north:number;name:string}};
export type WmsVersion='1.1.1'|'1.3.0';
export type ProjectedWmsRequest={bbox:Bounds;bbox_crs:'EPSG:3857';width:number;height:number;version:WmsVersion;layer_count:number;target_crs?:string;family?:ProjectionFamily};
export type ProjectedWmsPlan={crs:string;projection:string;zone:number|null;axis_order:'east_north'|'north_east';projected_bbox:Bounds;wms_bbox:Bounds;source_zoom:number;tile_count:number;scale_denominator:number;warning:string};
export const familyNames:Record<ProjectionFamily,string>={mercator:'Web Mercator · EPSG:3857',sk42:'СК-42 · Гаусс — Крюгер',gsk2011:'ГСК-2011 · Гаусс — Крюгер',utm_wgs84:'WGS 84 · UTM',etrs89:'ETRS89 · UTM',nad83:'NAD83 · UTM'};
const obj=(x:unknown):x is Record<string,unknown>=>!!x&&typeof x==='object'&&!Array.isArray(x);
const finite=(x:unknown,a:number,b:number):x is number=>typeof x==='number'&&Number.isFinite(x)&&x>=a&&x<=b;
const int=(x:unknown,a:number,b:number):x is number=>finite(x,a,b)&&Number.isInteger(x);
const str=(x:unknown,max:number):x is string=>typeof x==='string'&&x.length<=max&&!/[\u0000-\u001f\u007f-\u009f]/.test(x);
const family=(x:unknown):x is ProjectionFamily=>PROJECTION_FAMILIES.includes(x as ProjectionFamily);
const zone=(x:unknown):x is number|null=>x===null||int(x,1,60);
const axis=(x:unknown):x is ProjectionRecord['axis_order']=>x==='east_north'||x==='north_east';
const xy=(x:unknown):x is Bounds=>Array.isArray(x)&&x.length===4&&x.every(v=>finite(v,-1e9,1e9))&&x[0]<x[2]&&x[1]<x[3];

export function parseProjectionRegistry(raw:unknown):ProjectionRecord[]{
 if(!obj(raw)||!Array.isArray(raw.projections)||raw.projections.length>512)return [];
 const seen=new Set<string>(),result:ProjectionRecord[]=[];
 for(const p of raw.projections){
  if(!obj(p)||typeof p.crs!=='string'||!/^EPSG:[1-9][0-9]{2,6}$/.test(p.crs)||seen.has(p.crs)||!family(p.family)||!zone(p.zone)||!str(p.projection,300)||!axis(p.axis_order)||!(p.central_meridian===null||finite(p.central_meridian,-360,360))||!obj(p.area)||!finite(p.area.west,-180,180)||!finite(p.area.east,-180,180)||!finite(p.area.south,-90,90)||!finite(p.area.north,-90,90)||p.area.south>=p.area.north||!str(p.area.name,500))return [];
  seen.add(p.crs);result.push(p as unknown as ProjectionRecord);
 }
 return result;
}
export function familyProjections(registry:ProjectionRecord[],f:ProjectionFamily){
 return registry.filter(p=>p.family===f).sort((a,b)=>(a.zone??0)-(b.zone??0)||a.crs.localeCompare(b.crs));
}
export function projectionChoice(p:ProjectionRecord,t:(key:string,values?:Record<string,string|number>)=>string=(key,values)=>key.replace('{zone}',String(values?.zone??''))){return (p.zone===null?'':(t('Зона {zone}',{zone:p.zone})+' · '))+p.crs+' · '+p.projection;}
export function geographicBounds(b:Bounds|null):Bounds|null{
 if(!validBounds(b))return null;
 const lon=(x:number)=>x/HALF*180,lat=(y:number)=>Math.atan(Math.sinh(y/HALF*Math.PI))*180/Math.PI;
 return [lon(b[0]),lat(b[1]),lon(b[2]),lat(b[3])];
}
export function projectedWmsRequest(bbox:Bounds|null,width:number,height:number,version:WmsVersion,f:ProjectionFamily,target:string,registry:ProjectionRecord[],limits:WmsLimits,layerCount=1):ProjectedWmsRequest|null{
 if(f==='mercator'||!int(layerCount,1,limits.max_layers)||!limits.large_native_resolution||!validBounds(bbox)||!wmsSizeValid(width,height,limits)||!familyProjections(registry,f).length||target&&!registry.some(p=>p.crs===target&&p.family===f))return null;
 return {bbox,bbox_crs:'EPSG:3857',width,height,version,layer_count:layerCount,...(target?{target_crs:target}:{family:f})};
}
export function parseProjectedWmsPlan(raw:unknown,request:ProjectedWmsRequest,registry:ProjectionRecord[],limits:WmsLimits):ProjectedWmsPlan|null{
 if(!obj(raw)||typeof raw.crs!=='string'||!str(raw.projection,300)||!zone(raw.zone)||!axis(raw.axis_order)||!xy(raw.projected_bbox)||!xy(raw.wms_bbox)||!int(raw.source_zoom,0,22)||!int(raw.tile_count,1,limits.max_tiles)||!finite(raw.scale_denominator,0.000001,1e12)||!str(raw.warning,2000))return null;
 const p=registry.find(p=>p.crs===raw.crs);
 if(!p||p.zone!==raw.zone||p.axis_order!==raw.axis_order||(request.target_crs&&p.crs!==request.target_crs)||(request.family&&p.family!==request.family))return null;
 const wmsBbox=raw.wms_bbox;
 const [e0,n0,e1,n1]=raw.projected_bbox,expected=request.version==='1.3.0'&&p.axis_order==='north_east'?[n0,e0,n1,e1]:[e0,n0,e1,n1];
 if(expected.some((v,i)=>v!==wmsBbox[i]))return null;
 return raw as unknown as ProjectedWmsPlan;
}
