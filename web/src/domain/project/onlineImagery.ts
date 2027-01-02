import type {Bounds,ProjectDraft,ProjectNode,ProjectSource} from '../types';
import type {AssetRef} from './projectEditDomain';
import {defaultStyle,flatNodes,suggestedSourceId,newNodeId} from './projectEditDomain';
export const GIBS_ID='nasa-gibs-modis-terra';
export const GIBS_PROVIDERS={
 'nasa-gibs-modis-terra':'Terra MODIS','nasa-gibs-modis-aqua':'Aqua MODIS','nasa-gibs-viirs-noaa20':'NOAA-20 VIIRS','nasa-gibs-viirs-noaa21':'NOAA-21 VIIRS',
} as const;
export type GibsId=keyof typeof GIBS_PROVIDERS;
export const isGibsId=(id:unknown):id is GibsId=>typeof id==='string'&&Object.hasOwn(GIBS_PROVIDERS,id);
const CREDIT='Imagery: NASA Global Imagery Browse Services (GIBS), ESDIS';
export const GIBS_CREDIT=CREDIT+' · '+GIBS_PROVIDERS[GIBS_ID];
const assetName=/^images\/uploads\/(nasa-gibs-(?:modis-(?:terra|aqua)|viirs-noaa(?:20|21)))-(\d{4}-\d{2}-\d{2})-[0-9a-f]{16}\.tif$/;
export type ImageryDates={dataset:{id:GibsId;title_ru:string;title_en:string;attribution:string;source_url:string};nominal_m:number;latest:string;dates:string[];ranges:{start:string;end:string}[]};
export function dateAvailable(source:ImageryDates|undefined,date:string){return !!source&&validRegionalRequest([0,0,1,1],date)!==null&&source.ranges.some(r=>r.start<=date&&date<=r.end);}
export function newestSource(sources:ImageryDates[]){return [...sources].filter(s=>isGibsId(s.dataset.id)&&dateAvailable(s,s.latest)).sort((a,b)=>b.latest.localeCompare(a.latest)||a.nominal_m-b.nominal_m)[0];}
export type RegionalRequest={date:string;bbox:Bounds};
export function validRegionalRequest(bounds:Bounds|null,date:string):RegionalRequest|null{
 if(!bounds||bounds.length!==4||!bounds.every(x=>Number.isFinite(x)&&Math.abs(x)<=20037508.342789244)||bounds[2]<=bounds[0]||bounds[3]<=bounds[1])return null;
 if(!/^\d{4}-\d{2}-\d{2}$/.test(date)||date<'2000-01-01')return null;
 const parsed=new Date(date+'T00:00:00Z');if(!Number.isFinite(parsed.valueOf())||parsed.toISOString().slice(0,10)!==date)return null;
 return {bbox:[...bounds],date};
}
export function attachOnlineImagery(project:ProjectDraft,asset:AssetRef,date:string):{draft:ProjectDraft;layerId:string}{
 // Receipt path must match server-generated physical GeoTIFF naming, not a URL.
 const match=asset.path.match(assetName);const id=match?.[1];
 if(!isGibsId(id)||match?.[2]!==date||!validRegionalRequest([0,0,1,1],date)||!Number.isSafeInteger(asset.size_bytes)||asset.size_bytes<=0)throw Error('Сервер не подтвердил растровый файл NASA.');
 const previous=project.sources.find(s=>s.kind==='asset'&&s.path===asset.path&&!s.elevation&&!s.vector_layer);
 const found=previous&&flatNodes(project.nodes).find(f=>f.node.kind==='layer'&&f.node.source_id===previous.id);
 if(found)return {draft:project,layerId:found.node.id};
 if(flatNodes(project.nodes).length>=128||(!previous&&project.sources.length>=128))throw Error('Лимит: 128 слоёв/групп, 128 источников, 8 уровней.');
 const source:ProjectSource=previous??{kind:'asset',id:suggestedSourceId(asset.path,project.sources),path:asset.path};
 const layerId=newNodeId(project.nodes,'layer');
 const layer:ProjectNode={kind:'layer',id:layerId,title:'NASA GIBS · '+GIBS_PROVIDERS[id]+' · '+date,source_id:source.id,style:defaultStyle(),visible:false,opacity:1,blend_mode:'normal',min_zoom:0,max_zoom:22};
 // The explicit 3D imagery binding reads even a hidden raster. Do not overlay a
 // low-res photograph across the ordinary vector map or duplicate it as a 3D layer.
 return {draft:{...project,sources:previous?project.sources:[...project.sources,source],nodes:[...project.nodes,layer]},layerId};
}
export function onlineImageryCredit(project:ProjectDraft|null,layerId:string|undefined){
 if(!project||!layerId)return '';
 const node=flatNodes(project.nodes).find(f=>f.node.kind==='layer'&&f.node.id===layerId)?.node;
 const source=node?.kind==='layer'?project.sources.find(s=>s.id===node.source_id):undefined;
 if(source?.kind!=='asset')return '';
 const match=source.path.match(assetName);
 return match&&isGibsId(match[1])?CREDIT+' · '+GIBS_PROVIDERS[match[1]]+' · '+match[2]:'';
}
