import {useEffect,useRef,useState} from 'react';
import {Database,FolderPlus,Layers3,Trash2,X,ChevronUp,ChevronDown,Upload} from 'lucide-react';
import {CompositionOptions} from './CompositionOptions';
import {HillshadeOptions} from './HillshadeOptions';
import {FilterTreeBuilder} from './FilterTreeBuilder';
import {buildFilter,filterError,filterSummary,newCondition,restoreFilter,type FilterColumn,type FilterDraft} from '../filterDomain';
import {defaultHillshadeSettings} from '../hillshadeDomain';
import {getJson} from '../api';
import {normalizeStyle} from '../domain';
import {ScaleVisibilityOptions} from './ScaleVisibilityOptions';
import {moveProjectSibling} from '../projectDomain';
import {addNode,defaultStyle,flatNodes,moveNode,nodeBinding,removeNode,stripUnscopedAssets,updateNode,validProjectId,validateProjectTree,layerZoomBounds,effectiveScaleRange,configuredLayer,assetKind,assetTitle,uploadLimit,suggestedSourceId,DATASET_FORMATS,isGeoPackage,parseGeoPackageCatalog,type GeoPackageCatalog,type UploadedAsset,type ActiveInputs,type AssetRef} from '../projectEditDomain';
import type {ProjectDraft,ProjectNode,ProjectSource,Style} from '../types';
type Props={prefix:string;zoom:number;initial:ProjectDraft;onClose:()=>void;onApply:(draft:ProjectDraft)=>Promise<void>};
type Meta={columns:FilterColumn[]};
export function ProjectStructureEditor(p:Props){
 const ref=useRef<HTMLDialogElement>(null),[draft,setDraft]=useState<ProjectDraft>(p.initial),[inputs,setInputs]=useState<ActiveInputs|null>(null),[assets,setAssets]=useState<AssetRef[]>([]),[loadError,setLoadError]=useState(''),[error,setError]=useState(''),[busy,setBusy]=useState(false);
 const [sourceKind,setSourceKind]=useState<ProjectSource['kind']>('configured'),[sourceId,setSourceId]=useState(''),[choice,setChoice]=useState(''),[table,setTable]=useState(''),[nodeKind,setNodeKind]=useState<ProjectNode['kind']>('layer'),[nodeId,setNodeId]=useState(''),[nodeTitle,setNodeTitle]=useState(''),[nodeSource,setNodeSource]=useState(''),[parent,setParent]=useState(''),[selected,setSelected]=useState('');
 const [uploadFile,setUploadFile]=useState<File|null>(null),[uploadBusy,setUploadBusy]=useState(false),[uploadMessage,setUploadMessage]=useState(''),[uploadError,setUploadError]=useState(''),fileInput=useRef<HTMLInputElement>(null);
 const [gpkgCatalog,setGpkgCatalog]=useState<GeoPackageCatalog|null>(null),[gpkgLayer,setGpkgLayer]=useState('');
 const [metadata,setMetadata]=useState<{path:string;data:Meta}|null>(null),[metaError,setMetaError]=useState(''),[filterDraft,setFilterDraft]=useState<FilterDraft|null>(null),[filterOwner,setFilterOwner]=useState(''),[restoreError,setRestoreError]=useState('');
 useEffect(()=>{const dialog=ref.current;dialog?.showModal();return()=>dialog?.close();},[]);
 useEffect(()=>{const ctrl=new AbortController();Promise.all([getJson<ActiveInputs>(p.prefix+'/available-sources',ctrl.signal),getJson<{assets:AssetRef[]}>(p.prefix+'/assets',ctrl.signal)]).then(([a,b])=>{if(!ctrl.signal.aborted){setInputs(a);setAssets(b.assets.filter(x=>assetKind(x)!==null));}}).catch(e=>{if(!ctrl.signal.aborted)setLoadError('Источники недоступны: '+e.message)});return()=>ctrl.abort();},[p.prefix]);
 const flat=flatNodes(draft.nodes),groups=flat.filter(f=>f.node.kind==='group'),current=flat.find(f=>f.node.id===selected),binding=nodeBinding(current?.node,draft,inputs),bindingPath=binding?p.prefix+'/catalog/'+encodeURIComponent(binding.source_id)+'/'+encodeURIComponent(binding.table_id):'';
 const meta=metadata?.path===bindingPath?metadata.data:null;
 useEffect(()=>{setMetadata(null);setMetaError('');if(!bindingPath)return;const ctrl=new AbortController();getJson<Meta>(bindingPath,ctrl.signal).then(m=>{if(!ctrl.signal.aborted){if(!Array.isArray(m.columns))throw Error('Некорректные метаданные');setMetadata({path:bindingPath,data:m});}}).catch(e=>{if(!ctrl.signal.aborted)setMetaError('Метаданные таблицы недоступны: '+e.message)});return()=>ctrl.abort();},[bindingPath]);
 useEffect(()=>{setFilterOwner(current?.node.id??'');setFilterDraft(null);setRestoreError('');if(!current||!meta||!bindingPath)return;try{setFilterDraft(current.node.filter==null?newCondition(meta.columns):restoreFilter(current.node.filter));}catch(e){setRestoreError(e instanceof Error?e.message:'Сохранённое условие недоступно для редактирования.');}},[current?.node.id,current?.node.filter,meta,bindingPath]);
 const availableTable=inputs?.catalog.sources.find(s=>s.id===choice)?.tables??[],sourceTaken=draft.sources.some(s=>s.id===sourceId),nodeTaken=flat.some(f=>f.node.id===nodeId);
 const currentFilter=filterOwner===current?.node.id?filterDraft:null;
 const conditionError=currentFilter&&meta?filterError(currentFilter,meta.columns):'';
 const inherited:Array<{title:string;filter:unknown}>=[];for(let parentId=current?.parent;parentId;){const ancestor=flat.find(f=>f.node.id===parentId);if(!ancestor)break;if(ancestor.node.filter!=null)inherited.unshift({title:ancestor.node.title,filter:ancestor.node.filter});parentId=ancestor.parent;}

 const gpkg=!!uploadFile&&isGeoPackage(uploadFile.name);
 const validUpload=!!uploadFile&&!!uploadLimit(uploadFile.name)&&uploadFile.size>0&&uploadFile.size<=uploadLimit(uploadFile.name);
 function uploadFailure(status:number){
  const messages:Record<number,string>={400:'Файл не прошёл проверку. Проверьте выбранный слой, геометрию, координатную систему, каналы и размеры снимка.',404:'Проект не найден.',408:'Время загрузки истекло.',409:'Достигнут лимит файлов проекта или обнаружен конфликт. Данные не перезаписаны.',413:'Файл слишком большой.',415:'Допустимы GeoJSON, вектор GeoPackage и геопривязанный GeoTIFF.',429:'Импорт занят. Повторите позже.'};
  return Error(messages[status]??('Не удалось загрузить файл · HTTP '+status));
 }
 async function inspectGeoPackage(){
  if(!uploadFile||!gpkg||!validUpload||uploadBusy)return;
  setUploadBusy(true);setUploadError('');setUploadMessage('');setGpkgCatalog(null);setGpkgLayer('');
  try{
   const res=await fetch(p.prefix+'/assets/inspect?name='+encodeURIComponent(uploadFile.name),{method:'POST',headers:{'Content-Type':'application/octet-stream'},body:uploadFile});
   if(!res.ok)throw uploadFailure(res.status);
   const catalog=parseGeoPackageCatalog(await res.json());
   setGpkgCatalog(catalog);setGpkgLayer(catalog.layers.length===1?catalog.layers[0].name:'');
  }catch(e){setUploadError(e instanceof Error?e.message:'Не удалось определить слои GeoPackage');}
  finally{setUploadBusy(false);}
 }
 async function uploadDataset(){
  if(!uploadFile||uploadBusy||!validUpload||gpkg&&!gpkgCatalog?.layers.some(l=>l.name===gpkgLayer))return;
  setUploadBusy(true);setUploadError('');setUploadMessage('');
  try{
   const res=await fetch(p.prefix+'/assets/import?name='+encodeURIComponent(uploadFile.name)+(gpkg?'&layer='+encodeURIComponent(gpkgLayer):''),{method:'POST',headers:{'Content-Type':'application/octet-stream'},body:uploadFile});
   if(!res.ok)throw uploadFailure(res.status);
   const item:UploadedAsset=await res.json();
   if(!assetKind(item)||!item.metadata)throw Error('Некорректный ответ сервера');
   setAssets(previous=>[...previous.filter(a=>a.path!==item.path),item].sort((a,b)=>a.path.localeCompare(b.path)));
   setSourceKind('asset');setChoice(item.path);setSourceId(suggestedSourceId(item.path,draft.sources));setTable('');
   const meta=item.metadata;
   setUploadMessage((item.created?'Файл сохранён. ':'Файл уже есть в библиотеке. ')+(meta.kind==='vector'?meta.feature_count+' объектов · '+meta.geometry_type+(meta.imported_from?' · '+meta.imported_from.layer+' ('+meta.imported_from.source_crs+' → WGS84)':''):meta.width+' × '+meta.height+' пикселей')+'. Добавьте источник и используйте его в любом числе слоёв.');
   if(!gpkg){setUploadFile(null);if(fileInput.current)fileInput.current.value='';}
  }catch(e){setUploadError(e instanceof Error?e.message:'Не удалось загрузить файл');}
  finally{setUploadBusy(false);}
 }
 function addSource(){
  if(!inputs||sourceTaken||uploadBusy||!validProjectId(sourceId))return;let source:ProjectSource|undefined;
  if(sourceKind==='configured'&&inputs.configured.some(l=>l.id===choice))source={kind:'configured',id:sourceId,layer_id:choice};
  if(sourceKind==='catalog'&&availableTable.some(t=>t.id===table))source={kind:'catalog',id:sourceId,source_id:choice,table_id:table};
  if(sourceKind==='asset'&&assets.some(a=>a.path===choice))source={kind:'asset',id:sourceId,path:choice};
  if(!source)return;
  setDraft(d=>({...d,sources:[...d.sources,source!]}));setNodeSource(sourceId);setSourceId('');setError('');
 }
 function addLayer(){
  if(nodeTaken||!validProjectId(nodeId)||!nodeTitle.trim()||parent&&!groups.some(g=>g.node.id===parent))return;let node:ProjectNode;
  if(nodeKind==='group')node={kind:'group',id:nodeId,title:nodeTitle.trim(),children:[]};
  else {
   const source=draft.sources.find(s=>s.id===nodeSource);if(!source)return;
   const base=source.kind==='configured'?inputs?.configured.find(l=>l.id===source.layer_id):undefined;
   node={kind:'layer',id:nodeId,title:nodeTitle.trim(),source_id:source.id,style:stripUnscopedAssets(normalizeStyle(base?.style)??defaultStyle()),visible:base?.visible??true,opacity:base?.opacity??1,blend_mode:base?.blend_mode??"normal",min_zoom:base?.min_zoom??0,max_zoom:base?.max_zoom??22,min_scale_denominator:base?.min_scale_denominator,max_scale_denominator:base?.max_scale_denominator};
  }
  setDraft(d=>({...d,nodes:addNode(d.nodes,parent||null,node)}));setSelected(nodeId);setNodeId('');setNodeTitle('');setError('');
 }
 function applyFilter(){
  if(!current||!currentFilter||!meta||!binding)return;
  try{const filter=buildFilter(currentFilter,meta.columns);setDraft(d=>({...d,nodes:updateNode(d.nodes,current.node.id,n=>({...n,filter}))}));setError('');}
  catch(e){setError(e instanceof Error?e.message:'Проверьте условия.');}
 }
 const leaf=current?.node.kind==='layer'?current.node:null,zoomBounds=leaf?layerZoomBounds(leaf,draft,inputs):null;
 const base=leaf?configuredLayer(leaf,draft,inputs):undefined;
 const effective=current?effectiveScaleRange(current.node.id,draft,inputs):{};
 const zoomChoices=(lo:number,hi:number)=>Array.from({length:Math.max(0,hi-lo+1)},(_,i)=>lo+i);
 function setLayerZoom(key:'min_zoom'|'max_zoom',zoom:number){
  if(!leaf||!zoomBounds||!Number.isInteger(zoom)||zoom<zoomBounds[0]||zoom>zoomBounds[1]||key==='min_zoom'&&zoom>leaf.max_zoom||key==='max_zoom'&&zoom<leaf.min_zoom)return;
  setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>n.kind==='layer'?{...n,[key]:zoom}:n)}));setError('');
 }
 function used(id:string){return flat.some(f=>f.node.kind==='layer'&&f.node.source_id===id);}
 async function apply(){const invalid=validateProjectTree(draft,inputs);if(invalid){setError(invalid);return;}setBusy(true);setError('');try{await p.onApply(draft);}catch(e){setError(e instanceof Error?e.message:'Не удалось активировать проект');}finally{setBusy(false);}}
 return <dialog ref={ref} className="project-structure-modal" aria-label="Редактор структуры проекта" onCancel={e=>{e.preventDefault();if(!busy&&!uploadBusy)p.onClose();}}>
  <header className="structure-header"><div><div className="eyebrow"><Layers3 size={15}/> СТРУКТУРА ПРОЕКТА</div><h2>{draft.title}</h2></div><button className="icon-btn" aria-label="Закрыть редактор структуры" disabled={busy||uploadBusy} onClick={p.onClose}><X size={18}/></button></header>
  <div className="structure-content">
   <p className="small muted">Источники можно переиспользовать во многих слоях. Файлы сохраняются в библиотеке этого проекта сразу; изменения дерева вступают в силу после активации. Для PostGIS доступны типизированные фильтры, без произвольного SQL.</p>
   <div className="structure-grid">
    <section className="inspector-section"><div className="section-title"><Database size={16}/> Источники ({draft.sources.length})</div>
      {loadError&&<div className="notice warning">{loadError}</div>}
      <div className="structure-list">{draft.sources.map(s=><div key={s.id} className="structure-row"><span><strong>{s.id}</strong><small>{s.kind==='configured'?s.layer_id:s.kind==='catalog'?s.source_id+'/'+s.table_id:s.path}</small></span><button aria-label={'Удалить источник '+s.id} disabled={used(s.id)} onClick={()=>setDraft(d=>({...d,sources:d.sources.filter(x=>x.id!==s.id)}))}><Trash2 size={14}/></button></div>)}</div>
      <details className="inspector-section"><summary><Upload size={15}/> Загрузить данные в проект</summary>
       <p className="small muted">GeoJSON (WGS84, до 8 МБ), GeoPackage (один выбранный векторный слой, до 32 МБ), геопривязанный GeoTIFF (8 бит, до 32 МБ). JPG/PNG без привязки и архивы не поддерживаются.</p>
       <label className="field">Файл<input ref={fileInput} aria-label="Файл данных проекта" type="file" accept={DATASET_FORMATS} disabled={uploadBusy} onChange={e=>{setUploadFile(e.target.files?.[0]??null);setGpkgCatalog(null);setGpkgLayer('');setUploadError('');setUploadMessage('');}}/></label>
       {gpkg&&!gpkgCatalog?<button className="secondary wide" disabled={uploadBusy||!validUpload} onClick={()=>void inspectGeoPackage()}>{uploadBusy?'Проверяем GeoPackage…':'Найти векторные слои'}</button>:<>
       {gpkg&&gpkgCatalog&&<><label className="field">Векторный слой GeoPackage<select aria-label="Векторный слой GeoPackage" value={gpkgLayer} disabled={uploadBusy} onChange={e=>{setGpkgLayer(e.target.value);setUploadError('');setUploadMessage('');}}><option value="">Выберите слой</option>{gpkgCatalog.layers.map(l=><option key={l.name} value={l.name}>{l.name} · {l.geometry_type} · EPSG:{l.source_epsg}</option>)}</select></label>
       <p className="small muted">Слой будет преобразован в WGS84 GeoJSON (до 8 МБ), исходный контейнер не сохраняется. {gpkgCatalog.unsupported_layers>0?'Недоступно слоёв: '+gpkgCatalog.unsupported_layers+'.':''}</p></>}
       <button className="secondary wide" disabled={!validUpload||uploadBusy||gpkg&&!gpkgLayer} onClick={()=>void uploadDataset()}>{uploadBusy?'Проверяем и загружаем…':'Загрузить в библиотеку'}</button></>}
       {uploadFile&&(!uploadLimit(uploadFile.name)||uploadFile.size>uploadLimit(uploadFile.name)||!uploadFile.size)&&<p className="small warning-text">Файл не соответствует допустимому формату или размеру.</p>}
       {uploadMessage&&<p role="status" className="small muted">{uploadMessage}</p>}
       {uploadError&&<p role="alert" className="notice warning">{uploadError}</p>}
      </details>
      <label className="field">Тип источника<select aria-label="Тип источника" value={sourceKind} onChange={e=>{setSourceKind(e.target.value as ProjectSource['kind']);setChoice('');setTable('');}}><option value="configured">Слой серверной карты</option><option value="catalog">PostGIS из каталога</option><option value="asset">Файл из библиотеки проекта</option></select></label>
      <label className="field">Данные<select aria-label="Разрешённый источник" value={choice} onChange={e=>{setChoice(e.target.value);setTable('');}}><option value="">Выберите</option>{sourceKind==='configured'?inputs?.configured.map(l=><option key={l.id} value={l.id}>{l.title} ({l.id})</option>):sourceKind==='catalog'?inputs?.catalog.sources.map(s=><option key={s.id} value={s.id}>{s.title}</option>):assets.map(a=><option key={a.path} value={a.path}>{assetTitle(a)}</option>)}</select></label>
      {sourceKind==='catalog'&&<label className="field">Таблица<select aria-label="Таблица PostGIS" value={table} onChange={e=>setTable(e.target.value)}><option value="">Выберите таблицу</option>{availableTable.map(t=><option key={t.id} value={t.id}>{t.schema}.{t.table}</option>)}</select></label>}
      <label className="field">Алиас источника<input aria-label="Алиас источника" value={sourceId} onChange={e=>setSourceId(e.target.value)} maxLength={80}/></label>
      <button className="secondary wide" disabled={uploadBusy||!inputs||!choice||sourceTaken||!validProjectId(sourceId)||sourceKind==='catalog'&&!table||draft.sources.length>=128} onClick={addSource}>Добавить источник</button>
    </section>
    <section className="inspector-section"><div className="section-title"><FolderPlus size={16}/> Дерево слоёв ({flat.length})</div>
     <div className="structure-list">{flat.map(f=><div key={f.node.id} className={'structure-row'+(selected===f.node.id?' selected':'')} style={{paddingLeft:Math.min(7,f.depth)*12}}><button className="structure-node" onClick={()=>setSelected(f.node.id)}><span><strong>{f.node.kind==='group'?'▾ ':''}{f.node.title}</strong><small>{f.node.id}{f.node.filter?' · фильтр':''}</small></span></button><button aria-label={'Удалить узел '+f.node.id} disabled={f.node.kind==='group'&&f.node.children.length>0} onClick={()=>{setDraft(d=>({...d,nodes:removeNode(d.nodes,f.node.id)}));if(selected===f.node.id)setSelected('');if(parent===f.node.id)setParent('');}}><Trash2 size={14}/></button></div>)}</div>
     <label className="field">Тип узла<select aria-label="Тип узла" value={nodeKind} onChange={e=>setNodeKind(e.target.value as ProjectNode['kind'])}><option value="layer">Слой</option><option value="group">Группа</option></select></label>
     <label className="field">Родительская группа<select aria-label="Родительская группа" value={parent} onChange={e=>setParent(e.target.value)}><option value="">Корень</option>{groups.map(g=><option key={g.node.id} value={g.node.id}>{g.node.title}</option>)}</select></label>
     <label className="field">Идентификатор узла<input aria-label="Идентификатор узла" value={nodeId} onChange={e=>setNodeId(e.target.value)} maxLength={80}/></label>
     <label className="field">Название узла<input aria-label="Название узла" value={nodeTitle} onChange={e=>setNodeTitle(e.target.value)} maxLength={100}/></label>
     {nodeKind==='layer'&&<label className="field">Источник для слоя<select aria-label="Источник слоя" value={nodeSource} onChange={e=>setNodeSource(e.target.value)}><option value="">Выберите</option>{draft.sources.map(s=><option key={s.id} value={s.id}>{s.id}</option>)}</select></label>}
     <button className="secondary wide" disabled={flat.length>=128||!!parent&&!groups.some(g=>g.node.id===parent)||!validProjectId(nodeId)||nodeTaken||!nodeTitle.trim()||nodeKind==='layer'&&!draft.sources.some(s=>s.id===nodeSource)} onClick={addLayer}>Добавить {nodeKind==='group'?'группу':'слой'}</button>
    </section>
   </div>
   {current&&<section className="inspector-section"><div className="section-title">Свойства: {current.node.title}</div>
    <label className="field">Название<input value={current.node.title} aria-label="Название выбранного узла" onChange={e=>setDraft(d=>({...d,nodes:updateNode(d.nodes,current.node.id,n=>({...n,title:e.target.value}))}))}/></label>
    <label className="field">Переместить в группу<select aria-label="Переместить узел" value={current.parent??''} onChange={e=>setDraft(d=>({...d,nodes:moveNode(d.nodes,current.node.id,e.target.value||null)}))}><option value="">Корень</option>{groups.filter(g=>g.node.id!==current.node.id&&!(current.node.kind==='group'&&flatNodes(current.node.children).some(n=>n.node.id===g.node.id))).map(g=><option key={g.node.id} value={g.node.id}>{g.node.title}</option>)}</select></label>
    <div className="field-grid"><button className="secondary" aria-label="Отрисовать узел выше" disabled={moveProjectSibling(draft.nodes,current.node.id,1)===draft.nodes} onClick={()=>setDraft(d=>({...d,nodes:moveProjectSibling(d.nodes,current.node.id,1)}))}><ChevronUp size={15}/> Выше</button><button className="secondary" aria-label="Отрисовать узел ниже" disabled={moveProjectSibling(draft.nodes,current.node.id,-1)===draft.nodes} onClick={()=>setDraft(d=>({...d,nodes:moveProjectSibling(d.nodes,current.node.id,-1)}))}><ChevronDown size={15}/> Ниже</button></div><p className="small muted">Порядок меняется среди соседних узлов. Группа перемещается целиком; слой остаётся в своей группе и сохраняет наследуемые фильтры.</p>
    {leaf&&<><div className="section-title">Масштабы видимости слоя</div>{zoomBounds?<><div className="field-grid"><label className="field">Минимальный масштаб слоя<select aria-label="Минимальный масштаб слоя" value={leaf.min_zoom} onChange={e=>setLayerZoom('min_zoom',Number(e.target.value))}>{zoomChoices(zoomBounds[0],Math.min(zoomBounds[1],leaf.max_zoom)).map(z=><option key={z} value={z}>z{z}</option>)}</select></label><label className="field">Максимальный масштаб слоя<select aria-label="Максимальный масштаб слоя" value={leaf.max_zoom} onChange={e=>setLayerZoom('max_zoom',Number(e.target.value))}>{zoomChoices(Math.max(zoomBounds[0],leaf.min_zoom),zoomBounds[1]).map(z=><option key={z} value={z}>z{z}</option>)}</select></label></div><p className="small muted">Слой виден от z{leaf.min_zoom} до z{leaf.max_zoom} включительно; допустимо источником z{zoomBounds[0]}–{zoomBounds[1]}. При меньшем z карта более обзорная. Применяется к XYZ, WMS и ZIP после активации.</p></>:<p className="small warning-text">Не удалось определить допустимые масштабы источника.</p>}</>}
    {leaf&&<CompositionOptions value={leaf.blend_mode} opacity={leaf.opacity} disabled={busy} onChange={patch=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>n.kind==='layer'?{...n,...patch}:n)}))}/>}
    <ScaleVisibilityOptions range={current.node} effective={effective} zoom={p.zoom} onChange={patch=>{setDraft(d=>({...d,nodes:updateNode(d.nodes,current.node.id,n=>({...n,...patch}))}));setError('');}}/>
    {leaf&&base?.kind==='hillshade'&&<>
     <HillshadeOptions value={leaf.hillshade??base.hillshade??defaultHillshadeSettings()} disabled={busy} onChange={hillshade=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>n.kind==='layer'?{...n,hillshade}:n)}))}/>
     {leaf.hillshade&&<button className="secondary wide" disabled={busy} onClick={()=>setDraft(d=>({...d,nodes:updateNode(d.nodes,leaf.id,n=>{if(n.kind!=='layer')return n;const {hillshade:_,...rest}=n;return rest;})}))}>Восстановить настройки источника</button>}
     <p className="small muted">Поместите отмывку над цветным рельефом и настройте композицию: например, мягкий свет или умножение.</p>
    </>}
    <div className="section-title">Фильтр объектов</div>
    {inherited.length>0&&<div className="style-block"><strong>Условия родителей (действуют вместе)</strong>{inherited.map((entry,i)=><p key={i} className="small" style={{overflowWrap:'anywhere'}}>{entry.title}: {filterSummary(entry.filter)}</p>)}</div>}
    {!!current.node.filter&&<div className="style-block"><p className="small" style={{overflowWrap:'anywhere'}}>Текущее условие: {filterSummary(current.node.filter)}</p><button className="text-button" onClick={()=>setDraft(d=>({...d,nodes:updateNode(d.nodes,current.node.id,n=>{const {filter:_,...rest}=n;return rest as ProjectNode;})}))}>Снять фильтр</button></div>}
    {!binding?<p className="small muted">Для фильтра нужна одна совместимая таблица PostGIS во всех слоях узла. Файлы проекта не поддерживают фильтры PostGIS.</p>:metaError?<p className="notice warning">{metaError}</p>:!meta?<p className="small muted">Загружаем метаданные таблицы…</p>:restoreError?<p className="notice warning">{restoreError} Условие сохранено без изменений. Чтобы создать новое, сначала явно снимите старое.</p>:currentFilter&&<>
      <FilterTreeBuilder columns={meta.columns} value={currentFilter} onChange={next=>{setFilterDraft(next);setError('');}} labelSuffix=" фильтра" disabled={busy}/>
      {conditionError&&<p className="small warning-text">{conditionError}</p>}
      <button className="secondary wide" disabled={busy||!!conditionError} onClick={applyFilter}>{current.node.filter?'Обновить фильтр':'Добавить фильтр'}</button>
      <p className="small muted">Сначала сохраните условие в этом редакторе, затем активируйте структуру проекта. Фильтры групп и исходной таблицы не изменяются.</p>
    </>}
   </section>}
   {error&&<div className="notice warning" role="alert">{error}</div>}
  </div>
  <footer className="structure-footer"><button className="secondary" disabled={busy||uploadBusy} onClick={p.onClose}>Отмена</button><button className="primary" disabled={busy||uploadBusy||!inputs} onClick={()=>void apply()}>{busy?'Проверяем…':'Активировать изменения'}</button></footer>
 </dialog>;
}
