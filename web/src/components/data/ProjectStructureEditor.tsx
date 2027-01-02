import {StudioButton} from "../layout/StudioGlassControls";
import {useTranslation,translateIssue} from "../../i18n";
import {useEffect,useLayoutEffect,useRef,useState,type RefObject} from 'react';
import {Database,Layers3,Trash2,X,ChevronUp,ChevronDown,Upload,FolderOpen,Plus,File,Search,ChevronLeft,ChevronRight,ChevronDown as Expand} from 'lucide-react';
import {CogPreparation} from './CogPreparation';
import {StoreExplorer,type StoreFile,type PreparedPbf,type StoreNavigation,type ArchiveLayer} from './StoreExplorer';
import {CatalogFieldBrowser} from './CatalogFieldBrowser';
import {groupProjectSources,sourceGroupMatches,type SourceGroup} from '../../domain/project/sourceGroups';
import {CompositionOptions} from '../styles/CompositionOptions';
import {HillshadeOptions} from '../styles/HillshadeOptions';
import {RasterDisplayOptions} from '../styles/RasterDisplayOptions';
import {defaultRasterDisplay} from '../../domain/style/rasterDisplayDomain';
import {projectLayerIsRaster} from '../../domain/project/projectEditDomain';
import {FilterTreeBuilder} from '../styles/FilterTreeBuilder';
import {buildFilter,filterError,filterSummary,newCondition,restoreFilter,type FilterColumn,type FilterDraft} from '../../domain/data/filterDomain';
import type {DemAsset} from '../../domain/project/projectTerrainDomain';
import {datasetImportEndpoint,datasetValidationHint} from '../../domain/project/projectEditDomain';
import {defaultHillshadeSettings} from '../../domain/style/hillshadeDomain';
import {getJson} from '../../api/client';
import {manualAlias,normalizedManualSql} from '../../domain/data/manualQueryDomain';
import {normalizeStyle} from '../../domain';
import {ProjectVisibilityOptions} from '../styles/ProjectVisibilityOptions';
import type {VisibilityPatch} from '../../domain/style/visibilityDomain';
import {moveProjectSibling} from '../../domain/project/projectDomain';
import {addNode,defaultStyle,flatNodes,moveNode,nodeBinding,bindingFor,querySourceForParent,queryGroupTreeError,removeNode,duplicateNode,newNodeId,stripUnscopedAssets,updateNode,validProjectId,validateProjectTree,layerZoomBounds,effectiveZoomRange,effectiveScaleRange,configuredLayer,assetKind,assetTitle,isDemPath,projectLayerIsHillshade,uploadLimit,suggestedSourceId,DATASET_FORMATS,isGeoPackage,requiresVectorLayer,parseGeoPackageCatalog,type GeoPackageCatalog,type UploadedAsset,type ActiveInputs,type AssetRef} from '../../domain/project/projectEditDomain';
import type {ProjectDraft,ProjectNode,ProjectSource,Style,SharedDem} from '../../domain/types';
export type StructureIntent={kind:'group'|'layer';parent:string|null}|{kind:'edit';id:string;focus?:'filter'|'properties'};
type Props={storeNavigation?:RefObject<StoreNavigation|null>;connectionPick?:{kind:'catalog'|'configured'|'asset';choice:string;table?:string;asset?:AssetRef}|null;onPickConsumed?:()=>void;onVectorOptimize?:(sourceId:string)=>void;onOpenLayer?:(layerId:string)=>void;readOnly?:boolean;prefix:string;zoom:number;initial:ProjectDraft;mode:'data'|'node';intent?:StructureIntent;onClose:()=>void;onApply:(draft:ProjectDraft)=>Promise<void>;onDirty?:(dirty:boolean)=>void};
type Meta={columns:FilterColumn[];schema?:string;table?:string;geometry_type?:string;srid?:number;geometry_column?:string};
export function ProjectStructureEditor(p:Props){
 const {t,language,setLanguage}=useTranslation();
 const ref=useRef<HTMLDialogElement>(null),[draft,setDraft]=useState<ProjectDraft>(p.initial),[baseline,setBaseline]=useState<ProjectDraft>(p.initial),[inputs,setInputs]=useState<ActiveInputs|null>(null),[assets,setAssets]=useState<AssetRef[]>([]),[loadError,setLoadError]=useState(''),[error,setError]=useState(''),[busy,setBusy]=useState(false);
 const [sourceKind,setSourceKind]=useState<ProjectSource['kind']>('configured'),[sourceId,setSourceId]=useState(''),[choice,setChoice]=useState(''),[table,setTable]=useState(''),[nodeKind]=useState<ProjectNode['kind']>(p.intent?.kind==='group'?'group':'layer'),[nodeTitle,setNodeTitle]=useState(''),[nodeSource,setNodeSource]=useState(''),[parent,setParent]=useState(p.intent&&p.intent.kind!=='edit'?p.intent.parent??'':''),[selected]=useState(p.intent?.kind==='edit'?p.intent.id:'');
 const [uploadFile,setUploadFile]=useState<File|null>(null),[uploadBusy,setUploadBusy]=useState(false),[uploadMessage,setUploadMessage]=useState<UploadedAsset|DemAsset|null>(null),[uploadError,setUploadError]=useState(''),fileInput=useRef<HTMLInputElement>(null);
 const [gpkgCatalog,setGpkgCatalog]=useState<GeoPackageCatalog|null>(null),[gpkgLayer,setGpkgLayer]=useState('');
 const [demMetres,setDemMetres]=useState(false);
 const tiff=!!uploadFile&&/\.tiff?$/i.test(uploadFile.name);
 const gpkg=!!uploadFile&&requiresVectorLayer(uploadFile.name);
 const [vectorFieldSearch,setVectorFieldSearch]=useState('');
 const inspectedFields=gpkgCatalog?.layers.find(l=>l.name===gpkgLayer)?.fields??[];
 const validUpload=!!uploadFile&&uploadFile.size>0&&uploadFile.size<=uploadLimit(uploadFile.name);
 const [advanced,setAdvanced]=useState(()=>{try{return sessionStorage.getItem("rustmap.data.advanced:"+p.prefix)==="1";}catch{return false;}});
 const [sourceSearch,setSourceSearch]=useState(''),[sourcePage,setSourcePage]=useState(0),[filePage,setFilePage]=useState(0);
 const [dataSource,setDataSource]=useState(''),sourceAliasInput=useRef<HTMLInputElement>(null),sourcePicker=useRef<HTMLSelectElement>(null),[sourceNotice,setSourceNotice]=useState('');
 const [queryMode,setQueryMode]=useState<'visual'|'manual'>('visual'),[manualSql,setManualSql]=useState(''),[manualResult,setManualResult]=useState<{filter:unknown;template:{sql:string};executed:false}|null>(null),[manualBusy,setManualBusy]=useState(false),[manualEdited,setManualEdited]=useState(false),[manualError,setManualError]=useState(''),manualRequest=useRef<AbortController|null>(null);
 const [metadata,setMetadata]=useState<{path:string;data:Meta}|null>(null),[metaError,setMetaError]=useState(''),[filterDraft,setFilterDraft]=useState<FilterDraft|null>(null),[filterOwner,setFilterOwner]=useState(''),[restoreError,setRestoreError]=useState(''),[filterBaseline,setFilterBaseline]=useState('');
 useEffect(()=>{if(p.mode!=='node')return;const dialog=ref.current;dialog?.showModal();dialog?.focus({preventScroll:true});return()=>dialog?.close();},[p.mode]);
 // Catalog refresh after a successful save may materialize resolved styles
 // after the editor mounts. Rebase a pristine draft atomically; never treat
 // server normalization as user editing or overwrite actual unsaved changes.
 const initialKey=JSON.stringify(p.initial),baselineKey=JSON.stringify(baseline),dirty=JSON.stringify(draft)!==baselineKey;
 useEffect(()=>{if(!dirty&&initialKey!==baselineKey){setBaseline(p.initial);setDraft(p.initial);}},[dirty,initialKey,baselineKey]);
 useLayoutEffect(()=>{p.onDirty?.(dirty);return()=>p.onDirty?.(false);},[dirty,p.onDirty]);
 useEffect(()=>{const ctrl=new AbortController();Promise.all([getJson<ActiveInputs>(p.prefix+'/available-sources',ctrl.signal),getJson<{assets:AssetRef[]}>(p.prefix+'/assets',ctrl.signal)]).then(([a,b])=>{if(!ctrl.signal.aborted){setInputs(a);setAssets(b.assets.filter(x=>assetKind(x)!==null));}}).catch(e=>{if(!ctrl.signal.aborted)setLoadError("Источники недоступны: "+e.message)});return()=>ctrl.abort();},[p.prefix]);
 useEffect(()=>{const pick=p.connectionPick;if(p.mode!=='data'||!pick||!inputs)return;
 setAdvanced(true);
 if(pick.kind==='asset'){if(pick.asset&&pick.asset.path===pick.choice&&assetKind(pick.asset)){const item=pick.asset;setAssets(previous=>[...previous.filter(a=>a.path!==item.path),item].sort((a,b)=>a.path.localeCompare(b.path)));chooseAsset(item.path);}p.onPickConsumed?.();return;}
 const valid=pick.kind==='catalog'?inputs.catalog.sources.some(s=>s.id===pick.choice&&s.tables.some(t=>t.id===pick.table)):inputs.configured.some(l=>l.id===pick.choice);
 if(valid){setSourceKind(pick.kind);setChoice(pick.choice);setTable(pick.table??'');setSourceId(suggestedSourceId(pick.table?pick.choice+'-'+pick.table:pick.choice,draft.sources));requestAnimationFrame(()=>sourceAliasInput.current?.focus());}
 p.onPickConsumed?.();
 },[inputs,p.connectionPick]);
 const visibleSources=draft.sources.filter(s=>s.kind!=='drawing'||!s.host_layer_id);
 const flat=flatNodes(draft.nodes),groups=flat.filter(f=>f.node.kind==='group'),current=flat.find(f=>f.node.id===selected),sourceInfo=draft.sources.find(s=>s.id===dataSource),binding=p.mode==='data'?bindingFor(sourceInfo,inputs):nodeBinding(current?.node,draft,inputs),bindingPath=binding?p.prefix+'/catalog/'+encodeURIComponent(binding.source_id)+'/'+encodeURIComponent(binding.table_id):'';
 const inheritedSource=querySourceForParent(draft.nodes,parent||null);
 const ownQuery=current?.node.kind==='group'?current.node.query_source_id:undefined;
 const inheritedCurrent=querySourceForParent(draft.nodes,current?.parent??null);
 const querySources=visibleSources.filter(s=>bindingFor(s,inputs));
 const effectiveNodeSource=inheritedSource||nodeSource;
 const meta=metadata?.path===bindingPath?metadata.data:null;
 const sqlAlias=manualAlias(current?.node,draft),manualAvailable=!!inputs?.manual_sql&&!!sqlAlias&&!!binding&&!!meta?.schema&&!!meta?.table;
 useEffect(()=>{setQueryMode('visual');setManualSql('');setManualResult(null);setManualEdited(false);setManualError('');setManualBusy(false);return()=>{manualRequest.current?.abort();manualRequest.current=null;}},[selected,bindingPath]);
 function openManual(){
  if(!manualAvailable||!meta?.schema||!meta.table)return;
  try{let filter=current?.node.filter;
   if(filterEdited&&currentFilter){if(conditionError){if(!window.confirm(t("Отменить несохранённые изменения?")))return;setFilterDraft(JSON.parse(filterBaseline));}else filter=buildFilter(currentFilter,meta.columns);}
   setManualSql(normalizedManualSql(meta.schema,meta.table,filter));setQueryMode('manual');setManualResult(null);setManualEdited(false);setManualError('');}
  catch(e){setManualError(e instanceof Error?e.message:'Сохранённое условие недоступно для редактирования.');}
 }
 async function validateManual(){
  if(!manualAvailable||!manualSql.trim()||manualBusy)return;
  manualRequest.current?.abort();const ctrl=new AbortController();manualRequest.current=ctrl;setManualBusy(true);setManualError('');setManualResult(null);
  try{
   const response=await fetch(p.prefix+'/manual-query/validate',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({source_alias:sqlAlias,sql:manualSql}),signal:ctrl.signal});
   const data=await response.json();if(!response.ok)throw Error(data.error??'SQL-WHERE не прошёл проверку.');
   if(data.executed!==false||typeof data.template?.sql!=='string')throw Error('SQL-WHERE не прошёл проверку.');
   if(data.filter!==null)restoreFilter(data.filter);
   if(!ctrl.signal.aborted&&manualRequest.current===ctrl)setManualResult(data);
  }catch(e){if(!ctrl.signal.aborted&&manualRequest.current===ctrl)setManualError(e instanceof Error?e.message:'SQL-WHERE не прошёл проверку.');}
  finally{if(manualRequest.current===ctrl){manualRequest.current=null;setManualBusy(false);}}
 }
 function applyManual(){
  if(!manualResult||!current||!manualAvailable)return;
  void apply({...draft,nodes:updateNode(draft.nodes,current.node.id,n=>{const {filter:_,...rest}=n;return manualResult.filter==null?rest as ProjectNode:{...rest,filter:manualResult.filter};})});
 }

 useEffect(()=>{setMetadata(null);setMetaError('');if(!bindingPath)return;const ctrl=new AbortController();getJson<Meta>(bindingPath,ctrl.signal).then(m=>{if(!ctrl.signal.aborted){if(!Array.isArray(m.columns))throw Error("Некорректные метаданные");setMetadata({path:bindingPath,data:m});}}).catch(e=>{if(!ctrl.signal.aborted)setMetaError("Метаданные таблицы недоступны: "+e.message)});return()=>ctrl.abort();},[bindingPath]);
 useEffect(()=>{setFilterOwner(current?.node.id??'');setFilterDraft(null);setFilterBaseline('');setRestoreError('');if(!current||!meta||!bindingPath)return;try{const initial=current.node.filter==null?newCondition(meta.columns):restoreFilter(current.node.filter);setFilterDraft(initial);setFilterBaseline(JSON.stringify(initial));}catch(e){setRestoreError(e instanceof Error?e.message:"Сохранённое условие недоступно для редактирования.");}},[current?.node.id,current?.node.filter,meta,bindingPath]);
 const selectedArchive=sourceKind==='configured'?inputs?.configured.find(l=>l.id===choice&&l.external_mbtiles):undefined;
 const availableTable=inputs?.catalog.sources.find(s=>s.id===choice)?.tables??[],sourceTaken=draft.sources.some(s=>s.id===sourceId);
 const nodeId=newNodeId(draft.nodes,nodeKind),creating=p.mode==='node'&&p.intent?.kind!=='edit',filterOnly=p.intent?.kind==='edit'&&p.intent.focus==='filter';
 const currentFilter=filterOwner===current?.node.id?filterDraft:null;
 const conditionError=currentFilter&&meta?filterError(currentFilter,meta.columns):'';
 const filterEdited=!!currentFilter&&!!filterBaseline&&JSON.stringify(currentFilter)!==filterBaseline;
 const inherited:Array<{title:string;filter:unknown}>=[];for(let parentId=current?.parent;parentId;){const ancestor=flat.find(f=>f.node.id===parentId);if(!ancestor)break;if(ancestor.node.filter!=null)inherited.unshift({title:ancestor.node.title,filter:ancestor.node.filter});parentId=ancestor.parent;}

 function uploadIssue(status:number){
  const messages:Record<number,string>={422:"ЦМР не прошла проверку. Проверьте высоты, NoData, CRS и размер.",400:"Файл не прошёл проверку. Проверьте выбранный слой, геометрию, координатную систему, каналы и размеры снимка.",404:"Проект не найден.",408:"Время загрузки истекло.",409:"Достигнут лимит файлов проекта или обнаружен конфликт. Данные не перезаписаны.",413:"Файл слишком большой.",415:"Допустимы GeoJSON, GeoPackage, Shapefile ZIP, FlatGeobuf, GeoTIFF и растровый MBTiles.",429:"Импорт занят. Повторите позже."};
  return messages[status]??("Не удалось загрузить файл · HTTP "+status);
 }
 async function inspectGeoPackage(){
  if(!uploadFile||!gpkg||!validUpload||uploadBusy)return;
  setUploadBusy(true);setUploadError('');setUploadMessage(null);setGpkgCatalog(null);setGpkgLayer('');setVectorFieldSearch('');
  try{
   const res=await fetch(p.prefix+'/assets/inspect?name='+encodeURIComponent(uploadFile.name),{method:'POST',headers:{'Content-Type':'application/octet-stream'},body:uploadFile});
   if(!res.ok)throw Error(uploadIssue(res.status));
   const catalog=parseGeoPackageCatalog(await res.json());setGpkgCatalog(catalog);
   setGpkgLayer(catalog.layers.length===1?catalog.layers[0].name:'');
  }catch(e){setUploadError(e instanceof Error?e.message:"Не удалось определить векторные слои");}
  finally{setUploadBusy(false);}
 }
 async function uploadDataset(){
  if(!uploadFile||uploadBusy||!validUpload||gpkg&&!gpkgCatalog?.layers.some(l=>l.name===gpkgLayer))return;
  setUploadBusy(true);setUploadError('');setUploadMessage(null);
  try{
   const asDem=tiff&&demMetres;
   const res=await fetch(datasetImportEndpoint(p.prefix,uploadFile.name,gpkg?gpkgLayer:null,asDem),{method:'POST',headers:{'Content-Type':'application/octet-stream'},body:uploadFile});
   if(!res.ok){const result=await res.json().catch(()=>null);throw Error(datasetValidationHint(result?.error)??uploadIssue(res.status));}
   const item:UploadedAsset|DemAsset=await res.json();
   const kind=assetKind(item);
   if(!kind||!item.metadata||(asDem?(kind!=='dem'||item.metadata.kind!=='dem'):item.metadata.kind==='dem'))throw Error("Некорректный ответ сервера");
   setAssets(previous=>[...previous.filter(a=>a.path!==item.path),item].sort((a,b)=>a.path.localeCompare(b.path)));
   setSourceKind('asset');setChoice(item.path);setSourceId(suggestedSourceId(item.path,draft.sources));setTable('');
   setUploadMessage(item);
   if(!gpkg){setUploadFile(null);setDemMetres(false);if(fileInput.current)fileInput.current.value='';}
  }catch(e){setUploadError(e instanceof Error?e.message:"Не удалось загрузить файл");}
  finally{setUploadBusy(false);}
 }
 function addSource(){
  if(!inputs||sourceTaken||uploadBusy||!validProjectId(sourceId))return;let source:ProjectSource|undefined;
  if(sourceKind==='configured'&&inputs.configured.some(l=>l.id===choice))source={kind:'configured',id:sourceId,layer_id:choice};
  if(sourceKind==='catalog'&&availableTable.some(t=>t.id===table))source={kind:'catalog',id:sourceId,source_id:choice,table_id:table};
  if(sourceKind==='asset'&&assets.some(a=>a.path===choice))source={kind:'asset',id:sourceId,path:choice};
  if(!source)return;
  setDraft(d=>({...d,sources:[...d.sources,source!]}));setNodeSource(sourceId);setDataSource(sourceId);setSourceSearch('');setSourcePage(Math.max(0,Math.floor(groupProjectSources([...draft.sources,source],inputs,draft.nodes).filter(g=>g.kind!=='generated').findIndex(g=>g.aliases.some(a=>a.id===sourceId))/6)));setSourceId('');setError('');
 }
 function layerNode(source:ProjectSource,title:string,id:string):ProjectNode{
   const base=source.kind==='configured'?inputs?.configured.find(l=>l.id===source.layer_id):undefined;
   return {kind:'layer',id,title,source_id:source.id,style:stripUnscopedAssets(normalizeStyle(base?.style)??defaultStyle()),visible:base?.external_mbtiles?true:base?.visible??true,opacity:base?.opacity??1,blend_mode:base?.blend_mode??"normal",min_zoom:base?.min_zoom??0,max_zoom:base?.max_zoom??22,min_scale_denominator:base?.min_scale_denominator,max_scale_denominator:base?.max_scale_denominator,...(source.kind==='asset'&&(source.elevation||isDemPath(source.path))?{hillshade:defaultHillshadeSettings(),blend_mode:'soft-light' as const,opacity:.65}:{})};
 }
 function addSourceLayer(source:ProjectSource){
   if(source.kind==='drawing'&&source.host_layer_id)return;
   if(!inputs||busy||uploadBusy||flat.length>=128)return;
   const title=Array.from(sourceLabel(source)).slice(0,100);while(new TextEncoder().encode(title.join('')).length>256)title.pop();
   setDraft(d=>flatNodes(d.nodes).length>=128?d:({...d,nodes:addNode(d.nodes,null,layerNode(source,title.join('')||source.id,newNodeId(d.nodes,'layer')))}));
   setSourceNotice('Слой добавлен в черновик. Сохраните данные.');setError('');
 }
 function addExplorerLayer(asset:StoreFile,archiveLayer?:ArchiveLayer){
  if(!inputs||busy||uploadBusy||p.readOnly||!asset.ready||asset.import_required||flat.length>=128)return;
  const previous=draft.sources.find(s=>s.kind==='asset'&&s.path===asset.path&&!s.elevation&&s.vector_layer===archiveLayer?.id);
  if(!previous&&draft.sources.length>=128){setError('Лимит: 128 слоёв/групп, 128 источников, 8 уровней.');return;}
  if(previous&&flat.some(f=>f.node.kind==='layer'&&f.node.source_id===previous.id))return;
  const source:ProjectSource=previous??{kind:'asset',id:suggestedSourceId(asset.path,draft.sources),path:asset.path,...(archiveLayer?{vector_layer:archiveLayer.id}:{})};
  const name=Array.from(archiveLayer?asset.name+' · '+archiveLayer.id:asset.name.replace(/\.[^.]+$/,'')).slice(0,100);while(new TextEncoder().encode(name.join('')).length>256)name.pop();
  const next={...draft,sources:previous?draft.sources:[...draft.sources,source],nodes:addNode(draft.nodes,null,{...layerNode(source,name.join('')||source.id,newNodeId(draft.nodes,'layer')),...(archiveLayer?{min_zoom:archiveLayer.min_zoom,max_zoom:archiveLayer.max_zoom,style:{...defaultStyle(),generalize:false}}:{})})};
  if(dirty){setDraft(next);setSourceNotice('Слой добавлен в черновик. Сохраните данные.');return;}
  void apply(next);
 }
 function assignSharedTerrain(value:SharedDem|null,addHillshade=false){
  if(!inputs||busy||uploadBusy||p.readOnly)return;
  let next={...draft,shared_dem:value};
  if(value&&addHillshade){
   const previous=draft.sources.find((s):s is Extract<ProjectSource,{kind:'asset'}>=>s.kind==='asset'&&s.path===value.path&&!!s.elevation);
   const source:ProjectSource=previous?{...previous,elevation:value}:{kind:'asset',id:suggestedSourceId(value.path,draft.sources),path:value.path,elevation:value};
   const hasLayer=flat.some(f=>f.node.kind==='layer'&&f.node.source_id===source.id);
   if((!previous&&draft.sources.length>=128)||(!hasLayer&&flat.length>=128)){setError('Лимит: 128 слоёв/групп, 128 источников, 8 уровней.');return;}
   next={...next,sources:previous?draft.sources.map(s=>s.id===source.id?source:s):[...draft.sources,source],nodes:hasLayer?draft.nodes:addNode(draft.nodes,null,layerNode(source,t('Отмывка рельефа'),newNodeId(draft.nodes,'layer')))};
  }
  if(dirty){setDraft(next);setSourceNotice('Рельеф выбран в черновике. Сохраните данные.');return;}
  void apply(next);
 }
 function addPreparedPbf(prepared:PreparedPbf){
  if(!inputs||busy||uploadBusy||p.readOnly)return;
  let next={...draft,sources:[...draft.sources],nodes:[...draft.nodes]};let added=0;
  for(const table of prepared.tables){
   const actual=inputs.catalog.sources.find(s=>s.id===table.source_id)?.tables.find(t=>t.id===table.table_id);
   if(!actual){setError('Импортированные таблицы отсутствуют в каталоге проекта. Обновите источники.');return;}
   const previous=next.sources.find(s=>s.kind==='catalog'&&s.source_id===table.source_id&&s.table_id===table.table_id);
   if(previous&&flatNodes(next.nodes).some(f=>f.node.kind==='layer'&&f.node.source_id===previous.id))continue;
   if(flatNodes(next.nodes).length>=128||!previous&&next.sources.length>=128){setError('Лимит: 128 слоёв/групп, 128 источников, 8 уровней.');return;}
   const source:ProjectSource=previous??{kind:'catalog',id:suggestedSourceId(table.source_id+'-'+table.table_id,next.sources),source_id:table.source_id,table_id:table.table_id};
   if(!previous)next.sources.push(source);
   const name=table.table_id==='areas'?t('Полигоны'):table.table_id==='lines'?t('Линии'):table.table_id==='points'?t('Точки'):actual.table;
   next.nodes=addNode(next.nodes,null,layerNode(source,name,newNodeId(next.nodes,'layer')));added++;
  }
  if(!added){setSourceNotice('Импортированные слои уже подключены.');return;}
  if(dirty){setDraft(next);setSourceNotice('Слой добавлен в черновик. Сохраните данные.');return;}
  void apply(next);
 }
 function addLayer(){
  if(!nodeTitle.trim()||parent&&!groups.some(g=>g.node.id===parent))return;let node:ProjectNode;
  if(nodeKind==='group')node={kind:'group',id:nodeId,title:nodeTitle.trim(),children:[],...(!inheritedSource&&nodeSource?{query_source_id:nodeSource}:{})};
  else {
   const source=draft.sources.find(s=>s.id===effectiveNodeSource);if(!source)return;
   node=layerNode(source,nodeTitle.trim(),nodeId);
  }
  void apply({...draft,nodes:addNode(draft.nodes,parent||null,node)});
 }
 function applyFilter(){
  if(!current||!currentFilter||!meta||!binding)return;
  try{const filter=buildFilter(currentFilter,meta.columns);void apply({...draft,nodes:updateNode(draft.nodes,current.node.id,n=>({...n,filter}))});setError('');}
  catch(e){setError(e instanceof Error?e.message:"Проверьте условия.");}
 }
 const leaf=current?.node.kind==='layer'?current.node:null,zoomBounds=leaf?layerZoomBounds(leaf,draft,inputs):current?[0,22] as [number,number]:null;
 const base=leaf?configuredLayer(leaf,draft,inputs):undefined;
 const effective=current?effectiveScaleRange(current.node.id,draft,inputs):{};
 const effectiveZoom=current?effectiveZoomRange(current.node.id,draft):[0,22];
 const minZoom=current?.node.min_zoom??0,maxZoom=current?.node.max_zoom??22;
 function setNodeVisibility(patch:VisibilityPatch){
  if(!current||!zoomBounds||busy)return;
  const lo=patch.min_zoom??minZoom,hi=patch.max_zoom??maxZoom;
  if(!Number.isInteger(lo)||!Number.isInteger(hi)||lo<zoomBounds[0]||hi>zoomBounds[1]||lo>hi)return;
  setDraft(d=>({...d,nodes:updateNode(d.nodes,current.node.id,n=>({...n,...patch,...(n.kind==='group'&&'min_zoom' in patch&&lo===0?{min_zoom:undefined}:{}),...(n.kind==='group'&&'max_zoom' in patch&&hi===22?{max_zoom:undefined}:{})}) as ProjectNode)}));setError('');
 }
 function sourceLabel(s:ProjectSource){return s.kind==='configured'?inputs?.configured.find(l=>l.id===s.layer_id)?.title??s.layer_id:s.kind==='catalog'?((inputs?.catalog.sources.find(c=>c.id===s.source_id)?.title??s.source_id)+' · '+s.table_id):s.kind==='drawing'?t('Рисуемый слой'):(s.path.split('/').pop()??s.id)+(s.vector_layer?' · '+s.vector_layer:'');}
 function used(id:string){return flat.some(f=>f.node.kind==='layer'?f.node.source_id===id:f.node.query_source_id===id);}
 const sourceGroups=inputs||loadError?groupProjectSources(draft.sources,inputs,draft.nodes):[],physicalGroups=sourceGroups.filter(g=>g.kind!=='generated'),generatedGroups=sourceGroups.filter(g=>g.kind==='generated');
 const groupLabel=(g:SourceGroup)=>g.kind==='postgis'?'PostGIS':t(g.kind==='file'?'Файл':g.kind==='drawing'?'Редактируемый':g.kind==='generated'?'Оформление':'Слой сервера');
 const foundSources=physicalGroups.filter(g=>sourceGroupMatches(g,sourceSearch,groupLabel(g)));
 const foundGenerated=generatedGroups.filter(g=>sourceGroupMatches(g,sourceSearch,groupLabel(g)));
 const pageSize=6,sourcePages=Math.max(1,Math.ceil(foundSources.length/pageSize)),currentSourcePage=Math.min(sourcePage,sourcePages-1);
 const filePages=Math.max(1,Math.ceil(assets.length/pageSize)),currentFilePage=Math.min(filePage,filePages-1);
 function chooseAsset(path:string){setSourceKind('asset');setChoice(path);setSourceId(suggestedSourceId(path,draft.sources));setTable('');requestAnimationFrame(()=>sourceAliasInput.current?.focus());}
 function removeSource(id:string){if(used(id))return;setDraft(d=>({...d,sources:d.sources.filter(x=>x.id!==id)}));if(dataSource===id)setDataSource('');setSourceNotice('');setError('');}
 function pagination(page:number,pages:number,onPage:(page:number)=>void,label:string){return pages>1?<nav className="data-pagination" aria-label={label}><StudioButton type="button" className="icon-btn" disabled={page===0} aria-label={t("Предыдущая страница")} onClick={()=>onPage(page-1)}><ChevronLeft size={17}/></StudioButton><span>{page+1} / {pages}</span><StudioButton type="button" className="icon-btn" disabled={page+1>=pages} aria-label={t("Следующая страница")} onClick={()=>onPage(page+1)}><ChevronRight size={17}/></StudioButton></nav>:null;}
 const sourceDetails=sourceInfo&&<div className="data-source-info"><div className="source-tree-actions"><span className="small muted">{t("Слои привязки: {count}",{count:flat.filter(f=>f.node.kind==='layer'&&f.node.source_id===sourceInfo.id).length})}</span><StudioButton type="button" className="secondary" disabled={!inputs||busy||uploadBusy||flat.length>=128} onClick={()=>addSourceLayer(sourceInfo)}><Plus size={15}/> {t("Добавить на карту")}</StudioButton>{binding&&p.onVectorOptimize&&flatNodes(p.initial.nodes).some(f=>f.node.kind==='layer'&&f.node.source_id===sourceInfo.id)&&<StudioButton type="button" className="secondary" onClick={()=>p.onVectorOptimize?.(sourceInfo.id)}>{t("Кеш векторов · Tegola")}</StudioButton>}</div>{binding?metaError?<p className="notice warning">{translateIssue(t,metaError)}</p>:meta?<><dl className="metadata-grid"><dt>{t("Таблица")}</dt><dd>{meta.schema}.{meta.table}</dd><dt>{t("Геометрия")}</dt><dd>{meta.geometry_type??t("Не определена")}</dd><dt>{t("Координаты")}</dt><dd>EPSG:{meta.srid??'—'}</dd><dt>{t("Поле геометрии")}</dt><dd>{meta.geometry_column??'—'}</dd></dl><CatalogFieldBrowser columns={meta.columns} sourceId={binding.source_id} tableId={binding.table_id}/></>:<p className="small muted">{t("Получаем сведения о таблице…")}</p> :sourceInfo.kind==='asset'?<><span className="small muted">{sourceInfo.path.split('/').pop()} · {assets.find(a=>a.path===sourceInfo.path)?assetTitle(assets.find(a=>a.path===sourceInfo.path)!):t("Файл сохранён в библиотеке проекта.")}</span>{/\.tiff?$/i.test(sourceInfo.path)&&p.initial.sources.some(s=>s.kind==='asset'&&s.id===sourceInfo.id&&s.path===sourceInfo.path)&&<CogPreparation key={sourceInfo.id} prefix={p.prefix} sourceId={sourceInfo.id} dem={!!sourceInfo.elevation||isDemPath(sourceInfo.path)} onReady={item=>{setAssets(previous=>[...previous.filter(a=>a.path!==item.path),item].sort((a,b)=>a.path.localeCompare(b.path)));chooseAsset(item.path);}}/>}</>:null}</div>;

 function groupRow(g:SourceGroup){
  const first=g.aliases[0],expanded=g.aliases.some(s=>s.id===dataSource),multiple=g.aliases.length>1,generated=g.kind==='generated';
  const remove=(alias:ProjectSource)=><StudioButton type="button" className="icon-btn" aria-label={t("Удалить источник ")+alias.id} title={used(alias.id)?t("Источник используется слоями"):t("Удалить источник ")+alias.id} disabled={used(alias.id)||busy||uploadBusy} onClick={()=>removeSource(alias.id)}><Trash2 size={16}/></StudioButton>;
  return <div key={g.key} className="data-source-entry" data-source-row={first.id} data-source-group={g.key} data-source-physical-kind={g.kind} data-source-alias-count={g.aliases.length} data-source-layer-count={g.dependents.length}>
   <div className={'structure-row data-source-row'+(expanded?' selected':'')}>
    <button className="structure-node" aria-expanded={expanded} onClick={()=>{setDataSource(expanded?'':first.id);setSourceNotice('');}}><span className="data-source-icon">{g.kind==='postgis'?<Database size={17}/>:g.kind==='file'?<File size={17}/>:g.kind==='drawing'||generated?<Layers3 size={17}/>:<FolderOpen size={17}/>}</span><span className="data-source-name"><strong>{generated?t('Картографическая подложка'):g.title}</strong><small>{g.subtitle||(!multiple?first.id:g.kind==='generated'?g.title:t('Привязок: {count}',{count:g.aliases.length}))}{!multiple&&g.subtitle?' · '+first.id:''}</small></span><Expand size={16} className={expanded?'expanded':''}/></button>
    <span className="tag data-source-kind">{groupLabel(g)}</span><span className="data-source-usage">{t('Слои источника: {count}',{count:g.dependents.length})}</span>{multiple?<span aria-hidden="true"/>:remove(first)}
   </div>
   {expanded&&<div className="data-group-content">
    {multiple&&<label className="field">{t('Привязка для операций')}<select aria-label={t('Привязка для операций')} value={dataSource} onChange={e=>{setDataSource(e.target.value);setSourceNotice('');}}>{g.aliases.map(alias=><option key={alias.id} value={alias.id}>{sourceLabel(alias)} · {alias.id}</option>)}</select></label>}
    {sourceDetails}
    {g.dependents.length>0&&<details className="data-disclosure source-dependents"><summary>{t('Слои оформления')} · {g.dependents.length}</summary><ul className="data-dependent-layers">{g.dependents.map(node=><li key={node.id} data-dependent-layer={node.id}><div><strong>{node.title}</strong><small>{node.source_id}{node.min_zoom===undefined?'':` · z${node.min_zoom}–${node.max_zoom??22}`}</small></div>{p.onOpenLayer&&flatNodes(p.initial.nodes).some(f=>f.node.id===node.id)&&<StudioButton type="button" className="icon-btn" title={t('Открыть слой на карте')} aria-label={t('Открыть слой на карте')+' '+node.title} onClick={()=>p.onOpenLayer?.(node.id)}><Layers3 size={15}/></StudioButton>}</li>)}</ul></details>}
    {multiple&&<details className="data-disclosure source-alias-management"><summary>{t('Привязки проекта')} · {g.aliases.length}</summary><ul className="data-dependent-layers">{g.aliases.map(alias=><li key={alias.id} data-source-alias-row={alias.id}><div><strong>{alias.id}</strong><small>{sourceLabel(alias)}</small></div>{remove(alias)}</li>)}</ul></details>}
   </div>}
  </div>;
 }
 async function apply(next:ProjectDraft=draft){const invalid=validateProjectTree(next,inputs);if(invalid){setError(invalid);return;}setBusy(true);setError('');try{await p.onApply(next);}catch(e){setError(e instanceof Error?e.message:"Не удалось активировать проект");}finally{setBusy(false);}}
 function cancel(){if((!dirty&&!manualEdited&&!filterEdited)||window.confirm(t("Отменить несохранённые изменения?"))){if(p.mode==="data"){setBaseline(p.initial);setDraft(p.initial);setSourceNotice('');setError("");}else p.onClose();}}
 function deleteCurrent(){if(!current)return;const count=current.node.kind==="group"?flatNodes(current.node.children).filter(f=>f.node.kind==="layer").length:1;if(!window.confirm(t("Удалить {kind} «{title}»{count} из проекта? Источники и файлы данных останутся.",{kind:t(current.node.kind==="group"?"группу":"слой"),title:current.node.title,count:current.node.kind==="group"&&count?t(" (слоёв: {count})",{count}):""})))return;void apply({...draft,nodes:removeNode(draft.nodes,current.node.id)});}
 function duplicateCurrent(){if(!current)return;const result=duplicateNode(draft.nodes,current.node.id);if(!result)return;void apply({...draft,nodes:result.nodes});}
 const content=<>
  {p.mode!=="data"&&<header className="structure-header"><div>{<div className="eyebrow"><Layers3 size={15}/> {creating?t("НОВЫЙ УЗЕЛ"):filterOnly?t("ФИЛЬТР ОБЪЕКТОВ"):current?.node.kind==="group"?t("ГРУППА"):t("СЛОЙ")}</div>}<h2>{creating?(nodeKind==="group"?t("Создать группу"):t("Добавить слой")):current?.node.title??t("Свойства")}</h2></div>{p.mode==="node"&&<StudioButton className="icon-btn" aria-label={t("Закрыть редактор структуры")} disabled={busy||uploadBusy||manualBusy} onClick={cancel}><X size={18}/></StudioButton>}</header>}
  <div className="structure-content">
   {p.mode==="data"&&<>
    <div className="data-draft-toolbar"><strong>{t("Данные проекта")}</strong>
     <div className="data-draft-actions structure-footer"><StudioButton className="secondary" disabled={busy||uploadBusy||!dirty} onClick={cancel}>{t("Отменить изменения")}</StudioButton><StudioButton className="primary" disabled={busy||uploadBusy||manualBusy||!inputs||!dirty||filterEdited||manualEdited} onClick={()=>void apply()}>{busy?t("Сохраняем…"):t("Сохранить данные")}</StudioButton></div>
    </div>
    {error&&<div className="notice warning" role="alert">{translateIssue(t,error)}</div>}
    <StoreExplorer navigation={p.storeNavigation} assets={assets} selectedPaths={new Set(draft.sources.filter(s=>s.kind==='asset'&&!s.elevation&&!s.vector_layer&&flat.some(f=>f.node.kind==='layer'&&f.node.source_id===s.id)).map(s=>s.kind==='asset'?s.path:''))} selectedVectorLayers={draft.sources.reduce((m,s)=>{if(s.kind==='asset'&&s.vector_layer&&flat.some(f=>f.node.kind==='layer'&&f.node.source_id===s.id)){const ids=m.get(s.path)??new Set<string>();ids.add(s.vector_layer);m.set(s.path,ids);}return m;},new Map<string,Set<string>>())} hillshadePaths={new Set(draft.sources.filter(s=>s.kind==='asset'&&s.elevation&&flat.some(f=>f.node.kind==='layer'&&f.node.source_id===s.id)).map(s=>s.kind==='asset'?s.path:''))} disabled={busy||uploadBusy||!!p.readOnly||!inputs} uploadDisabled={busy||uploadBusy||!!p.readOnly} onAdd={addExplorerLayer} onPrepared={addPreparedPbf} terrain={draft.shared_dem} onTerrain={assignSharedTerrain} onAdvancedUpload={()=>{setAdvanced(true);requestAnimationFrame(()=>fileInput.current?.focus());}}/>
    {sourceNotice&&!advanced&&<p className="small muted" role="status">{t(sourceNotice)}</p>}
    <details className="data-card data-advanced-workflow" open={advanced} onToggle={e=>{const open=e.currentTarget.open;setAdvanced(open);try{sessionStorage.setItem("rustmap.data.advanced:"+p.prefix,open?"1":"0");}catch{}}}><summary><Database size={16}/> {t("Расширенные настройки источников")}</summary><div className="data-workflow">
     <section className="data-card data-sources-section source-tree-panel" aria-label={t("Источники проекта")}>
      <div className="data-section-heading"><h2><Database size={18}/> {t("Источники проекта")} <span className="tag" data-testid="physical-source-count">{inputs?physicalGroups.length:"…"}</span></h2><StudioButton type="button" className="secondary" aria-label={t("Добавить данные")} onClick={()=>sourcePicker.current?.focus()}><Plus size={16}/> {t("Добавить данные")}</StudioButton></div>
      {loadError&&<div className="notice warning">{translateIssue(t,loadError)}</div>}
      <label className="search data-source-search"><Search size={17}/><input aria-label={t("Поиск по источникам")} placeholder={t("Поиск по источникам")} value={sourceSearch} onChange={e=>{setSourceSearch(e.target.value);setSourcePage(0);}}/></label>
      <div className="data-source-list source-tree">{foundSources.slice(currentSourcePage*pageSize,(currentSourcePage+1)*pageSize).map(groupRow)}
       {!foundSources.length&&<p className="data-empty muted">{t(!inputs&&!loadError?"Загрузка каталога":physicalGroups.length?"Источники не найдены":"Нет подключённых источников")}</p>}
      </div>
      {pagination(currentSourcePage,sourcePages,setSourcePage,t("Страницы источников"))}
      {!!foundGenerated.length&&<details className="data-disclosure data-generated-section"><summary>{t('Созданное оформление')} · {foundGenerated.length}</summary>{foundGenerated.map(groupRow)}</details>}
      {sourceNotice&&<p className="small muted" role="status">{t(sourceNotice)}</p>}
     </section>

     <section className="data-card data-files-section" aria-label={t("Файлы проекта")}>
      <div className="data-section-heading"><h2><File size={18}/> {t("Файлы проекта")} <span className="tag">{assets.length}</span></h2><StudioButton type="button" className="secondary" onClick={()=>fileInput.current?.focus()}><Upload size={16}/> {t("Загрузить файл")}</StudioButton></div>
      {assets.length?<div className="data-file-list">{assets.slice(currentFilePage*pageSize,(currentFilePage+1)*pageSize).map(a=><div key={a.path} className="structure-row data-file-row"><File size={17}/><div><strong>{a.path.split('/').pop()}</strong><small>{assetTitle(a)}</small></div><StudioButton type="button" className="secondary" disabled={busy||uploadBusy} onClick={()=>chooseAsset(a.path)}>{t("Выбрать файл")}</StudioButton></div>)}</div>:<p className="data-empty muted">{t("Нет загруженных файлов")}</p>}
      {pagination(currentFilePage,filePages,setFilePage,t("Страницы файлов"))}
            <div className="data-upload-form"><h3><Upload size={15}/> {t("Загрузить файл в библиотеку")}</h3>
       <details className="compact-upload-help"><summary>{t("Поддерживаемые форматы")}</summary><p className="small muted">{t("GeoJSON ≤ 8 МБ; GPKG, Shapefile ZIP, FlatGeobuf (один слой), GeoTIFF и растровый MBTiles ≤ 32 МБ.")}</p><p className="small muted">{t("Векторный MBTiles: настроенный источник сервера.")}</p><p className="small muted">{t("Файлы сохраняются сразу; подключения — после сохранения.")}</p></details>
       <label className="field">{t("Файл")}<input ref={fileInput} aria-label={t("Файл данных проекта")} type="file" accept={DATASET_FORMATS} disabled={uploadBusy} onChange={e=>{setUploadFile(e.target.files?.[0]??null);setDemMetres(false);setGpkgCatalog(null);setGpkgLayer('');setVectorFieldSearch('');setUploadError('');setUploadMessage(null);}}/></label>
       {tiff&&<><label className="checkbox-row"><input type="checkbox" checked={demMetres} disabled={uploadBusy} onChange={e=>{setDemMetres(e.target.checked);setUploadError('');setUploadMessage(null);}}/>{t('Загрузить как модель высот (ЦМР)')}</label><p className="small muted">{t('Отмечайте только для GeoTIFF с одним числовым каналом высот в метрах. До 32 МиБ и 1 000 000 ячеек; известная CRS. Для крупных ЦМР нужен фрагмент.')}</p></>}
       {gpkg&&!gpkgCatalog?<StudioButton className="secondary wide" disabled={uploadBusy||!validUpload} onClick={()=>void inspectGeoPackage()}>{uploadBusy?t("Проверяем векторный файл…"):t("Найти векторные слои")}</StudioButton>:<>
       {gpkg&&gpkgCatalog&&<><label className="field">{t(uploadFile&&isGeoPackage(uploadFile.name)?"Векторный слой GeoPackage":"Векторный слой")}<select aria-label={t(uploadFile&&isGeoPackage(uploadFile.name)?"Векторный слой GeoPackage":"Векторный слой")} value={gpkgLayer} disabled={uploadBusy} onChange={e=>{setGpkgLayer(e.target.value);setUploadError('');setUploadMessage(null);}}><option value="">{t("Выберите слой")}</option>{gpkgCatalog.layers.map(l=><option key={l.name} value={l.name}>{l.name} · {l.geometry_type} · EPSG:{l.source_epsg}</option>)}</select></label>
       {!!inspectedFields.length&&<details><summary>{t("Поля слоя")} · {inspectedFields.length}</summary><label className="field">{t("Поиск полей")}<input value={vectorFieldSearch} onChange={e=>setVectorFieldSearch(e.target.value)} aria-label={t("Поиск полей")}/></label>
       <ul className="small">{inspectedFields.filter(f=>f.name.toLocaleLowerCase().includes(vectorFieldSearch.toLocaleLowerCase())).map(f=><li key={f.name}><code>{f.name}</code> · {f.native_type}{f.nullable?' · NULL':''}</li>)}</ul></details>}
       <p className="small muted">{t("Выбранный слой преобразуется в WGS84 GeoJSON (до 8 МБ). Исходный контейнер не сохраняется. Для Tegola подключите импортированный PostGIS-источник.")} {gpkgCatalog.unsupported_layers>0?t("Недоступно слоёв: {count}.",{count:gpkgCatalog.unsupported_layers}):''}</p></>}
       <StudioButton className="secondary wide" disabled={!validUpload||uploadBusy||gpkg&&!gpkgLayer} onClick={()=>void uploadDataset()}>{uploadBusy?t("Проверяем и загружаем…"):t(demMetres?"Добавить модель высот":"Загрузить в библиотеку")}</StudioButton></>}
       {uploadFile&&(!uploadLimit(uploadFile.name)||uploadFile.size>uploadLimit(uploadFile.name)||!uploadFile.size)&&<p className="small warning-text">{t("Файл не соответствует допустимому формату или размеру.")}</p>}
       {uploadMessage&&<p role="status" className="small muted">{t(uploadMessage.created?"Файл сохранён. ":"Файл уже есть в библиотеке. ")}{uploadMessage.metadata.kind==="vector"?uploadMessage.metadata.feature_count+t(" объектов · ")+uploadMessage.metadata.geometry_type:uploadMessage.metadata.kind==="raster_tiles"?uploadMessage.metadata.tile_count+t(" тайлов · ")+'z'+uploadMessage.metadata.min_zoom+'–'+uploadMessage.metadata.max_zoom:uploadMessage.metadata.width+" × "+uploadMessage.metadata.height+t(" пикселей")}{uploadMessage.metadata.kind==="dem"&&<> · {t("ЦМР")} · {Math.round(uploadMessage.metadata.min_elevation)}–{Math.round(uploadMessage.metadata.max_elevation)} {t("м")}</>}{uploadMessage.metadata.kind==="vector"&&uploadMessage.metadata.imported_from&&<> · {uploadMessage.metadata.imported_from.layer} · {uploadMessage.metadata.imported_from.source_crs} → EPSG:4326</>}</p>}
       {uploadError&&<p role="alert" className="notice warning">{translateIssue(t,uploadError)}</p>}
      </div>
     </section>
     <section className="data-card data-add-section" aria-label={t("Добавить источник")}>
      <div className="data-section-heading"><h2><Plus size={18}/> {t("Добавить источник")}</h2></div>
      <div className="data-add-form">
      <label className="field">{t("Тип источника")}<select ref={sourcePicker} aria-label={t("Тип источника")} value={sourceKind} onChange={e=>{setSourceKind(e.target.value as ProjectSource['kind']);setChoice('');setTable('');}}><option value="configured">{t("Слой серверной карты")}</option><option value="catalog">{t("PostGIS из каталога")}</option><option value="asset">{t("Файл из библиотеки проекта")}</option></select></label>
      <label className="field">{t("Данные")}<select aria-label={t("Разрешённый источник")} value={choice} onChange={e=>{setChoice(e.target.value);setTable('');if(e.target.value)setSourceId(suggestedSourceId(e.target.value,draft.sources));}}><option value="">{t("Выберите")}</option>{sourceKind==='configured'?inputs?.configured.map(l=><option key={l.id} value={l.id}>{l.external_mbtiles?l.title+' · MBTiles · z'+l.min_zoom+'–'+l.max_zoom:l.title+' ('+l.id+')'+(l.vector_tile_layer?' · MBTiles / '+l.vector_tile_layer:'')}</option>):sourceKind==='catalog'?inputs?.catalog.sources.map(s=><option key={s.id} value={s.id}>{s.title}</option>):assets.map(a=><option key={a.path} value={a.path}>{assetTitle(a)}</option>)}</select></label>
      {selectedArchive&&<p className="small muted" data-testid="external-mbtiles-details">MBTiles · z{(selectedArchive.vector_tile_native_zoom??selectedArchive.raster_tile_native_zoom)?.join('–')??selectedArchive.min_zoom+'–'+selectedArchive.max_zoom} · {selectedArchive.raster_tile_native_size?selectedArchive.raster_tile_format?.toUpperCase()+' · '+selectedArchive.raster_tile_native_size+' px':<>{Object.keys(selectedArchive.vector_tile_fields??{}).length} {t("Доступные поля для условий").toLowerCase()}</>}</p>}
      {sourceKind==='catalog'&&<label className="field">{t("Таблица")}<select aria-label={t("Таблица PostGIS")} value={table} onChange={e=>{setTable(e.target.value);if(e.target.value)setSourceId(suggestedSourceId(e.target.value,draft.sources));}}><option value="">{t("Выберите таблицу")}</option>{availableTable.map(t=><option key={t.id} value={t.id}>{t.schema}.{t.table}</option>)}</select></label>}
      <label className="field">{t("Имя источника")}<input ref={sourceAliasInput} aria-label={t("Алиас источника")} value={sourceId} onChange={e=>setSourceId(e.target.value)} maxLength={80}/></label>
      <StudioButton className="secondary wide" disabled={uploadBusy||!inputs||!choice||sourceTaken||!validProjectId(sourceId)||sourceKind==='catalog'&&!table||draft.sources.length>=128} onClick={addSource}>{t("Добавить источник")}</StudioButton></div>
     </section>
    </div></details>
   </>}

   {p.mode==="node"&&!inputs&&(loadError?<p role="alert" className="notice warning">{translateIssue(t,loadError)}</p>:<p role="status" className="small muted">{t("Проверяем источники проекта…")}</p>)}
   {creating&&<section className="inspector-section node-create">
    <p className="small muted">{nodeKind==="group"?t("Группа организует слои и может иметь общие условия видимости."):t("Выберите источник данных и имя слоя. Данные не копируются.")}</p>
    <label className="field">{t("Название")}<input aria-label={t("Название узла")} value={nodeTitle} onChange={e=>setNodeTitle(e.target.value)} maxLength={100} placeholder={nodeKind==="group"?t("Например, Гидрография"):t("Например, Реки")}/></label>
    <label className="field">{t("Группа")}<select aria-label={t("Родительская группа")} value={parent} onChange={e=>{setParent(e.target.value);if(nodeKind==='group')setNodeSource('');}}><option value="">{t("В корне проекта")}</option>{groups.map(g=><option key={g.node.id} value={g.node.id}>{g.node.title}</option>)}</select></label>
    {nodeKind==="group"&&!inheritedSource&&<label className="field">{t("Общий источник запроса")}<select aria-label={t("Общий источник запроса")} value={nodeSource} onChange={e=>setNodeSource(e.target.value)}><option value="">{t("Обычная группа")}</option>{querySources.map(s=><option key={s.id} value={s.id}>{sourceLabel(s)}</option>)}</select></label>}
    {inheritedSource&&<p className="small muted">{t("Наследуется источник группы:")} {draft.sources.find(s=>s.id===inheritedSource)?sourceLabel(draft.sources.find(s=>s.id===inheritedSource)!):inheritedSource}</p>}
    {nodeKind==="layer"&&!inheritedSource&&<><label className="field">{t("Источник данных")}<select aria-label={t("Источник слоя")} value={nodeSource} onChange={e=>{setNodeSource(e.target.value);if(!nodeTitle.trim())setNodeTitle(e.target.selectedOptions[0]?.textContent??"");}}><option value="">{t("Выберите источник")}</option>{visibleSources.map(s=><option key={s.id} value={s.id}>{sourceLabel(s)} ({s.id})</option>)}</select></label>{!draft.sources.length&&<p className="notice warning">{t("Нет подключённых источников. Сначала добавьте данные на странице «Данные».")}</p>}</>}
   </section>}
   {current&&!creating&&<section className="inspector-section">{!filterOnly&&<div className="section-title">{t("Свойства")} {current.node.kind==="group"?t("группы"):t("слоя")}</div>}{leaf&&<p className="small muted">{t("Источник:")} {draft.sources.find(s=>s.id===leaf.source_id)?sourceLabel(draft.sources.find(s=>s.id===leaf.source_id)!):leaf.source_id}</p>}
    {!filterOnly&&<><label className="field">{t("Название")}<input value={current.node.title} aria-label={t("Название выбранного узла")} onChange={e=>setDraft(d=>({...d,nodes:updateNode(d.nodes,current.node.id,n=>({...n,title:e.target.value}))}))}/></label>
    <label className="field">{t("Переместить в группу")}<select aria-label={t("Переместить узел")} value={current.parent??''} onChange={e=>{const nodes=moveNode(draft.nodes,current.node.id,e.target.value||null),invalid=queryGroupTreeError(nodes);if(invalid){setError(invalid);return;}setDraft(d=>({...d,nodes}));setError('');}}><option value="">{t("Корень")}</option>{groups.filter(g=>g.node.id!==current.node.id&&!(current.node.kind==='group'&&flatNodes(current.node.children).some(n=>n.node.id===g.node.id))).map(g=><option key={g.node.id} value={g.node.id}>{g.node.title}</option>)}</select></label>
    {current.node.kind==='group'&&!inheritedCurrent&&<label className="field">{t("Общий источник запроса")}<select aria-label={t("Общий источник запроса")} value={ownQuery??''} disabled={!!ownQuery&&current.node.children.length>0} onChange={e=>{const id=e.target.value;const nodes=updateNode(draft.nodes,current.node.id,n=>{if(n.kind!=='group')return n;const {query_source_id:_,...rest}=n;return id?{...rest,query_source_id:id}:rest;});const invalid=queryGroupTreeError(nodes);if(invalid){setError(invalid);return;}setDraft(d=>({...d,nodes}));setError('');}}><option value="">{t("Обычная группа")}</option>{querySources.map(s=><option key={s.id} value={s.id}>{sourceLabel(s)}</option>)}</select></label>}
    {(ownQuery||inheritedCurrent)&&<p className="small muted">{t("Общий запрос группы ограничивает данные; условия слоёв уточняют выборку.")}</p>}
    <div className="field-grid"><StudioButton className="secondary" aria-label={t("Отрисовать узел выше")} disabled={moveProjectSibling(draft.nodes,current.node.id,1)===draft.nodes} onClick={()=>setDraft(d=>({...d,nodes:moveProjectSibling(d.nodes,current.node.id,1)}))}><ChevronUp size={15}/> {t("Выше")}</StudioButton><StudioButton className="secondary" aria-label={t("Отрисовать узел ниже")} disabled={moveProjectSibling(draft.nodes,current.node.id,-1)===draft.nodes} onClick={()=>setDraft(d=>({...d,nodes:moveProjectSibling(d.nodes,current.node.id,-1)}))}><ChevronDown size={15}/> {t("Ниже")}</StudioButton></div><p className="small muted">{t("Порядок в текущей группе.")}</p>
    {leaf&&projectLayerIsRaster(leaf,draft,inputs)&&<RasterDisplayOptions nativeRgb={!!base?.raster_tile_native_size} value={leaf.raster_display??base?.raster_display??defaultRasterDisplay()} disabled={busy} onChange={raster_display=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>n.kind==='layer'?{...n,raster_display}:n)}))} onReset={leaf.raster_display?()=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>{if(n.kind!=='layer')return n;const {raster_display:_,...rest}=n;return rest;})})):undefined}/>}
    {zoomBounds?<ProjectVisibilityOptions key={current.node.id} bounds={zoomBounds} zoomRange={[minZoom,maxZoom]} scaleRange={current.node} effectiveZoom={[effectiveZoom[0],effectiveZoom[1]]} effectiveScale={effective} zoom={p.zoom} disabled={busy} onChange={setNodeVisibility}/>:<small className="warning-text">{t("Не удалось определить допустимые масштабы источника.")}</small>}
    {leaf&&<CompositionOptions compact value={leaf.blend_mode} opacity={leaf.opacity} disabled={busy} onChange={patch=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>n.kind==='layer'?{...n,...patch}:n)}))}/>}
    {leaf&&projectLayerIsHillshade(leaf,draft,inputs)&&<details className="inspector-section"><summary>{t("Рельеф")}</summary>
     <HillshadeOptions value={leaf.hillshade??base?.hillshade??defaultHillshadeSettings()} disabled={busy} onChange={hillshade=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>n.kind==='layer'?{...n,hillshade}:n)}))}/>
     {leaf.hillshade&&<StudioButton className="secondary wide" disabled={busy} onClick={()=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>{if(n.kind!=='layer')return n;const {hillshade:_,...rest}=n;return rest;})}))}>{t("Восстановить настройки источника")}</StudioButton>}
    </details>}
    </>}<details className={"inspector-section"+(filterOnly?" focused-filter":"")} open={filterOnly||undefined}><summary>{ownQuery?t("Общий запрос"):filterOnly?t("Условия отбора"):t("Фильтр объектов и условия родителей")}</summary>
    {!!base?.filter&&<div className="filter-constraint"><strong>{t("Условие источника")}</strong><span>{filterSummary(base.filter)}</span></div>}
    {inherited.length>0&&<div className="style-block"><strong>{t("Условия родителей (действуют вместе)")}</strong>{inherited.map((entry,i)=><p key={i} className="small" style={{overflowWrap:'anywhere'}}>{entry.title}: {filterSummary(entry.filter)}</p>)}</div>}
    {!!current.node.filter&&<div className="style-block"><p className="small" style={{overflowWrap:'anywhere'}}>{t("Текущее условие:")} {filterSummary(current.node.filter)}</p><StudioButton className="text-button" onClick={()=>void apply({...draft,nodes:updateNode(draft.nodes,current.node.id,n=>{const {filter:_,...rest}=n;return rest as ProjectNode;})})}>{t("Снять фильтр")}</StudioButton></div>}
    {manualAvailable&&<div className="field-grid" role="group" aria-label={t("Режим запроса")}><button type="button" className={queryMode==='visual'?'primary':'secondary'} aria-pressed={queryMode==='visual'} disabled={manualBusy||busy} onClick={()=>{if(manualEdited&&!window.confirm(t("Отменить несохранённые изменения?")))return;setQueryMode('visual');setManualEdited(false);setManualError('');}}>{t("Конструктор")}</button><button type="button" className={queryMode==='manual'?'primary':'secondary'} aria-pressed={queryMode==='manual'} disabled={manualBusy||busy||queryMode==='manual'} onClick={openManual}>{t("SQL-WHERE вручную")}</button></div>}
    {queryMode==='manual'&&manualAvailable?<div className="style-block manual-query-editor">
     <label className="field">{t("SELECT с условиями WHERE")}<textarea aria-label={t("SQL-WHERE вручную")} spellCheck={false} rows={6} maxLength={8192} value={manualSql} disabled={busy||manualBusy} onChange={e=>{setManualSql(e.target.value);setManualEdited(true);setManualResult(null);setManualError('');}} style={{width:'100%',fontFamily:'monospace'}}/></label>
     <small className="muted">{t("Выбранная таблица, SELECT *, условия и один CTE. SQL преобразуется в безопасный фильтр.")}</small>
     <StudioButton type="button" className="secondary wide" disabled={manualBusy||busy||!manualSql.trim()} onClick={()=>void validateManual()}>{t("Проверить SQL-WHERE")}</StudioButton>
     {manualResult&&<><p role="status" className="small muted">{t("Проверено. Исходный SQL не выполнялся.")}</p><details><summary>{t("Параметризованный шаблон")}</summary><pre style={{whiteSpace:'pre-wrap',overflowWrap:'anywhere'}}>{manualResult.template.sql}</pre></details></>}
     {!filterOnly&&<StudioButton className="primary wide" disabled={!manualResult||manualBusy||busy} onClick={applyManual}>{t("Применить фильтр к карте")}</StudioButton>}
    </div>:!binding?<p className="small muted">{t("Нет совместимой таблицы PostGIS для фильтра.")}</p>:metaError?<p className="notice warning">{translateIssue(t,metaError)}</p>:!meta?<p className="small muted">{t("Загружаем метаданные таблицы…")}</p>:restoreError?<p className="notice warning">{translateIssue(t,restoreError)} {t("Условие сохранено без изменений. Чтобы создать новое, сначала явно снимите старое.")}</p>:currentFilter&&<>
      {binding&&<CatalogFieldBrowser columns={meta.columns} sourceId={binding.source_id} tableId={binding.table_id}/>}
      <FilterTreeBuilder columns={meta.columns} value={currentFilter} onChange={next=>{setFilterDraft(next);setError('');}} labelSuffix={t(" фильтра")} disabled={busy}/>
      {conditionError&&<p className="small warning-text" role="alert">{t(conditionError)}</p>}{filterEdited&&<div className="field-action"><p className="small muted" role="status">{t("Изменения условий не применены.")}</p><StudioButton type="button" className="text-button" disabled={busy} onClick={()=>{if(filterBaseline)setFilterDraft(JSON.parse(filterBaseline));}}>{t("Сбросить условия")}</StudioButton></div>}
      {!filterOnly&&<StudioButton className="secondary wide" disabled={busy||!!conditionError} onClick={applyFilter}>{t("Применить фильтр к карте")}</StudioButton>}
      <p className="small muted">{t("Условия родителей остаются действующими.")}</p>
    </>}
    {manualError&&<p role="alert" className="notice warning">{translateIssue(t,manualError)}</p>}
   </details>{!filterOnly&&<div className="node-destructive-actions"><StudioButton className="secondary" disabled={busy||flat.length>=128} onClick={duplicateCurrent}>{t("Создать копию")}</StudioButton><StudioButton className="secondary danger-text" disabled={busy} onClick={deleteCurrent}><Trash2 size={15}/> {t("Удалить")} {current.node.kind==="group"?t("группу"):t("слой")}</StudioButton></div>}</section>}
   {p.mode==="node"&&error&&<div className="notice warning" role="alert">{translateIssue(t,error)}</div>}
  </div>
  {p.mode==="node"&&<footer className="structure-footer"><StudioButton className="secondary" disabled={busy||uploadBusy||manualBusy} onClick={cancel}>{filterOnly?t("Закрыть"):t("Отмена")}</StudioButton>{filterOnly?<StudioButton className="primary" disabled={busy||manualBusy||(queryMode==='manual'&&manualAvailable?!manualResult:!currentFilter||!meta||!binding||!!conditionError)} onClick={queryMode==='manual'&&manualAvailable?applyManual:applyFilter}>{busy?t("Сохраняем…"):t("Применить фильтр к карте")}</StudioButton>:creating?<StudioButton className="primary" disabled={busy||!inputs||flat.length>=128||!nodeTitle.trim()||nodeKind==="layer"&&!effectiveNodeSource} onClick={addLayer}>{busy?t("Сохраняем…"):!inputs&&!loadError?t("Загрузка…"):nodeKind==="group"?t("Создать группу"):t("Добавить слой")}</StudioButton>:<StudioButton className="primary" disabled={busy||uploadBusy||manualBusy||!inputs||!dirty||filterEdited||manualEdited} onClick={()=>void apply()}>{busy?t("Сохраняем…"):t("Сохранить изменения")}</StudioButton>}</footer>}
 </>;
 return p.mode==="data"?<section className="data-structure" aria-label={t("Данные проекта")}>{content}</section>:<dialog ref={ref} tabIndex={-1} className="project-structure-modal focused-node-modal" aria-label={t("Редактор узла проекта")} onCancel={e=>{e.preventDefault();if(!busy&&!uploadBusy&&!manualBusy)cancel();}}>{content}</dialog>;
}
