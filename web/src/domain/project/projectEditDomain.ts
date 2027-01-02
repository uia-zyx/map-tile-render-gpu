import {translate} from "../../i18n";
import {validRasterDisplay} from "../style/rasterDisplayDomain";
import {validHillshadeSettings} from '../style/hillshadeDomain';
import {isBlendMode} from "../style/blendDomain";
import type {ProjectDraft,ProjectNode,ProjectSource,Style,Layer,Catalog,ScaleRange} from '../types';
import {validScaleRange,intersectScaleRanges} from "..";
export type ActiveInputs={configured:Layer[];catalog:Catalog;manual_sql?:boolean};
export type AssetRef={path:string;size_bytes:number};
export type UploadedAsset=AssetRef&{created:boolean;metadata:{kind:'vector';feature_count:number;geometry_type:string;crs:string;imported_from?:{format:'geopackage'|'shapefile_zip'|'flatgeobuf';layer:string;source_crs:string;source_sha256:string}}|{kind:'raster';width:number;height:number;bands:number;bounds_wgs84:number[]}|{kind:'raster_tiles';tile_count:number;min_zoom:number;max_zoom:number;format:string;bounds_wgs84:number[]}};
// These exact messages are a deliberately bounded server contract. Do not
// present arbitrary backend diagnostics or infer elevation from a TIFF name.
export function datasetImportEndpoint(prefix:string,name:string,layer:string|null,demMetres:boolean):string{
 return demMetres?prefix+'/terrain/dem/import?name='+encodeURIComponent(name)+'&units=metres':prefix+'/assets/import?name='+encodeURIComponent(name)+(layer!==null?'&layer='+encodeURIComponent(layer):'');
}
const datasetValidationHints:Readonly<Record<string,string>>={
 'single numeric elevation band: use explicit DEM import and confirm metres':'Один числовой канал. Если это высоты в метрах, отметьте «Загрузить как модель высот (ЦМР)» и повторите загрузку. Для обычного снимка нужен формат Byte.',
 'GeoTIFF imagery requires 1 to 4 Byte bands':'Для обычного GeoTIFF-снимка нужны 1–4 канала типа Byte.',
 'GeoTIFF imagery exceeds 16777216 cells':'Снимок превышает 16 777 216 пикселей. Выберите меньшую область.',
 'GeoTIFF has no embedded coordinate reference system':'В GeoTIFF отсутствует встроенная система координат (CRS). Укажите действительную CRS в исходном ГИС-файле.',
 'GeoTIFF has missing or invalid geotransform':'В GeoTIFF отсутствует корректная географическая привязка.',
 'GeoTIFF extent cannot be mapped to WGS84':'Границы GeoTIFF не удалось преобразовать в WGS84. Проверьте геопривязку и CRS.',
 'not a readable physical GeoTIFF':'Файл не является читаемым GeoTIFF.',
 'GeoTIFF cannot be decoded and reprojected':'Не удалось декодировать или перепроецировать GeoTIFF.',
 'DEM must contain 3x3 to 1000000 cells; prepare smaller local raster':'ЦМР должна содержать от 3 × 3 до 1 000 000 ячеек. Для крупного GeoTIFF/COG выберите меньшую область из настроенного источника рельефа или подготовьте фрагмент в ГИС.',
 'single-band georeferenced GeoTIFF with known CRS required':'ЦМР требует один канал, геопривязку и действительную систему координат (CRS).',
 'DEM elevation must be unscaled numeric metres':'ЦМР должна содержать числовые высоты в метрах без масштаба или смещения.',
 'DEM requires one numeric elevation band in unscaled metres, not ordinary imagery':'Для ЦМР нужен один числовой канал высот в метрах, а не обычный снимок.',
 'unsupported DEM mask; use an explicit nodata value':'Маска ЦМР не поддерживается. Укажите значение NoData (нет данных).',
 'DEM elevations outside supported terrestrial metre range or invalid nodata':'Высоты выходят за допустимый диапазон −12 000…10 000 м или неверно указано NoData.',
 'DEM contains no valid elevation samples':'В ЦМР нет действительных значений высоты.',
 'DEM must cover one bounded local UTM neighborhood':'ЦМР должна покрывать ограниченную область одной зоны UTM.',
 'DEM extent outside configured local UTM neighborhood':'Границы ЦМР выходят за область поддерживаемой зоны UTM.',
 'invalid DEM nodata value':'Неверное значение NoData (нет данных).',
 'not a physical GeoTIFF':'Файл не является читаемым GeoTIFF.',
 'DEM processing failed':'Сервер не смог обработать ЦМР.',
 'terrain processing timed out':'Обработка рельефа заняла слишком много времени. Попробуйте меньшую область.',
};
export function datasetValidationHint(message:unknown):string|undefined{
 return typeof message==='string'&&Object.prototype.hasOwnProperty.call(datasetValidationHints,message)?datasetValidationHints[message]:undefined;
}
export const DATASET_FORMATS='.geojson,.gpkg,.zip,.fgb,.tif,.tiff,.mbtiles';
export const isGeoPackage=(filename:string)=>/\.gpkg$/i.test(filename);
export const requiresVectorLayer=(filename:string)=>/\.(gpkg|zip|fgb)$/i.test(filename);
export type VectorField={name:string;kind:'boolean'|'integer'|'number'|'text'|'unsupported';native_type:string;nullable:boolean};
export type GeoPackageCatalog={layers:{name:string;geometry_type:string;source_epsg:number;fields?:VectorField[]}[];unsupported_layers:number};
export function parseGeoPackageCatalog(value:unknown):GeoPackageCatalog{
 const v=value as GeoPackageCatalog|null;
 if(!v||!Array.isArray(v.layers)||v.layers.length<1||v.layers.length>64||!Number.isInteger(v.unsupported_layers)||v.unsupported_layers<0||v.unsupported_layers+v.layers.length>64||
    v.layers.some(l=>!l||typeof l.name!=='string'||!l.name||new TextEncoder().encode(l.name).length>200||
      typeof l.geometry_type!=='string'||!l.geometry_type||!Number.isInteger(l.source_epsg)||l.source_epsg<1||l.source_epsg>999999||
      (l.fields!==undefined&&(!Array.isArray(l.fields)||l.fields.length>256||l.fields.some(f=>!f||typeof f.name!=='string'||!f.name||new TextEncoder().encode(f.name).length>200||typeof f.native_type!=='string'||f.native_type.length>128||!['boolean','integer','number','text','unsupported'].includes(f.kind)||typeof f.nullable!=='boolean')||new Set(l.fields.map(f=>f.name)).size!==l.fields.length)))||
    new Set(v.layers.map(l=>l.name)).size!==v.layers.length)throw Error(translate('Некорректный список слоёв GeoPackage.'));
 return v;
}

