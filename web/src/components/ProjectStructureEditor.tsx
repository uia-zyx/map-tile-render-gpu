import {useTranslation,translateIssue} from "../i18n";
import {useEffect,useRef,useState} from 'react';
import {Database,Layers3,Trash2,X,ChevronUp,ChevronDown,Upload,FolderOpen,Plus,File} from 'lucide-react';
import {ConnectionsPanel} from './ConnectionsPanel';
import {CompositionOptions} from './CompositionOptions';
import {HillshadeOptions} from './HillshadeOptions';
import {RasterDisplayOptions} from './RasterDisplayOptions';
import {defaultRasterDisplay} from '../rasterDisplayDomain';
import {projectLayerIsRaster} from '../projectEditDomain';
import {FilterTreeBuilder} from './FilterTreeBuilder';
import {buildFilter,filterError,filterSummary,newCondition,restoreFilter,filterable,type FilterColumn,type FilterDraft} from '../filterDomain';
import {defaultHillshadeSettings} from '../hillshadeDomain';
import {getJson} from '../api';
import {manualAlias,normalizedManualSql} from '../manualQueryDomain';
import {normalizeStyle} from '../domain';
import {ScaleVisibilityOptions} from './ScaleVisibilityOptions';
import {moveProjectSibling} from '../projectDomain';
import {addNode,defaultStyle,flatNodes,moveNode,nodeBinding,bindingFor,querySourceForParent,queryGroupTreeError,removeNode,duplicateNode,newNodeId,stripUnscopedAssets,updateNode,validProjectId,validateProjectTree,layerZoomBounds,effectiveZoomRange,effectiveScaleRange,configuredLayer,assetKind,assetTitle,isDemPath,projectLayerIsHillshade,uploadLimit,suggestedSourceId,DATASET_FORMATS,isGeoPackage,parseGeoPackageCatalog,type GeoPackageCatalog,type UploadedAsset,type ActiveInputs,type AssetRef} from '../projectEditDomain';
import type {ProjectDraft,ProjectNode,ProjectSource,Style} from '../types';
export type StructureIntent={kind:'group'|'layer';parent:string|null}|{kind:'edit';id:string;focus?:'filter'|'properties'};
type Props={prefix:string;zoom:number;initial:ProjectDraft;mode:'data'|'node';intent?:StructureIntent;onClose:()=>void;onApply:(draft:ProjectDraft)=>Promise<void>;onDirty?:(dirty:boolean)=>void};
type Meta={columns:FilterColumn[];schema?:string;table?:string;geometry_type?:string;srid?:number;geometry_column?:string};
export function ProjectStructureEditor(p:Props){
 const {t,language,setLanguage}=useTranslation();
 const ref=useRef<HTMLDialogElement>(null),[draft,setDraft]=useState<ProjectDraft>(p.initial),[inputs,setInputs]=useState<ActiveInputs|null>(null),[assets,setAssets]=useState<AssetRef[]>([]),[loadError,setLoadError]=useState(''),[error,setError]=useState(''),[busy,setBusy]=useState(false);
 const [sourceKind,setSourceKind]=useState<ProjectSource['kind']>('configured'),[sourceId,setSourceId]=useState(''),[choice,setChoice]=useState(''),[table,setTable]=useState(''),[nodeKind]=useState<ProjectNode['kind']>(p.intent?.kind==='group'?'group':'layer'),[nodeTitle,setNodeTitle]=useState(''),[nodeSource,setNodeSource]=useState(''),[parent,setParent]=useState(p.intent&&p.intent.kind!=='edit'?p.intent.parent??'':''),[selected]=useState(p.intent?.kind==='edit'?p.intent.id:'');
 const [uploadFile,setUploadFile]=useState<File|null>(null),[uploadBusy,setUploadBusy]=useState(false),[uploadMessage,setUploadMessage]=useState<UploadedAsset|null>(null),[uploadError,setUploadError]=useState(''),fileInput=useRef<HTMLInputElement>(null);
 const [gpkgCatalog,setGpkgCatalog]=useState<GeoPackageCatalog|null>(null),[gpkgLayer,setGpkgLayer]=useState('');
 const gpkg=!!uploadFile&&isGeoPackage(uploadFile.name);
 const validUpload=!!uploadFile&&uploadFile.size>0&&uploadFile.size<=uploadLimit(uploadFile.name);
 const [dataSource,setDataSource]=useState(''),sourceAliasInput=useRef<HTMLInputElement>(null),sourcePicker=useRef<HTMLSelectElement>(null),[sourceNotice,setSourceNotice]=useState('');
 const [queryMode,setQueryMode]=useState<'visual'|'manual'>('visual'),[manualSql,setManualSql]=useState(''),[manualResult,setManualResult]=useState<{filter:unknown;template:{sql:string};executed:false}|null>(null),[manualBusy,setManualBusy]=useState(false),[manualEdited,setManualEdited]=useState(false),[manualError,setManualError]=useState('');
 const [metadata,setMetadata]=useState<{path:string;data:Meta}|null>(null),[metaError,setMetaError]=useState(''),[filterDraft,setFilterDraft]=useState<FilterDraft|null>(null),[filterOwner,setFilterOwner]=useState(''),[restoreError,setRestoreError]=useState('');
 useEffect(()=>{if(p.mode!=='node')return;const dialog=ref.current;dialog?.showModal();return()=>dialog?.close();},[p.mode]);
 const dirty=JSON.stringify(draft)!==JSON.stringify(p.initial);
 useEffect(()=>{p.onDirty?.(dirty);return()=>p.onDirty?.(false);},[dirty,p.onDirty]);
 useEffect(()=>{const ctrl=new AbortController();Promise.all([getJson<ActiveInputs>(p.prefix+'/available-sources',ctrl.signal),getJson<{assets:AssetRef[]}>(p.prefix+'/assets',ctrl.signal)]).then(([a,b])=>{if(!ctrl.signal.aborted){setInputs(a);setAssets(b.assets.filter(x=>assetKind(x)!==null));}}).catch(e=>{if(!ctrl.signal.aborted)setLoadError("Источники недоступны: "+e.message)});return()=>ctrl.abort();},[p.prefix]);
 const visibleSources=draft.sources.filter(s=>s.kind!=='drawing'||!s.host_layer_id);
 const flat=flatNodes(draft.nodes),groups=flat.filter(f=>f.node.kind==='group'),current=flat.find(f=>f.node.id===selected),sourceInfo=draft.sources.find(s=>s.id===dataSource),binding=p.mode==='data'?bindingFor(sourceInfo,inputs):nodeBinding(current?.node,draft,inputs),bindingPath=binding?p.prefix+'/catalog/'+encodeURIComponent(binding.source_id)+'/'+encodeURIComponent(binding.table_id):'';
 const inheritedSource=querySourceForParent(draft.nodes,parent||null);
 const ownQuery=current?.node.kind==='group'?current.node.query_source_id:undefined;
 const inheritedCurrent=querySourceForParent(draft.nodes,current?.parent??null);
 const querySources=visibleSources.filter(s=>bindingFor(s,inputs));
 const effectiveNodeSource=inheritedSource||nodeSource;
 const meta=metadata?.path===bindingPath?metadata.data:null;
 const sqlAlias=manualAlias(current?.node,draft),manualAvailable=!!inputs?.manual_sql&&!!sqlAlias&&!!binding&&!!meta?.schema&&!!meta?.table;
 useEffect(()=>{setQueryMode('visual');setManualSql('');setManualResult(null);setManualEdited(false);setManualError('');},[selected,bindingPath]);
 function openManual(){
  if(!manualAvailable||!meta?.schema||!meta.table)return;
  try{setManualSql(normalizedManualSql(meta.schema,meta.table,current?.node.filter));setQueryMode('manual');setManualResult(null);setManualEdited(false);setManualError('');}
  catch(e){setManualError(e instanceof Error?e.message:'Сохранённое условие недоступно для редактирования.');}
 }
 async function validateManual(){
  if(!manualAvailable||!manualSql.trim()||manualBusy)return;
  setManualBusy(true);setManualError('');setManualResult(null);
  try{
   const response=await fetch(p.prefix+'/manual-query/validate',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({source_alias:sqlAlias,sql:manualSql})});
   const data=await response.json();if(!response.ok)throw Error(data.error??'SQL-WHERE не прошёл проверку.');
   if(data.executed!==false||typeof data.template?.sql!=='string')throw Error('SQL-WHERE не прошёл проверку.');
   if(data.filter!==null)restoreFilter(data.filter);
   setManualResult(data);
  }catch(e){setManualError(e instanceof Error?e.message:'SQL-WHERE не прошёл проверку.');}
  finally{setManualBusy(false);}
 }
 function applyManual(){
  if(!manualResult||!current||!manualAvailable)return;
  void apply({...draft,nodes:updateNode(draft.nodes,current.node.id,n=>{const {filter:_,...rest}=n;return manualResult.filter==null?rest as ProjectNode:{...rest,filter:manualResult.filter};})});
 }

 useEffect(()=>{setMetadata(null);setMetaError('');if(!bindingPath)return;const ctrl=new AbortController();getJson<Meta>(bindingPath,ctrl.signal).then(m=>{if(!ctrl.signal.aborted){if(!Array.isArray(m.columns))throw Error("Некорректные метаданные");setMetadata({path:bindingPath,data:m});}}).catch(e=>{if(!ctrl.signal.aborted)setMetaError("Метаданные таблицы недоступны: "+e.message)});return()=>ctrl.abort();},[bindingPath]);
 useEffect(()=>{setFilterOwner(current?.node.id??'');setFilterDraft(null);setRestoreError('');if(!current||!meta||!bindingPath)return;try{setFilterDraft(current.node.filter==null?newCondition(meta.columns):restoreFilter(current.node.filter));}catch(e){setRestoreError(e instanceof Error?e.message:"Сохранённое условие недоступно для редактирования.");}},[current?.node.id,current?.node.filter,meta,bindingPath]);
 const availableTable=inputs?.catalog.sources.find(s=>s.id===choice)?.tables??[],sourceTaken=draft.sources.some(s=>s.id===sourceId);
 const nodeId=newNodeId(draft.nodes,nodeKind),creating=p.mode==='node'&&p.intent?.kind!=='edit',filterOnly=p.intent?.kind==='edit'&&p.intent.focus==='filter';
 const currentFilter=filterOwner===current?.node.id?filterDraft:null;
 const conditionError=currentFilter&&meta?filterError(currentFilter,meta.columns):'';
 const inherited:Array<{title:string;filter:unknown}>=[];for(let parentId=current?.parent;parentId;){const ancestor=flat.find(f=>f.node.id===parentId);if(!ancestor)break;if(ancestor.node.filter!=null)inherited.unshift({title:ancestor.node.title,filter:ancestor.node.filter});parentId=ancestor.parent;}

 function uploadIssue(status:number){
  const messages:Record<number,string>={400:"Файл не прошёл проверку. Проверьте выбранный слой, геометрию, координатную систему, каналы и размеры снимка.",404:"Проект не найден.",408:"Время загрузки истекло.",409:"Достигнут лимит файлов проекта или обнаружен конфликт. Данные не перезаписаны.",413:"Файл слишком большой.",415:"Допустимы GeoJSON, вектор GeoPackage, GeoTIFF и растровый MBTiles.",429:"Импорт занят. Повторите позже."};
  return messages[status]??("Не удалось загрузить файл · HTTP "+status);
 }
 async function inspectGeoPackage(){
  if(!uploadFile||!gpkg||!validUpload||uploadBusy)return;
  setUploadBusy(true);setUploadError('');setUploadMessage(null);setGpkgCatalog(null);setGpkgLayer('');
  try{
   const res=await fetch(p.prefix+'/assets/inspect?name='+encodeURIComponent(uploadFile.name),{method:'POST',headers:{'Content-Type':'application/octet-stream'},body:uploadFile});
   if(!res.ok)throw Error(uploadIssue(res.status));
   const catalog=parseGeoPackageCatalog(await res.json());setGpkgCatalog(catalog);
   setGpkgLayer(catalog.layers.length===1?catalog.layers[0].name:'');
  }catch(e){setUploadError(e instanceof Error?e.message:"Не удалось определить слои GeoPackage");}
  finally{setUploadBusy(false);}
 }
 async function uploadDataset(){
  if(!uploadFile||uploadBusy||!validUpload||gpkg&&!gpkgCatalog?.layers.some(l=>l.name===gpkgLayer))return;
  setUploadBusy(true);setUploadError('');setUploadMessage(null);
  try{
   const res=await fetch(p.prefix+'/assets/import?name='+encodeURIComponent(uploadFile.name)+(gpkg?'&layer='+encodeURIComponent(gpkgLayer):''),{method:'POST',headers:{'Content-Type':'application/octet-stream'},body:uploadFile});
   if(!res.ok)throw Error(uploadIssue(res.status));
   const item:UploadedAsset=await res.json();
   if(!assetKind(item)||!item.metadata)throw Error("Некорректный ответ сервера");
   setAssets(previous=>[...previous.filter(a=>a.path!==item.path),item].sort((a,b)=>a.path.localeCompare(b.path)));
   setSourceKind('asset');setChoice(item.path);setSourceId(suggestedSourceId(item.path,draft.sources));setTable('');
   setUploadMessage(item);
   if(!gpkg){setUploadFile(null);if(fileInput.current)fileInput.current.value='';}
  }catch(e){setUploadError(e instanceof Error?e.message:"Не удалось загрузить файл");}
  finally{setUploadBusy(false);}
 }
 function addSource(){
  if(!inputs||sourceTaken||uploadBusy||!validProjectId(sourceId))return;let source:ProjectSource|undefined;
  if(sourceKind==='configured'&&inputs.configured.some(l=>l.id===choice))source={kind:'configured',id:sourceId,layer_id:choice};
  if(sourceKind==='catalog'&&availableTable.some(t=>t.id===table))source={kind:'catalog',id:sourceId,source_id:choice,table_id:table};
  if(sourceKind==='asset'&&assets.some(a=>a.path===choice))source={kind:'asset',id:sourceId,path:choice};
  if(!source)return;
  setDraft(d=>({...d,sources:[...d.sources,source!]}));setNodeSource(sourceId);setDataSource(sourceId);setSourceId('');setError('');
 }
 function layerNode(source:ProjectSource,title:string,id:string):ProjectNode{
   const base=source.kind==='configured'?inputs?.configured.find(l=>l.id===source.layer_id):undefined;
   return {kind:'layer',id,title,source_id:source.id,style:stripUnscopedAssets(normalizeStyle(base?.style)??defaultStyle()),visible:base?.visible??true,opacity:base?.opacity??1,blend_mode:base?.blend_mode??"normal",min_zoom:base?.min_zoom??0,max_zoom:base?.max_zoom??22,min_scale_denominator:base?.min_scale_denominator,max_scale_denominator:base?.max_scale_denominator,...(source.kind==='asset'&&isDemPath(source.path)?{hillshade:defaultHillshadeSettings(),blend_mode:'soft-light' as const,opacity:.65}:{})};
 }
 function addSourceLayer(source:ProjectSource){
   if(source.kind==='drawing'&&source.host_layer_id)return;
   if(!inputs||busy||uploadBusy||flat.length>=128)return;
   const title=Array.from(sourceLabel(source)).slice(0,100);while(new TextEncoder().encode(title.join('')).length>256)title.pop();
   setDraft(d=>flatNodes(d.nodes).length>=128?d:({...d,nodes:addNode(d.nodes,null,layerNode(source,title.join('')||source.id,newNodeId(d.nodes,'layer')))}));
   setSourceNotice('Слой добавлен в черновик. Сохраните данные.');setError('');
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
 const zoomChoices=(lo:number,hi:number)=>Array.from({length:Math.max(0,hi-lo+1)},(_,i)=>lo+i);
 function setNodeZoom(key:'min_zoom'|'max_zoom',zoom:number){
  if(!current||!zoomBounds||busy||!Number.isInteger(zoom)||zoom<zoomBounds[0]||zoom>zoomBounds[1]||key==='min_zoom'&&zoom>maxZoom||key==='max_zoom'&&zoom<minZoom)return;
  setDraft(d=>({...d,nodes:updateNode(d.nodes,current.node.id,n=>({...n,[key]:n.kind==='group'&&zoom===(key==='min_zoom'?0:22)?undefined:zoom}) as ProjectNode)}));setError('');
 }
 function sourceLabel(s:ProjectSource){return s.kind==='configured'?inputs?.configured.find(l=>l.id===s.layer_id)?.title??s.layer_id:s.kind==='catalog'?((inputs?.catalog.sources.find(c=>c.id===s.source_id)?.title??s.source_id)+' · '+s.table_id):s.kind==='drawing'?t('Рисуемый слой'):s.path.split('/').pop()??s.id;}
 function used(id:string){return flat.some(f=>f.node.kind==='layer'?f.node.source_id===id:f.node.query_source_id===id);}
 async function apply(next:ProjectDraft=draft){const invalid=validateProjectTree(next,inputs);if(invalid){setError(invalid);return;}setBusy(true);setError('');try{await p.onApply(next);}catch(e){setError(e instanceof Error?e.message:"Не удалось активировать проект");}finally{setBusy(false);}}
 function cancel(){if((!dirty&&!manualEdited)||window.confirm(t("Отменить несохранённые изменения?"))){if(p.mode==="data"){setDraft(p.initial);setSourceNotice('');setError("");}else p.onClose();}}
 function deleteCurrent(){if(!current)return;const count=current.node.kind==="group"?flatNodes(current.node.children).filter(f=>f.node.kind==="layer").length:1;if(!window.confirm(t("Удалить {kind} «{title}»{count} из проекта? Источники и файлы данных останутся.",{kind:t(current.node.kind==="group"?"группу":"слой"),title:current.node.title,count:current.node.kind==="group"&&count?t(" (слоёв: {count})",{count}):""})))return;void apply({...draft,nodes:removeNode(draft.nodes,current.node.id)});}
 function duplicateCurrent(){if(!current)return;const result=duplicateNode(draft.nodes,current.node.id);if(!result)return;void apply({...draft,nodes:result.nodes});}
 const content=<>
  <header className="structure-header"><div>{p.mode!=="data"&&<div className="eyebrow"><Layers3 size={15}/> {creating?t("НОВЫЙ УЗЕЛ"):filterOnly?t("ФИЛЬТР ОБЪЕКТОВ"):current?.node.kind==="group"?t("ГРУППА"):t("СЛОЙ")}</div>}<h2>{p.mode==="data"?t("Источники проекта"):creating?(nodeKind==="group"?t("Создать группу"):t("Добавить слой")):current?.node.title??t("Свойства")}</h2></div>{p.mode==="node"&&<button className="icon-btn" aria-label={t("Закрыть редактор структуры")} disabled={busy||uploadBusy||manualBusy} onClick={cancel}><X size={18}/></button>}</header>
  <div className="structure-content">
   {p.mode==="data"&&<><label className="field data-project-name">{t("Название проекта")}<input aria-label={t("Название текущего проекта")} value={draft.title} onChange={e=>setDraft(d=>({...d,title:e.target.value}))} maxLength={100}/></label>
   <div className="structure-grid data-grid">
    <section className="inspector-section source-tree-panel"><div className="section-title source-tree-heading"><Database size={16}/> {t("Источники (")}{visibleSources.length}) <button type="button" className="icon-btn" aria-label={t("Добавить данные")} title={t("Добавить данные")} onClick={()=>sourcePicker.current?.focus()}><Plus size={16}/></button></div>
      {loadError&&<div className="notice warning">{translateIssue(t,loadError)}</div>}
      <div className="structure-list source-tree">{(['configured','catalog','asset','drawing'] as const).map(kind=>{const members=visibleSources.filter(s=>s.kind===kind);if(!members.length)return null;return <details key={kind} open><summary><FolderOpen size={15}/> <span>{t(kind==='configured'?"Слои сервера":kind==='catalog'?"Подключения к базам":kind==='drawing'?"Рисуемые слои":"Файлы проекта")}</span><small>{members.length}</small></summary>{members.map(s=><div key={s.id} className="structure-row"><button className={'structure-node'+(dataSource===s.id?' selected':'')} onClick={()=>setDataSource(s.id)}><span><strong>{sourceLabel(s)}</strong><small>{s.id} · {s.kind==='configured'?t("Слой сервера · ")+s.layer_id:s.kind==='catalog'?'PostGIS · '+s.source_id+'/'+s.table_id:s.kind==='drawing'?t('Редактируемый')+' · '+t(({point:'Точка',line:'Линия',polygon:'Полигон'} as const)[s.geometry]):t("Файл · ")+s.path.split('/').pop()}</small></span></button><button aria-label={t("Удалить источник ")+s.id} disabled={used(s.id)} onClick={()=>setDraft(d=>({...d,sources:d.sources.filter(x=>x.id!==s.id)}))}><Trash2 size={14}/></button></div>)}</details>;})}</div>
      {sourceNotice&&<p className="small muted" role="status">{t(sourceNotice)}</p>}
      {sourceInfo&&<div className="data-source-info"><h3>{sourceLabel(sourceInfo)}</h3><div className="source-tree-actions"><span className="small muted">{t("Слои источника: {count}",{count:flat.filter(f=>f.node.kind==='layer'&&f.node.source_id===sourceInfo.id).length})}</span><button type="button" className="secondary" disabled={!inputs||busy||uploadBusy||flat.length>=128} onClick={()=>addSourceLayer(sourceInfo)}><Plus size={15}/> {t("Добавить на карту")}</button></div>{binding?metaError?<p className="notice warning">{translateIssue(t,metaError)}</p>:meta?<><dl className="metadata-grid"><dt>{t("Таблица")}</dt><dd>{meta.schema}.{meta.table}</dd><dt>{t("Геометрия")}</dt><dd>{meta.geometry_type??t("Не определена")}</dd><dt>{t("Координаты")}</dt><dd>EPSG:{meta.srid??'—'}</dd><dt>{t("Поле геометрии")}</dt><dd>{meta.geometry_column??'—'}</dd></dl><h4>{t("Доступные поля для условий")}</h4>{filterable(meta.columns).length?<ul className="source-attributes">{filterable(meta.columns).map(c=><li key={c.name}><strong>{c.name}</strong><span>{({integer:t("Целое число"),number:t("Число"),boolean:t("Да / нет"),text:t("Текст"),uuid:t("Идентификатор")} as Record<string,string>)[c.kind]??c.kind}</span></li>)}</ul>:<p className="small muted">{t("Скалярные поля для фильтра не найдены.")}</p>}</>:<p className="small muted">{t("Получаем сведения о таблице…")}</p>:sourceInfo.kind==='asset'?<p className="small muted">{t("Файл:")} {sourceInfo.path.split('/').pop()}. {assets.find(a=>a.path===sourceInfo.path)?assetTitle(assets.find(a=>a.path===sourceInfo.path)!):t("Файл сохранён в библиотеке проекта.")}</p>:<p className="small muted">{t("Слой локальной серверной карты. SQL-подключение не требуется.")}</p>}</div>}
      </section><section className="inspector-section"><div className="section-title"><Upload size={15}/> {t("Добавить данные")}</div>
      {inputs&&<ConnectionsPanel sources={inputs.catalog.sources} onSelect={(sid,tid)=>{setSourceKind("catalog");setChoice(sid);setTable(tid);setSourceId(suggestedSourceId(sid+"-"+tid,draft.sources));requestAnimationFrame(()=>sourceAliasInput.current?.focus());}}/>}
      <details className="inspector-section compact-upload" open><summary><Upload size={15}/> {t("Загрузить файл в библиотеку")}</summary>
       <details className="compact-upload-help"><summary>{t("Поддерживаемые форматы")}</summary><p className="small muted">{t("GeoJSON ≤ 8 МБ; GPKG (один слой), GeoTIFF, растровый MBTiles ≤ 32 МБ. MBTiles: PNG/JPEG, TMS, 256 px, ≤ 4096 тайлов.")}</p><p className="small muted">{t("Векторный MBTiles: настроенный источник сервера.")}</p><p className="small muted">{t("Файлы сохраняются сразу; подключения — после сохранения.")}</p></details>
       <label className="field">{t("Файл")}<input ref={fileInput} aria-label={t("Файл данных проекта")} type="file" accept={DATASET_FORMATS} disabled={uploadBusy} onChange={e=>{setUploadFile(e.target.files?.[0]??null);setGpkgCatalog(null);setGpkgLayer('');setUploadError('');setUploadMessage(null);}}/></label>
       {gpkg&&!gpkgCatalog?<button className="secondary wide" disabled={uploadBusy||!validUpload} onClick={()=>void inspectGeoPackage()}>{uploadBusy?t("Проверяем GeoPackage…"):t("Найти векторные слои")}</button>:<>
       {gpkg&&gpkgCatalog&&<><label className="field">{t("Векторный слой GeoPackage")}<select aria-label={t("Векторный слой GeoPackage")} value={gpkgLayer} disabled={uploadBusy} onChange={e=>{setGpkgLayer(e.target.value);setUploadError('');setUploadMessage(null);}}><option value="">{t("Выберите слой")}</option>{gpkgCatalog.layers.map(l=><option key={l.name} value={l.name}>{l.name} · {l.geometry_type} · EPSG:{l.source_epsg}</option>)}</select></label>
       <p className="small muted">{t("Выбранный слой преобразуется в WGS84 GeoJSON (до 8 МБ). Исходный контейнер не сохраняется.")} {gpkgCatalog.unsupported_layers>0?t("Недоступно слоёв: {count}.",{count:gpkgCatalog.unsupported_layers}):''}</p></>}
       <button className="secondary wide" disabled={!validUpload||uploadBusy||gpkg&&!gpkgLayer} onClick={()=>void uploadDataset()}>{uploadBusy?t("Проверяем и загружаем…"):t("Загрузить в библиотеку")}</button></>}
       {uploadFile&&(!uploadLimit(uploadFile.name)||uploadFile.size>uploadLimit(uploadFile.name)||!uploadFile.size)&&<p className="small warning-text">{t("Файл не соответствует допустимому формату или размеру.")}</p>}
       {uploadMessage&&<p role="status" className="small muted">{t(uploadMessage.created?"Файл сохранён. ":"Файл уже есть в библиотеке. ")}{uploadMessage.metadata.kind==="vector"?uploadMessage.metadata.feature_count+t(" объектов · ")+uploadMessage.metadata.geometry_type:uploadMessage.metadata.kind==="raster_tiles"?uploadMessage.metadata.tile_count+t(" тайлов · ")+'z'+uploadMessage.metadata.min_zoom+'–'+uploadMessage.metadata.max_zoom:uploadMessage.metadata.width+" × "+uploadMessage.metadata.height+t(" пикселей")}{uploadMessage.metadata.kind==="vector"&&uploadMessage.metadata.imported_from&&<> · {uploadMessage.metadata.imported_from.layer} · {uploadMessage.metadata.imported_from.source_crs} → EPSG:4326</>}{t(". Добавьте источник и используйте его в любом числе слоёв.")}</p>}
       {uploadError&&<p role="alert" className="notice warning">{translateIssue(t,uploadError)}</p>}
      </details>
      <label className="field">{t("Тип источника")}<select ref={sourcePicker} aria-label={t("Тип источника")} value={sourceKind} onChange={e=>{setSourceKind(e.target.value as ProjectSource['kind']);setChoice('');setTable('');}}><option value="configured">{t("Слой серверной карты")}</option><option value="catalog">{t("PostGIS из каталога")}</option><option value="asset">{t("Файл из библиотеки проекта")}</option></select></label>
      <label className="field">{t("Данные")}<select aria-label={t("Разрешённый источник")} value={choice} onChange={e=>{setChoice(e.target.value);setTable('');if(e.target.value)setSourceId(suggestedSourceId(e.target.value,draft.sources));}}><option value="">{t("Выберите")}</option>{sourceKind==='configured'?inputs?.configured.map(l=><option key={l.id} value={l.id}>{l.title} ({l.id}){l.vector_tile_layer?' · MBTiles / '+l.vector_tile_layer:''}</option>):sourceKind==='catalog'?inputs?.catalog.sources.map(s=><option key={s.id} value={s.id}>{s.title}</option>):assets.map(a=><option key={a.path} value={a.path}>{assetTitle(a)}</option>)}</select></label>
      {sourceKind==='catalog'&&<label className="field">{t("Таблица")}<select aria-label={t("Таблица PostGIS")} value={table} onChange={e=>{setTable(e.target.value);if(e.target.value)setSourceId(suggestedSourceId(e.target.value,draft.sources));}}><option value="">{t("Выберите таблицу")}</option>{availableTable.map(t=><option key={t.id} value={t.id}>{t.schema}.{t.table}</option>)}</select></label>}
      <label className="field">{t("Имя источника")}<input ref={sourceAliasInput} aria-label={t("Алиас источника")} value={sourceId} onChange={e=>setSourceId(e.target.value)} maxLength={80}/></label>
      <button className="secondary wide" disabled={uploadBusy||!inputs||!choice||sourceTaken||!validProjectId(sourceId)||sourceKind==='catalog'&&!table||draft.sources.length>=128} onClick={addSource}>{t("Добавить источник")}</button>
    </section>
   </div></>}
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
    <div className="field-grid"><button className="secondary" aria-label={t("Отрисовать узел выше")} disabled={moveProjectSibling(draft.nodes,current.node.id,1)===draft.nodes} onClick={()=>setDraft(d=>({...d,nodes:moveProjectSibling(d.nodes,current.node.id,1)}))}><ChevronUp size={15}/> {t("Выше")}</button><button className="secondary" aria-label={t("Отрисовать узел ниже")} disabled={moveProjectSibling(draft.nodes,current.node.id,-1)===draft.nodes} onClick={()=>setDraft(d=>({...d,nodes:moveProjectSibling(d.nodes,current.node.id,-1)}))}><ChevronDown size={15}/> {t("Ниже")}</button></div><p className="small muted">{t("Порядок в текущей группе.")}</p>
    {leaf&&projectLayerIsRaster(leaf,draft,inputs)&&<RasterDisplayOptions value={leaf.raster_display??base?.raster_display??defaultRasterDisplay()} disabled={busy} onChange={raster_display=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>n.kind==='layer'?{...n,raster_display}:n)}))} onReset={leaf.raster_display?()=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>{if(n.kind!=='layer')return n;const {raster_display:_,...rest}=n;return rest;})})):undefined}/>}
    <section className="inspector-section node-visibility" aria-label={t("Видимость")}>
     <div className="section-title">{t("Видимость")}</div>
     {zoomBounds?<><div className="node-zoom-controls"><label className="field">{t("От z")}<select aria-label={t("Минимальное приближение")} value={minZoom} disabled={busy} onChange={e=>setNodeZoom('min_zoom',Number(e.target.value))}>{zoomChoices(zoomBounds[0],Math.min(zoomBounds[1],maxZoom)).map(z=><option key={z} value={z}>z{z}</option>)}</select></label><span aria-hidden="true">–</span><label className="field">{t("До z")}<select aria-label={t("Максимальное приближение")} value={maxZoom} disabled={busy} onChange={e=>setNodeZoom('max_zoom',Number(e.target.value))}>{zoomChoices(Math.max(zoomBounds[0],minZoom),zoomBounds[1]).map(z=><option key={z} value={z}>z{z}</option>)}</select></label></div>
      {(zoomBounds[0]>0||zoomBounds[1]<22)&&<small className="muted">{t("Ограничение источника: z{min}–{max}",{min:zoomBounds[0],max:zoomBounds[1]})}</small>}
      {(effectiveZoom[0]!==minZoom||effectiveZoom[1]!==maxZoom)&&<small className="muted" role="status">{effectiveZoom[0]>effectiveZoom[1]?t("Нет общего диапазона"):t("С учётом групп: z{min}–{max}",{min:effectiveZoom[0],max:effectiveZoom[1]})}</small>}
     </>:<small className="warning-text">{t("Не удалось определить допустимые масштабы источника.")}</small>}
     <details className="node-scale-advanced"><summary>{t("Дополнительно · 1:N")}</summary><ScaleVisibilityOptions range={current.node} effective={effective} zoom={p.zoom} disabled={busy} onChange={patch=>{setDraft(d=>({...d,nodes:updateNode(d.nodes,current.node.id,n=>({...n,...patch}))}));setError('');}}/></details>
    </section>
    {leaf&&<CompositionOptions compact value={leaf.blend_mode} opacity={leaf.opacity} disabled={busy} onChange={patch=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>n.kind==='layer'?{...n,...patch}:n)}))}/>}
    {leaf&&projectLayerIsHillshade(leaf,draft,inputs)&&<details className="inspector-section"><summary>{t("Рельеф")}</summary>
     <HillshadeOptions value={leaf.hillshade??base?.hillshade??defaultHillshadeSettings()} disabled={busy} onChange={hillshade=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>n.kind==='layer'?{...n,hillshade}:n)}))}/>
     {leaf.hillshade&&<button className="secondary wide" disabled={busy} onClick={()=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>{if(n.kind!=='layer')return n;const {hillshade:_,...rest}=n;return rest;})}))}>{t("Восстановить настройки источника")}</button>}
    </details>}
    </>}<details className={"inspector-section"+(filterOnly?" focused-filter":"")} open={filterOnly||undefined}><summary>{ownQuery?t("Общий запрос"):filterOnly?t("Условия отбора"):t("Фильтр объектов и условия родителей")}</summary>
    {!!base?.filter&&<div className="filter-constraint"><strong>{t("Условие источника")}</strong><span>{filterSummary(base.filter)}</span></div>}
    {inherited.length>0&&<div className="style-block"><strong>{t("Условия родителей (действуют вместе)")}</strong>{inherited.map((entry,i)=><p key={i} className="small" style={{overflowWrap:'anywhere'}}>{entry.title}: {filterSummary(entry.filter)}</p>)}</div>}
    {!!current.node.filter&&<div className="style-block"><p className="small" style={{overflowWrap:'anywhere'}}>{t("Текущее условие:")} {filterSummary(current.node.filter)}</p><button className="text-button" onClick={()=>void apply({...draft,nodes:updateNode(draft.nodes,current.node.id,n=>{const {filter:_,...rest}=n;return rest as ProjectNode;})})}>{t("Снять фильтр")}</button></div>}
    {manualAvailable&&<div className="field-grid" role="group" aria-label={t("Режим запроса")}><button type="button" className={queryMode==='visual'?'primary':'secondary'} aria-pressed={queryMode==='visual'} disabled={manualBusy||busy} onClick={()=>{if(manualEdited&&!window.confirm(t("Отменить несохранённые изменения?")))return;setQueryMode('visual');setManualEdited(false);setManualError('');}}>{t("Конструктор")}</button><button type="button" className={queryMode==='manual'?'primary':'secondary'} aria-pressed={queryMode==='manual'} disabled={manualBusy||busy||queryMode==='manual'} onClick={openManual}>{t("SQL-WHERE вручную")}</button></div>}
    {queryMode==='manual'&&manualAvailable?<div className="style-block manual-query-editor">
     <label className="field">{t("SELECT с условиями WHERE")}<textarea aria-label={t("SQL-WHERE вручную")} spellCheck={false} rows={6} maxLength={8192} value={manualSql} disabled={busy||manualBusy} onChange={e=>{setManualSql(e.target.value);setManualEdited(true);setManualResult(null);setManualError('');}} style={{width:'100%',fontFamily:'monospace'}}/></label>
     <small className="muted">{t("Выбранная таблица, SELECT *, условия и один CTE. SQL преобразуется в безопасный фильтр.")}</small>
     <button type="button" className="secondary wide" disabled={manualBusy||busy||!manualSql.trim()} onClick={()=>void validateManual()}>{t("Проверить SQL-WHERE")}</button>
     {manualResult&&<><p role="status" className="small muted">{t("Проверено. Исходный SQL не выполнялся.")}</p><details><summary>{t("Параметризованный шаблон")}</summary><pre style={{whiteSpace:'pre-wrap',overflowWrap:'anywhere'}}>{manualResult.template.sql}</pre></details></>}
     {!filterOnly&&<button className="primary wide" disabled={!manualResult||manualBusy||busy} onClick={applyManual}>{t("Применить фильтр к карте")}</button>}
    </div>:!binding?<p className="small muted">{t("Нет совместимой таблицы PostGIS для фильтра.")}</p>:metaError?<p className="notice warning">{translateIssue(t,metaError)}</p>:!meta?<p className="small muted">{t("Загружаем метаданные таблицы…")}</p>:restoreError?<p className="notice warning">{translateIssue(t,restoreError)} {t("Условие сохранено без изменений. Чтобы создать новое, сначала явно снимите старое.")}</p>:currentFilter&&<>
      <FilterTreeBuilder columns={meta.columns} value={currentFilter} onChange={next=>{setFilterDraft(next);setError('');}} labelSuffix={t(" фильтра")} disabled={busy}/>
      {conditionError&&<p className="small warning-text">{t(conditionError)}</p>}
      {!filterOnly&&<button className="secondary wide" disabled={busy||!!conditionError} onClick={applyFilter}>{t("Применить фильтр к карте")}</button>}
      <p className="small muted">{t("Условия родителей остаются действующими.")}</p>
    </>}
    {manualError&&<p role="alert" className="notice warning">{translateIssue(t,manualError)}</p>}
   </details>{!filterOnly&&<div className="node-destructive-actions"><button className="secondary" disabled={busy||flat.length>=128} onClick={duplicateCurrent}>{t("Создать копию")}</button><button className="secondary danger-text" disabled={busy} onClick={deleteCurrent}><Trash2 size={15}/> {t("Удалить")} {current.node.kind==="group"?t("группу"):t("слой")}</button></div>}</section>}
   {error&&<div className="notice warning" role="alert">{translateIssue(t,error)}</div>}
  </div>
  <footer className="structure-footer"><button className="secondary" disabled={busy||uploadBusy||manualBusy} onClick={cancel}>{p.mode==="data"?t("Отменить изменения"):filterOnly?t("Закрыть"):t("Отмена")}</button>{filterOnly?<button className="primary" disabled={busy||manualBusy||(queryMode==='manual'&&manualAvailable?!manualResult:!currentFilter||!meta||!binding||!!conditionError)} onClick={queryMode==='manual'&&manualAvailable?applyManual:applyFilter}>{busy?t("Сохраняем…"):t("Применить фильтр к карте")}</button>:creating?<button className="primary" disabled={busy||!inputs||flat.length>=128||!nodeTitle.trim()||nodeKind==="layer"&&!effectiveNodeSource} onClick={addLayer}>{busy?t("Сохраняем…"):!inputs&&!loadError?t("Загрузка…"):nodeKind==="group"?t("Создать группу"):t("Добавить слой")}</button>:<button className="primary" disabled={busy||uploadBusy||!inputs||!dirty} onClick={()=>void apply()}>{busy?t("Сохраняем…"):p.mode==="data"?t("Сохранить данные"):t("Сохранить изменения")}</button>}</footer>
 </>;
 return p.mode==="data"?<section className="data-structure" aria-label={t("Данные проекта")}>{content}</section>:<dialog ref={ref} className="project-structure-modal focused-node-modal" aria-label={t("Редактор узла проекта")} onCancel={e=>{e.preventDefault();if(!busy&&!uploadBusy&&!manualBusy)cancel();}}>{content}</dialog>;
}
