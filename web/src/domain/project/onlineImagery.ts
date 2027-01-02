import type {Bounds,ProjectDraft,ProjectNode,ProjectSource} from '../types';
import type {AssetRef} from './projectEditDomain';
import {defaultStyle,flatNodes,suggestedSourceId,newNodeId} from './projectEditDomain';
export const GIBS_ID='nasa-gibs-modis-terra';
export const GIBS_CREDIT='Imagery: NASA Global Imagery Browse Services (GIBS), ESDIS · Terra MODIS';
export type RegionalRequest={date:string;bbox:Bounds};
export function validRegionalRequest(bounds:Bounds|null,date:string):RegionalRequest|null{
 if(!bounds||bounds.length!==4||!bounds.every(x=>Number.isFinite(x)&&Math.abs(x)<=20037508.342789244)||bounds[2]<=bounds[0]||bounds[3]<=bounds[1])return null;
 if(!/^\d{4}-\d{2}-\d{2}$/.test(date)||date<'2000-01-01')return null;
 const parsed=new Date(date+'T00:00:00Z');if(!Number.isFinite(parsed.valueOf())||parsed.toISOString().slice(0,10)!==date)return null;
 return {bbox:[...bounds],date};
}
export function attachOnlineImagery(project:ProjectDraft,asset:AssetRef,date:string):{draft:ProjectDraft;layerId:string}{
 // Receipt path must match server-generated physical GeoTIFF naming, not a URL.
 if(!/^\d{4}-\d{2}-\d{2}$/.test(date)||!asset.path.startsWith('images/uploads/'+GIBS_ID+'-'+date+'-')||!/^images\/uploads\/nasa-gibs-modis-terra-\d{4}-\d{2}-\d{2}-[0-9a-f]{16}\.tif$/.test(asset.path)||!Number.isSafeInteger(asset.size_bytes)||asset.size_bytes<=0)throw Error('Сервер не подтвердил растровый файл NASA.');
 const previous=project.sources.find(s=>s.kind==='asset'&&s.path===asset.path&&!s.elevation&&!s.vector_layer);
 const found=previous&&flatNodes(project.nodes).find(f=>f.node.kind==='layer'&&f.node.source_id===previous.id);
 if(found)return {draft:project,layerId:found.node.id};
 if(flatNodes(project.nodes).length>=128||(!previous&&project.sources.length>=128))throw Error('Лимит: 128 слоёв/групп, 128 источников, 8 уровней.');
 const source:ProjectSource=previous??{kind:'asset',id:suggestedSourceId(asset.path,project.sources),path:asset.path};
 const layerId=newNodeId(project.nodes,'layer');
 const layer:ProjectNode={kind:'layer',id:layerId,title:'NASA GIBS · Terra MODIS · '+date,source_id:source.id,style:defaultStyle(),visible:false,opacity:1,blend_mode:'normal',min_zoom:0,max_zoom:22};
 // The explicit 3D imagery binding reads even a hidden raster. Do not overlay a
 // low-res photograph across the ordinary vector map or duplicate it as a 3D layer.
 return {draft:{...project,sources:previous?project.sources:[...project.sources,source],nodes:[...project.nodes,layer]},layerId};
}
export function onlineImageryCredit(project:ProjectDraft|null,layerId:string|undefined){
 if(!project||!layerId)return '';
 const node=flatNodes(project.nodes).find(f=>f.node.kind==='layer'&&f.node.id===layerId)?.node;
 const source=node?.kind==='layer'?project.sources.find(s=>s.id===node.source_id):undefined;
 if(source?.kind!=='asset')return '';
 const match=source.path.match(/^images\/uploads\/nasa-gibs-modis-terra-(\d{4}-\d{2}-\d{2})-[0-9a-f]{16}\.tif$/);
 return match?GIBS_CREDIT+' · '+match[1]:'';
}