export const isDemPath=(path:string)=>/^images\/dem\/[A-Za-z0-9_-]+-[0-9a-f]{16}\.tif$/i.test(path);
export function assetKind(asset:AssetRef):'vector'|'raster'|'dem'|null{
 if(asset.size_bytes<1)return null;
 if(isDemPath(asset.path)&&asset.size_bytes<=32*1024*1024)return 'dem';
 if(asset.path.startsWith('data/')&&/\.geojson$/i.test(asset.path)&&asset.size_bytes<=8*1024*1024)return 'vector';
 if(/^(data|images)\//.test(asset.path)&&/\.tiff?$/i.test(asset.path)&&asset.size_bytes<=32*1024*1024)return 'raster';
 if(asset.path.startsWith('images/uploads/')&&/\.mbtiles$/i.test(asset.path)&&asset.size_bytes<=32*1024*1024)return 'raster';
 return null;
}
export function uploadLimit(filename:string):number{
 return /\.geojson$/i.test(filename)?8*1024*1024:/\.(tiff?|mbtiles)$/i.test(filename)||requiresVectorLayer(filename)?32*1024*1024:0;
}
export function assetTitle(asset:AssetRef):string{
 const basename=asset.path.split('/').pop()??asset.path;
 const name=basename.replace(/-[0-9a-f]{16}(?=\.[^.]+$)/,'');
 const revision=basename.match(/-([0-9a-f]{16})(?=\.[^.]+$)/)?.[1];
 return name+' · '+(assetKind(asset)==='vector'?translate('Вектор'):assetKind(asset)==='dem'?translate('ЦМР'):/\.mbtiles$/i.test(asset.path)?translate('Растровые тайлы'):translate('Снимок'))+' · '+(asset.size_bytes/1024/1024).toFixed(2) +translate(' МБ')+(revision?' · '+revision.slice(0,6):'');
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
export type NodeDrop='before'|'after'|'inside';
/** Move a whole node relative to a target without cloning data or cycles. */
export function moveNodeRelative(nodes:ProjectNode[],sourceId:string,targetId:string,position:NodeDrop):ProjectNode[]{
 if(sourceId===targetId)return nodes;
 const all=flatNodes(nodes),source=all.find(f=>f.node.id===sourceId),target=all.find(f=>f.node.id===targetId);
 if(!source||!target||source.node.kind==='group'&&flatNodes(source.node.children).some(f=>f.node.id===targetId))return nodes;
 if(position==='inside'&&target.node.kind!=='group')return nodes;
 const parent=position==='inside'?targetId:target.parent;
 if(parent===sourceId)return nodes;
 const removed=removeNode(nodes,sourceId);
 if(position==='inside')return addNode(removed,parent,source.node);
 function insert(list:ProjectNode[]):ProjectNode[]{
  const index=list.findIndex(n=>n.id===targetId);
  if(index>=0){const next=[...list];next.splice(index+(position==='after'?1:0),0,source!.node);return next;}
  return list.map(n=>n.kind==='group'?{...n,children:insert(n.children)}:n);
 }
 return insert(removed);
}
/** New editing IDs are stable and independent from display names. */
export function newNodeId(nodes:ProjectNode[],prefix:'group'|'layer'='layer'):string{
 const used=new Set(flatNodes(nodes).map(n=>n.node.id));let id=prefix,i=2;
 while(used.has(id))id=prefix+'-'+i++;
 return id;
}
/** Clone a subtree without copying or deleting underlying datasets. Internal
 * spatial mask references follow their cloned peer, external references stay. */
export function duplicateNode(nodes:ProjectNode[],id:string):{nodes:ProjectNode[];id:string}|null{
 const all=flatNodes(nodes),found=all.find(f=>f.node.id===id);if(!found)return null;
 const used=new Set(all.map(f=>f.node.id)),ids=new Map<string,string>();
 for(const {node} of flatNodes([found.node])){
  const stem=node.id.slice(0,68)+'-copy';let next=stem,i=2;
  while(used.has(next))next=stem+'-'+i++;
  used.add(next);ids.set(node.id,next);
 }
 const clone=(node:ProjectNode):ProjectNode=>{
  const copy=structuredClone(node),nextId=ids.get(node.id)!;
  if(copy.kind==='group')return {...copy,id:nextId,children:copy.children.map(clone)};
  const mask=copy.style.spatial_mask;
  if(mask)copy.style.spatial_mask={...mask,sources:mask.sources.map(s=>({...s,layer_id:ids.get(s.layer_id)??s.layer_id}))};
  const {style_ref:_,...leaf}=copy;
  return {...leaf,id:nextId};
 };
 const copy=clone(found.node);copy.title=copy.title +translate(' — копия');
 return {nodes:addNode(nodes,found.parent,copy),id:copy.id};
}
export function bindingFor(source:ProjectSource|undefined,inputs:ActiveInputs|null):{source_id:string;table_id:string}|null{
 if(source?.kind==='catalog')return {source_id:source.source_id,table_id:source.table_id};
 if(source?.kind==='configured'){const l=inputs?.configured.find(l=>l.id===source.layer_id);if(l?.source_id&&l.table_id)return {source_id:l.source_id,table_id:l.table_id};}
 return null;
}
/** Source inherited by a new/moved descendant, including nested regular folders. */
export function querySourceForParent(nodes:ProjectNode[],parent:string|null):string|undefined{
 const flat=flatNodes(nodes);for(let id=parent;id!==null;){const entry=flat.find(e=>e.node.id===id);if(!entry)return undefined;if(entry.node.kind==='group'&&entry.node.query_source_id)return entry.node.query_source_id;id=entry.parent;}
 return undefined;
}
/** Enforce the same explicit alias, not merely a coincidentally identical table. */
export function queryGroupTreeError(nodes:ProjectNode[]):string|null{
 function visit(list:ProjectNode[],source?:string):string|null{
  for(const node of list){if(node.kind==='group'){
   if(source&&node.query_source_id)return 'Группы запросов нельзя вкладывать друг в друга.';
   const error=visit(node.children,node.query_source_id??source);if(error)return error;
  }else if(source&&node.source_id!==source)return 'Все слои группы запроса должны использовать её источник.';}
  return null;
 }
 return visit(nodes);
}
export function nodeBinding(node:ProjectNode|undefined,draft:ProjectDraft,inputs:ActiveInputs|null){
 if(!node)return null;
 if(node.kind==='group'){const entry=flatNodes(draft.nodes).find(f=>f.node.id===node.id),source=node.query_source_id??querySourceForParent(draft.nodes,entry?.parent??null);if(source)return bindingFor(draft.sources.find(s=>s.id===source),inputs);}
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
export function projectLayerIsHillshade(node:LayerNode,draft:ProjectDraft,inputs:ActiveInputs|null){const source=draft.sources.find(s=>s.id===node.source_id);return source?.kind==='asset'&&(!!source.elevation||isDemPath(source.path))||configuredLayer(node,draft,inputs)?.kind==='hillshade';}
export function projectLayerIsRaster(node:LayerNode,draft:ProjectDraft,inputs:ActiveInputs|null){const source=draft.sources.find(s=>s.id===node.source_id);return !!source&&(source.kind==='asset'&&!source.elevation&&!source.vector_layer&&!isDemPath(source.path)&&/\.(tiff?|mbtiles)$/i.test(source.path)||configuredLayer(node,draft,inputs)?.kind==='raster');}
/** A configured alias may narrow, never widen, its operator's zoom bounds. */
export function layerZoomBounds(node:LayerNode,draft:ProjectDraft,inputs:ActiveInputs|null):[number,number]|null{
 const source=draft.sources.find(s=>s.id===node.source_id);
 if(!source)return null;
 if(source.kind!=='configured')return [0,22];
 const base=inputs?.configured.find(l=>l.id===source.layer_id);
 const range=base?.project_zoom_bounds??(base?[base.min_zoom,base.max_zoom]:null);
 return range&&Number.isInteger(range[0])&&Number.isInteger(range[1])&&range[0]>=0&&range[1]<=22&&range[0]<=range[1]?[range[0],range[1]]:null;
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
  if(source?.kind==='configured'){const base=inputs?.configured.find(l=>l.id===source.layer_id);if(base&&!base.project_zoom_editable)result=intersectScaleRanges(result,base);}
 }
 return result;
}
export function effectiveZoomRange(id:string,draft:ProjectDraft):[number,number]{
 const flat=flatNodes(draft.nodes);let lo=0,hi=22;
 for(let current=flat.find(e=>e.node.id===id);current;current=flat.find(e=>e.node.id===current?.parent)){
  lo=Math.max(lo,current.node.min_zoom??0);hi=Math.min(hi,current.node.max_zoom??22);
 }
 return [lo,hi];
}
export function validateProjectTree(draft:ProjectDraft,inputs:ActiveInputs|null):string|null{
 const flat=flatNodes(draft.nodes),sources=new Set(draft.sources.map(s=>s.id));
 if(!draft.title.trim()||new TextEncoder().encode(draft.title).length>256)return 'Введите название проекта.';
 if(flat.length>128||draft.sources.length>128||flat.some(f=>f.depth>=8))return 'Лимит: 128 слоёв/групп, 128 источников, 8 уровней.';
 if(sources.size!==draft.sources.length||draft.sources.some(s=>!validProjectId(s.id)))return 'Идентификаторы источников должны быть уникальными.';
 if(new Set(flat.map(f=>f.node.id)).size!==flat.length||flat.some(f=>!validProjectId(f.node.id)||!f.node.title.trim()))return 'Идентификаторы узлов должны быть уникальными; название обязательно.';
 if(flat.some(f=>f.node.kind==='layer'&&!sources.has(f.node.source_id)))return 'Слой ссылается на отсутствующий источник.';
 const groupError=queryGroupTreeError(draft.nodes);if(groupError)return groupError;
 if(flat.some(f=>f.node.kind==='group'&&f.node.query_source_id&&!bindingFor(draft.sources.find(s=>s.id===(f.node.kind==='group'?f.node.query_source_id:undefined)),inputs)))return 'Группе запроса нужен источник PostGIS из каталога.';
 if(flat.some(f=>!validScaleRange(f.node)))return 'Масштабы должны быть положительными. Граница приближения должна быть ближе границы отдаления.';
 if(flat.some(f=>f.node.kind==='group'&&(!Number.isInteger(f.node.min_zoom??0)||!Number.isInteger(f.node.max_zoom??22)||(f.node.min_zoom??0)<0||(f.node.max_zoom??22)>22||(f.node.min_zoom??0)>(f.node.max_zoom??22))))return 'Масштабы группы должны быть целыми z0–22 и от меньшего к большему.';
 if(flat.some(f=>f.node.kind==='layer'&&!validLayerZoom(f.node,layerZoomBounds(f.node,draft,inputs))))return 'Масштабы слоя должны быть целыми z0–22, в пределах разрешённого источника и от меньшего к большему.';
 if(flat.some(f=>f.node.kind==='layer'&&f.node.blend_mode!==undefined&&!isBlendMode(f.node.blend_mode)))return 'Недопустимый режим смешивания.';
 if(flat.some(f=>f.node.kind==='layer'&&f.node.hillshade!==undefined&&(!projectLayerIsHillshade(f.node,draft,inputs)||!validHillshadeSettings(f.node.hillshade))))return 'Недопустимые параметры отмывки рельефа.';
 if(flat.some(f=>f.node.kind==='layer'&&f.node.raster_display!==undefined&&(!projectLayerIsRaster(f.node,draft,inputs)||!validRasterDisplay(f.node.raster_display))))return 'Недопустимые параметры изображения.';
 if(flat.some(f=>{
  if(!f.node.filter||nodeBinding(f.node,draft,inputs))return false;
  const source=f.node.kind==='layer'?draft.sources.find(s=>s.id===(f.node as LayerNode).source_id):undefined;
  // A saved native vector filter is validated by the server's declared field
  // contract, not by PostGIS column metadata. Preserve it in unrelated edits.
  return !(source?.kind==='asset'&&source.vector_layer);
 }))return 'Фильтр требует одной совместимой таблицы PostGIS для всех слоёв группы.';
 return null;
}
