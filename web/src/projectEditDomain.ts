import {validHillshadeSettings} from './hillshadeDomain';
import {isBlendMode} from "./blendDomain";
import type {ProjectDraft,ProjectNode,ProjectSource,Style,Layer,Catalog,ScaleRange} from './types';
import {validScaleRange,intersectScaleRanges} from "./domain";
export type ActiveInputs={configured:Layer[];catalog:Catalog};
export type AssetRef={path:string;size_bytes:number};
export type UploadedAsset=AssetRef&{created:boolean;metadata:{kind:'vector';feature_count:number;geometry_type:string;crs:string;imported_from?:{format:'geopackage';layer:string;source_crs:string;source_sha256:string}}|{kind:'raster';width:number;height:number;bands:number;bounds_wgs84:number[]}};
export const DATASET_FORMATS='.geojson,.gpkg,.tif,.tiff';
export const isGeoPackage=(filename:string)=>/\.gpkg$/i.test(filename);
export type GeoPackageCatalog={layers:{name:string;geometry_type:string;source_epsg:number}[];unsupported_layers:number};
export function parseGeoPackageCatalog(value:unknown):GeoPackageCatalog{
 const v=value as GeoPackageCatalog|null;
 if(!v||!Array.isArray(v.layers)||v.layers.length<1||v.layers.length>64||!Number.isInteger(v.unsupported_layers)||v.unsupported_layers<0||v.unsupported_layers+v.layers.length>64||
    v.layers.some(l=>!l||typeof l.name!=='string'||!l.name||new TextEncoder().encode(l.name).length>200||
      typeof l.geometry_type!=='string'||!l.geometry_type||!Number.isInteger(l.source_epsg)||l.source_epsg<1||l.source_epsg>999999)||
    new Set(v.layers.map(l=>l.name)).size!==v.layers.length)throw Error('Некорректный список слоёв GeoPackage.');
 return v;
}
export function assetKind(asset:AssetRef):'vector'|'raster'|null{
 if(asset.size_bytes<1)return null;
 if(asset.path.startsWith('data/')&&/\.geojson$/i.test(asset.path)&&asset.size_bytes<=8*1024*1024)return 'vector';
 if(/^(data|images)\//.test(asset.path)&&/\.tiff?$/i.test(asset.path)&&asset.size_bytes<=32*1024*1024)return 'raster';
 return null;
}
export function uploadLimit(filename:string):number{
 return /\.geojson$/i.test(filename)?8*1024*1024:/\.tiff?$/i.test(filename)||isGeoPackage(filename)?32*1024*1024:0;
}
export function assetTitle(asset:AssetRef):string{
 const basename=asset.path.split('/').pop()??asset.path;
 const name=basename.replace(/-[0-9a-f]{16}(?=\.[^.]+$)/,'');
 const revision=basename.match(/-([0-9a-f]{16})(?=\.[^.]+$)/)?.[1];
 return name+' · '+(assetKind(asset)==='vector'?'Вектор':'Снимок')+' · '+(asset.size_bytes/1024/1024).toFixed(2)+' МБ'+(revision?' · '+revision.slice(0,6):'');
}
export function suggestedSourceId(path:string,sources:ProjectSource[]):string{
 const stem=(path.split('/').pop()??'dataset').replace(/-[0-9a-f]{16}(?=\.[^.]+$)/,'').replace(/\.[^.]+$/,'').replace(/[^a-zA-Z0-9_-]/g,'_').slice(0,40)||'dataset';
 let id=stem,i=2;
 while(sources.some(s=>s.id===id))id=stem+'_'+i++;
 return id;
}

export type FlatNode={node:ProjectNode;parent:string|null;depth:number};
export const defaultStyle=():Style=>({fill:[.56,.7,.5,.75],stroke:[.19,.28,.19,1],point:[.24,.39,.2,1],width:1.2,radius:3,generalize:true});
/** A configured layer's global symbol assets are not owned by a new project.
 * Preserve visual styling, but do not inherit unscoped asset identifiers. */
export function stripUnscopedAssets(style:Style):Style {
 const {pattern:_pattern,point_asset:_pointAsset,...safe}=style as Style&{pattern?:unknown;point_asset?:unknown};
 return safe as Style;
}
export const validProjectId=(id:string)=>/^[a-zA-Z0-9_-]{1,80}$/.test(id);
export function flatNodes(nodes:ProjectNode[],parent:string|null=null,depth=0):FlatNode[]{return nodes.flatMap(node=>[{node,parent,depth},...(node.kind==='group'?flatNodes(node.children,node.id,depth+1):[])]);}
export function updateNode(nodes:ProjectNode[],id:string,fn:(node:ProjectNode)=>ProjectNode):ProjectNode[]{return nodes.map(n=>n.id===id?fn(n):n.kind==='group'?{...n,children:updateNode(n.children,id,fn)}:n);}
export function removeNode(nodes:ProjectNode[],id:string):ProjectNode[]{return nodes.filter(n=>n.id!==id).map(n=>n.kind==='group'?{...n,children:removeNode(n.children,id)}:n);}
export function addNode(nodes:ProjectNode[],parent:string|null,node:ProjectNode):ProjectNode[]{if(parent===null)return [...nodes,node];return updateNode(nodes,parent,n=>n.kind==='group'?{...n,children:[...n.children,node]}:n);}
export function moveNode(nodes:ProjectNode[],id:string,parent:string|null):ProjectNode[]{
 const all=flatNodes(nodes),target=all.find(n=>n.node.id===id)?.node;
 if(!target||parent===id||parent!==null&&!all.some(n=>n.node.id===parent&&n.node.kind==='group'))return nodes;
 if(target.kind==='group'&&parent!==null&&flatNodes(target.children).some(n=>n.node.id===parent))return nodes;
 return addNode(removeNode(nodes,id),parent,target);
}
export function bindingFor(source:ProjectSource|undefined,inputs:ActiveInputs|null):{source_id:string;table_id:string}|null{
 if(source?.kind==='catalog')return {source_id:source.source_id,table_id:source.table_id};
 if(source?.kind==='configured'){const l=inputs?.configured.find(l=>l.id===source.layer_id);if(l?.source_id&&l.table_id)return {source_id:l.source_id,table_id:l.table_id};}
 return null;
}
export function nodeBinding(node:ProjectNode|undefined,draft:ProjectDraft,inputs:ActiveInputs|null){
 if(!node)return null;
 const leaves=node.kind==='layer'?[node]:flatNodes(node.children).flatMap(n=>n.node.kind==='layer'?[n.node]:[]);
 if(!leaves.length)return null;
 const bindings=leaves.map(l=>bindingFor(draft.sources.find(s=>s.id===l.source_id),inputs));
 const first=bindings[0];
 return first&&bindings.every(b=>b&&b.source_id===first.source_id&&b.table_id===first.table_id)?first:null;
}
export function configuredLayer(node:Extract<ProjectNode,{kind:'layer'}>,draft:ProjectDraft,inputs:ActiveInputs|null):Layer|undefined{
 const source=draft.sources.find(s=>s.id===node.source_id);
 return source?.kind==='configured'?inputs?.configured.find(l=>l.id===source.layer_id):undefined;
}
type LayerNode=Extract<ProjectNode,{kind:'layer'}>;
/** A configured alias may narrow, never widen, its operator's zoom bounds. */
export function layerZoomBounds(node:LayerNode,draft:ProjectDraft,inputs:ActiveInputs|null):[number,number]|null{
 const source=draft.sources.find(s=>s.id===node.source_id);
 if(!source)return null;
 if(source.kind!=='configured')return [0,22];
 const base=inputs?.configured.find(l=>l.id===source.layer_id);
 return base&&Number.isInteger(base.min_zoom)&&Number.isInteger(base.max_zoom)&&base.min_zoom>=0&&base.max_zoom<=22&&base.min_zoom<=base.max_zoom?[base.min_zoom,base.max_zoom]:null;
}
export function validLayerZoom(node:LayerNode,bounds:[number,number]|null):boolean{
 return !!bounds&&Number.isInteger(node.min_zoom)&&Number.isInteger(node.max_zoom)&&node.min_zoom>=bounds[0]&&node.max_zoom<=bounds[1]&&node.min_zoom<=node.max_zoom;
}
/** The renderer intersects group, leaf, and configured source restrictions. */
export function effectiveScaleRange(id:string,draft:ProjectDraft,inputs:ActiveInputs|null):ScaleRange{
 const flat=flatNodes(draft.nodes),node=flat.find(f=>f.node.id===id);
 if(!node)return {};
 let result:ScaleRange=node.node, parent=node.parent;
 while(parent!==null){const p=flat.find(f=>f.node.id===parent);if(!p)break;result=intersectScaleRanges(result,p.node);parent=p.parent;}
 if(node.node.kind==='layer'){
  const source=draft.sources.find(s=>s.id===(node.node as LayerNode).source_id);
  if(source?.kind==='configured'){const base=inputs?.configured.find(l=>l.id===source.layer_id);if(base)result=intersectScaleRanges(result,base);}
 }
 return result;
}
export function validateProjectTree(draft:ProjectDraft,inputs:ActiveInputs|null):string|null{
 const flat=flatNodes(draft.nodes),sources=new Set(draft.sources.map(s=>s.id));
 if(!draft.title.trim()||new TextEncoder().encode(draft.title).length>256)return 'Введите название проекта.';
 if(flat.length>128||draft.sources.length>128||flat.some(f=>f.depth>=8))return 'Лимит: 128 слоёв/групп, 128 источников, 8 уровней.';
 if(sources.size!==draft.sources.length||draft.sources.some(s=>!validProjectId(s.id)))return 'Идентификаторы источников должны быть уникальными.';
 if(new Set(flat.map(f=>f.node.id)).size!==flat.length||flat.some(f=>!validProjectId(f.node.id)||!f.node.title.trim()))return 'Идентификаторы узлов должны быть уникальными; название обязательно.';
 if(flat.some(f=>f.node.kind==='layer'&&!sources.has(f.node.source_id)))return 'Слой ссылается на отсутствующий источник.';
 if(flat.some(f=>!validScaleRange(f.node)))return 'Масштабы должны быть положительными. Граница приближения должна быть ближе границы отдаления.';
 if(flat.some(f=>f.node.kind==='layer'&&!validLayerZoom(f.node,layerZoomBounds(f.node,draft,inputs))))return 'Масштабы слоя должны быть целыми z0–22, в пределах разрешённого источника и от меньшего к большему.';
 if(flat.some(f=>f.node.kind==='layer'&&f.node.blend_mode!==undefined&&!isBlendMode(f.node.blend_mode)))return 'Недопустимый режим смешивания.';
 if(flat.some(f=>f.node.kind==='layer'&&f.node.hillshade!==undefined&&(configuredLayer(f.node,draft,inputs)?.kind!=='hillshade'||!validHillshadeSettings(f.node.hillshade))))return 'Недопустимые параметры отмывки рельефа.';
 if(flat.some(f=>!!f.node.filter&&!nodeBinding(f.node,draft,inputs)))return 'Фильтр требует одной совместимой таблицы PostGIS для всех слоёв группы.';
 return null;
}
