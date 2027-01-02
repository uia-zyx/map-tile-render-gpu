import {useEffect,useLayoutEffect,useRef,useState,type RefObject} from 'react';
import {Database,File,Folder,FolderOpen,Upload,Search,RefreshCw,ChevronRight,ChevronLeft,Mountain,Plus,Check,Copy} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {getJson} from '../../api/client';
import {assetKind,isDemPath,type AssetRef} from '../../domain/project/projectEditDomain';
import type {SharedDem} from '../../domain/types';
import './storeExplorer.css';

export type StoreFile={id:string;name:string;path:string;kind:string;size_bytes:number;ready:boolean;import_required:boolean;unsupported_reason?:string};
export type PreparedPbf={generation:string;match_kind:'snapshot'|'merged_input';tables:{source_id:string;table_id:string;geometry_type:string}[]};
export type ArchiveLayer={id:string;fields:Record<string,string>;min_zoom:number;max_zoom:number;bounds?:number[]|null};
type ArchiveInspection={kind:'raster';format:string;tile_size:number;min_zoom:number;max_zoom:number}|{kind:'vector';layers:ArchiveLayer[]};
type Entry=StoreFile&{scope:'shared'|'project'};
type BrowserRow={folder:string;entry:Entry|null};
type BrowseRow={kind:'folder';name:string;path:string}|{kind:'file';file:StoreFile};
type BrowsePage={key:string;rows:BrowserRow[];total:number;next:string|null};
// Navigation belongs to this Studio instance, not to an editor revision.
// Cache only view state, never file metadata or readiness/validation responses.
export type StoreNavigation={scope:'shared'|'project';folder:string;query:string;selected:string;page:number;cursors:(string|null)[]};
type Props={navigation?:RefObject<StoreNavigation|null>;assets:AssetRef[];selectedPaths:Set<string>;hillshadePaths?:Set<string>;disabled:boolean;uploadDisabled?:boolean;onAdd:(entry:Entry,layer?:ArchiveLayer)=>void;selectedVectorLayers?:Map<string,Set<string>>;onPrepared?:(prepared:PreparedPbf)=>void;terrain?:SharedDem|null;onTerrain?:(value:SharedDem|null,addHillshade?:boolean)=>void;onAdvancedUpload?:()=>void};
const validStoreFile=(v:unknown):v is StoreFile=>{
 const x=v as StoreFile;
 return !!x&&typeof x.id==='string'&&typeof x.name==='string'&&typeof x.path==='string'&&x.path.startsWith('store:')&&typeof x.kind==='string'&&Number.isFinite(x.size_bytes)&&x.size_bytes>=0&&typeof x.ready==='boolean'&&typeof x.import_required==='boolean';
};
// Only base64url UTF-8 bytes reach the terminal. The selected filename may
// contain spaces, Cyrillic, apostrophes or shell metacharacters, none of
// which should ever be interpreted by PowerShell, CMD or a POSIX shell.
export function sharedPbfStoreId(path:string):string{
 return btoa(String.fromCharCode(...new TextEncoder().encode(path))).replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'');
}
export function sharedPbfLaunchCommand(path:string):string{
 return 'python tools/start_renderer.py --example --pbf-store-id '+sharedPbfStoreId(path);
}
function PbfLaunchCommand({path}:{path:string}){
 const {t}=useTranslation();const [copied,setCopied]=useState(false),[composeCopied,setComposeCopied]=useState(false);const field=useRef<HTMLTextAreaElement>(null),composeField=useRef<HTMLTextAreaElement>(null);
 const command=sharedPbfLaunchCommand(path),selection='MAP_PBF_STORE_ID='+sharedPbfStoreId(path);
 return <div className="store-pbf-launch"><p>{t('Этот PBF не соответствует текущему импорту. Команда из корня репозитория проверит файл, подготовит или повторно подключит регион и перезапустит renderer. Прежнее поколение и проекты сохранятся.')}</p><label className="field">{t('Команда запуска')}<textarea ref={field} readOnly rows={3} value={command} onFocus={e=>e.target.select()}/></label><button type="button" className="secondary" onClick={async()=>{try{await navigator.clipboard.writeText(command);setCopied(true);}catch{field.current?.focus();field.current?.select();}}}><Copy size={15}/> {t(copied?'Скопировано':'Копировать команду')}</button>
 <details className="store-compose-help"><summary>{t('Python не запускается? Docker Compose')}</summary><p>{t('Добавьте или замените только эту строку в examples/.env.local. Сохраните остальные настройки, включая пароли. Это выбор того же файла Store, даже во вложенной папке.')}</p><label className="field">{t('Строка для .env.local')}<textarea ref={composeField} readOnly rows={2} value={selection} onFocus={e=>e.target.select()}/></label><button type="button" className="secondary" onClick={async()=>{try{await navigator.clipboard.writeText(selection);setComposeCopied(true);}catch{composeField.current?.focus();composeField.current?.select();}}}><Copy size={15}/> {t(composeCopied?'Скопировано':'Копировать строку')}</button><p>{t('Сначала проверьте PBF без остановки карты, затем запустите тот же профиль CPU или GPU. Python на компьютере не требуется.')}</p><a href="https://github.com/uia-zyx/rust-map-studio/blob/main/examples/README.md#store-without-python" target="_blank" rel="noopener noreferrer">{t('Инструкция: смена региона через Compose')}</a></details></div>;
}
const displayPath=(f:Entry)=>f.scope==='shared'?f.path.slice(6):f.path;
const formatSize=(n:number)=>n>=1024**3?(n/1024**3).toFixed(1)+' GB':n>=1024**2?(n/1024**2).toFixed(1)+' MB':n>=1024?(n/1024).toFixed(1)+' KB':n+' B';
export function StoreExplorer({assets,selectedPaths,hillshadePaths,disabled,uploadDisabled,onAdd,onPrepared,terrain,onTerrain,onAdvancedUpload,navigation,selectedVectorLayers}:Props){
 const {t}=useTranslation();
 const [shared,setShared]=useState<BrowsePage|null>(null),[cursors,setCursors]=useState<(string|null)[]>(()=>navigation?.current?.cursors??[null]),[scope,setScope]=useState<'shared'|'project'>(()=>navigation?.current?.scope??'shared'),[folder,setFolder]=useState(()=>navigation?.current?.folder??''),[query,setQuery]=useState(()=>navigation?.current?.query??''),[selected,setSelected]=useState(()=>navigation?.current?.selected??''),[page,setPage]=useState(()=>navigation?.current?.page??0),[loading,setLoading]=useState(true),[error,setError]=useState(''),[uploading,setUploading]=useState(false),[uploadStatus,setUploadStatus]=useState(''),[dragging,setDragging]=useState(false),[refresh,setRefresh]=useState(0);
 const [archive,setArchive]=useState<{path:string;data?:ArchiveInspection;error?:string}|null>(null),[archiveLayer,setArchiveLayer]=useState('');
 const [pbf,setPbf]=useState<{path:string;prepared:PreparedPbf|null;error?:string}|null>(null),[checkingPbf,setCheckingPbf]=useState(false);const pbfAbort=useRef<AbortController|null>(null);
 const [terrainPanel,setTerrainPanel]=useState(false),[terrainKind,setTerrainKind]=useState<'dtm'|'dsm'|''>(''),[terrainConfirmed,setTerrainConfirmed]=useState(false),[approx,setApprox]=useState(false),[addHillshade,setAddHillshade]=useState(true);
 const file=useRef<HTMLInputElement>(null),uploadAbort=useRef<AbortController|null>(null),dragDepth=useRef(0);
 // Commit navigation synchronously after a rendered change, before a saved
 // revision unmounts the editor. Project changes create a fresh Studio/ref.
 useLayoutEffect(()=>{if(navigation)navigation.current={scope,folder,query,selected,page,cursors};},[navigation,scope,folder,query,selected,page,cursors]);
 const term=query.trim().toLocaleLowerCase();
 const requestKey=JSON.stringify([folder,term,page,cursors[page]??null,refresh]);
 useEffect(()=>{
  if(scope!=='shared'){setLoading(false);return;}
  const controller=new AbortController();setLoading(true);setError('');
  const timer=window.setTimeout(()=>void (async()=>{
   try{
    const q=new URLSearchParams({limit:'12',folder:folder.replace(/\/$/,'')});if(term)q.set('q',term);const after=cursors[page];if(after)q.set('after',after);
    const result:{entries:BrowseRow[];total:number;next_cursor:string|null}=await getJson('/api/store/browse?'+q.toString(),controller.signal);
    if(!Array.isArray(result.entries)||result.entries.length>12||!Number.isSafeInteger(result.total)||result.total<result.entries.length||!(result.next_cursor===null||typeof result.next_cursor==='string'&&result.next_cursor!==after&&result.entries.length===12))throw Error('Invalid store page');
    const rows:BrowserRow[]=result.entries.map(row=>{
     if(row.kind==='file'&&validStoreFile(row.file))return {folder:'',entry:{...row.file,scope:'shared'}};
     if(row.kind==='folder'&&!term&&typeof row.name==='string'&&row.name&&!row.name.includes('/')&&row.path===folder+row.name)return {folder:row.name,entry:null};
     throw Error('Invalid store entry');
    });
    if(!controller.signal.aborted)setShared({key:requestKey,rows,total:result.total,next:result.next_cursor});
   }catch(e){if(!controller.signal.aborted)setError(e instanceof Error?e.message:String(e));}
   finally{if(!controller.signal.aborted)setLoading(false);}
  })(),term?150:0);
  return ()=>{clearTimeout(timer);controller.abort();};
 },[scope,requestKey]);
 useEffect(()=>()=>{uploadAbort.current?.abort();pbfAbort.current?.abort();},[]);
 const projectEntries:Entry[]=assets.filter(a=>assetKind(a)).map(a=>({...a,id:a.path,name:a.path.split('/').pop()??a.path,kind:isDemPath(a.path)?'dem':assetKind(a)==='vector'?'geojson':a.path.endsWith('.mbtiles')?'mbtiles':'geotiff',ready:true,import_required:false,scope:'project'}));
 const folders=new Set<string>();
 const visible=projectEntries.filter(f=>{
  const path=displayPath(f);if(term)return path.toLocaleLowerCase().includes(term)||f.name.toLocaleLowerCase().includes(term);
  if(!path.startsWith(folder))return false;const rest=path.slice(folder.length),slash=rest.indexOf('/');
  if(slash!==-1){folders.add(rest.slice(0,slash));return false;}return true;
 }).sort((a,b)=>a.name.localeCompare(b.name,undefined,{numeric:true}));
 const projectRows:BrowserRow[]=[...[...folders].sort((a,b)=>a.localeCompare(b)).map(name=>({folder:name,entry:null})),...visible.map(entry=>({folder:'',entry}))];
 const serverPage=shared?.key===requestKey?shared:null;
 const totalPages=scope==='shared'?Math.max(page+1,Math.ceil((serverPage?.total??0)/12)):Math.max(1,Math.ceil(projectRows.length/12));
 const currentPage=scope==='shared'?page:Math.min(page,totalPages-1);
 const rows=scope==='shared'?serverPage?.rows??[]:projectRows.slice(currentPage*12,(currentPage+1)*12);
 const current=rows.find(row=>row.entry?.id===selected)?.entry??null;
 const isSharedArchive=current?.scope==='shared'&&current.kind==='mbtiles'&&current.ready;
 useEffect(()=>{
  setArchive(null);setArchiveLayer('');
  if(!isSharedArchive||!current)return;
  const controller=new AbortController(),path=current.path;
  void getJson<ArchiveInspection>('/api/store/mbtiles/inspect?'+new URLSearchParams({path}),controller.signal).then(data=>{
   if(controller.signal.aborted)return;
   if(data.kind==='vector'&&Array.isArray(data.layers)&&data.layers.length>0&&data.layers.every(l=>typeof l.id==='string'&&l.fields&&Number.isInteger(l.min_zoom)&&Number.isInteger(l.max_zoom))){setArchive({path,data});setArchiveLayer(data.layers.find(l=>!selectedVectorLayers?.get(path)?.has(l.id))?.id??data.layers[0].id);}
   else if(data.kind==='raster'&&typeof data.format==='string'&&Number.isInteger(data.tile_size)){setArchive({path,data});}
   else throw Error('Invalid archive metadata');
  }).catch(e=>{if(!controller.signal.aborted)setArchive({path,error:e instanceof Error?e.message:String(e)});});
  return ()=>controller.abort();
 },[current?.path,isSharedArchive]);
 const inspected=archive?.path===current?.path?archive:null;
 const choiceLayer=inspected?.data?.kind==='vector'?inspected.data.layers.find(l=>l.id===archiveLayer):undefined;
 const selectedConnected=!!current&&(selectedPaths.has(current.path)||!!choiceLayer&&!!selectedVectorLayers?.get(current.path)?.has(choiceLayer.id));
 const archiveBlocked=!!isSharedArchive&&(!inspected?.data||inspected.data.kind==='vector'&&!choiceLayer);
 const pending=scope==='shared'&&(loading||!serverPage&&!error);
 const canNext=scope==='shared'?!!serverPage?.next:currentPage+1<totalPages;
 const resetPages=()=>{setCursors([null]);setPage(0);};
 const previous=()=>{setSelected('');setPage(Math.max(0,currentPage-1));};
 const next=()=>{if(!canNext)return;setSelected('');if(scope==='shared')setCursors(old=>[...old.slice(0,page+1),serverPage!.next]);setPage(currentPage+1);};
 useEffect(()=>{pbfAbort.current?.abort();setCheckingPbf(false);setPbf(null);setTerrainPanel(false);setTerrainKind('');setTerrainConfirmed(false);setApprox(false);setAddHillshade(true);},[current?.path]);
 async function resolvePbf(){
  if(!current||current.kind!=='osm_pbf'||checkingPbf)return;
  pbfAbort.current?.abort();const ctrl=new AbortController();pbfAbort.current=ctrl;const path=current.path;setCheckingPbf(true);setPbf(null);
  try{const response=await getJson<{prepared:PreparedPbf|null}>('/api/store/pbf/resolve?'+new URLSearchParams({path}),ctrl.signal);
   if(response.prepared!==null&&(!response.prepared||typeof response.prepared.generation!=='string'||!['snapshot','merged_input'].includes(response.prepared.match_kind)||!Array.isArray(response.prepared.tables)||!response.prepared.tables.length||!response.prepared.tables.every(table=>typeof table.source_id==='string'&&typeof table.table_id==='string'&&typeof table.geometry_type==='string')))throw Error('Invalid PBF resolution');
   if(!ctrl.signal.aborted)setPbf({path,prepared:response.prepared});
  }catch(e){if(!ctrl.signal.aborted)setPbf({path,prepared:null,error:e instanceof Error?e.message:String(e)});}
  finally{if(!ctrl.signal.aborted)setCheckingPbf(false);}
 }
 const pbfResult=pbf?.path===current?.path?pbf:null;
 const changeFolder=(value:string)=>{setFolder(value);setQuery('');setSelected('');resetPages();};
 const changeScope=(value:'shared'|'project')=>{setScope(value);changeFolder('');};
 const reasonLabel=(reason:string)=>t(({empty_file:'Пустой файл',geojson_in_memory_limit:'GeoJSON слишком велик для прямого подключения',not_a_physical_tiff:'Не распознан физический TIFF',not_a_physical_mbtiles:'Не распознан физический MBTiles',not_a_physical_fgb:'Не распознан физический FlatGeobuf',regional_osmium_import_required:'Нужен региональный импорт Osmium',validated_dataset_import_required:'Нужен импорт с проверкой формата'} as Record<string,string>)[reason]??'Формат пока не поддерживается');
 const typeLabel=(f:Entry)=>({geojson:'GeoJSON',geotiff:'GeoTIFF',dem:t('ЦМР'),mbtiles:'MBTiles',flatgeobuf:'FlatGeobuf',osm_pbf:'OSM PBF',other_vector:t('Векторный файл')}[f.kind]??f.kind);
 async function sendFiles(files:File[]){
  if(!files.length||uploading||uploadDisabled)return;const ctrl=new AbortController();uploadAbort.current=ctrl;setUploading(true);setUploadStatus('');const failed:string[]=[];let count=0,last:StoreFile|null=null;
  try{
   for(const item of files){
    if(ctrl.signal.aborted)break;
    if(!/\.(geojson|tiff?|pbf|mbtiles|fgb)$/i.test(item.name)||!item.size||/\.geojson$/i.test(item.name)&&item.size>8*1024*1024){failed.push(item.name+': '+t('Неподдерживаемый формат или размер. Для других форматов используйте расширенный импорт.'));continue;}
    try{const response=await fetch('/api/store/files?name='+encodeURIComponent(item.name),{method:'POST',headers:{'Content-Type':'application/octet-stream'},body:item,signal:ctrl.signal});const result=await response.json().catch(()=>null);
     if(!response.ok)throw Error(typeof result?.error==='string'?result.error.slice(0,240):'HTTP '+response.status);
     if(!validStoreFile(result))throw Error('Invalid store response');
     last=result;count++;
    }catch(e){if(!ctrl.signal.aborted)failed.push(item.name+': '+(e instanceof Error?e.message:String(e)));}
   }
   if(!ctrl.signal.aborted){setUploadStatus([count?t('Файлов загружено: {count}',{count}):'',...failed].filter(Boolean).join(' · '));if(count){changeScope('shared');if(last){const path=last.path.slice(6),slash=path.lastIndexOf('/');setFolder(slash>=0?path.slice(0,slash+1):'');setQuery(path);setSelected(last.id);}setRefresh(n=>n+1);}}
  }finally{if(!ctrl.signal.aborted){setUploading(false);uploadAbort.current=null;}if(file.current)file.current.value='';}
 }
 return <section className={'data-card store-explorer'+(dragging?' store-drop-active':'')} aria-label={t('Хранилище файлов')}
  onDragEnter={e=>{if(!e.dataTransfer.types.includes('Files')||uploadDisabled||uploading)return;e.preventDefault();dragDepth.current++;setDragging(true);}} onDragOver={e=>{if(e.dataTransfer.types.includes('Files')&&!uploadDisabled&&!uploading){e.preventDefault();e.dataTransfer.dropEffect='copy';}}} onDragLeave={e=>{if(!e.dataTransfer.types.includes('Files'))return;dragDepth.current=Math.max(0,dragDepth.current-1);if(!dragDepth.current)setDragging(false);}} onDrop={e=>{if(!e.dataTransfer.types.includes('Files'))return;e.preventDefault();dragDepth.current=0;setDragging(false);void sendFiles(Array.from(e.dataTransfer.files));}}>
  <header className="store-header"><div><h2><FolderOpen size={20}/> {t('Хранилище файлов')}</h2><p>{t('Общие файлы доступны из всех проектов. Подключайте их без копирования.')}</p></div><div className="store-upload-actions">
   <input ref={file} type="file" multiple accept=".geojson,.tif,.tiff,.osm.pbf,.pbf,.mbtiles,.fgb" hidden disabled={uploadDisabled||uploading} onChange={e=>void sendFiles(Array.from(e.target.files??[]))}/>
   <button className="primary" type="button" disabled={uploadDisabled||uploading} onClick={()=>file.current?.click()}><Upload size={16}/> {t(uploading?'Загрузка…':'Загрузить')}</button>
   <button className="icon-btn" type="button" aria-label={t('Обновить файлы')} title={t('Обновить файлы')} disabled={pending||uploading} onClick={()=>{resetPages();setSelected('');setRefresh(n=>n+1);}}><RefreshCw size={17}/></button>
  </div></header>
  <div className="store-switch" role="group" aria-label={t('Область файлов')}><button type="button" aria-pressed={scope==='shared'} onClick={()=>changeScope('shared')}><Database size={15}/> {t('Общее хранилище')}</button><button type="button" aria-pressed={scope==='project'} onClick={()=>changeScope('project')}><Folder size={15}/> {t('Файлы проекта')}</button></div>
  <div className="store-toolbar"><nav aria-label={t('Путь к папке')} className="store-path"><button type="button" onClick={()=>changeFolder('')}>{scope==='shared'?'store':t('Проект')}</button>{!term&&folder.split('/').filter(Boolean).map((segment,i,all)=><span key={i}><ChevronRight size={13}/><button type="button" onClick={()=>changeFolder(all.slice(0,i+1).join('/')+'/')}>{segment}</button></span>)}{term&&<span><ChevronRight size={13}/>{t('Результаты поиска')}</span>}</nav>
  <label className="search"><Search size={16}/><input aria-label={t('Поиск файлов')} placeholder={t('Поиск файлов')} value={query} onChange={e=>{setQuery(e.target.value);setSelected('');resetPages();}}/></label></div>
  {folder&&!term&&<button type="button" className="store-up secondary" onClick={()=>changeFolder(folder.split('/').filter(Boolean).slice(0,-1).map(s=>s+'/').join(''))}><ChevronLeft size={15}/> {t('На уровень выше')}</button>}
  {pending?<p role="status" className="store-empty">{t('Загрузка…')}</p>:scope==='shared'&&error?<p role="alert" className="notice warning">{t('Общее хранилище недоступно')} · {error}</p>:rows.length?<div className="store-list" role="group" aria-label={t('Файлы и папки')}>
  <div className="store-list-head" aria-hidden="true"><span>{t('Имя')}</span><span>{t('Тип')}</span><span>{t('Размер')}</span></div>
  {rows.map(row=>row.entry?<button type="button" key={row.entry.id} className={'store-row'+(selected===row.entry.id?' selected':'')} aria-pressed={selected===row.entry.id} onClick={()=>setSelected(row.entry!.id)} title={displayPath(row.entry)}><span className="store-name"><File size={18}/><span><strong>{row.entry.name}</strong>{term&&<small>{displayPath(row.entry)}</small>}{row.entry.import_required&&<small>{t('Требуется импорт')}</small>}</span></span><span className="store-type">{typeLabel(row.entry)}</span><span className="store-size">{formatSize(row.entry.size_bytes)}{(selectedPaths.has(row.entry.path)||selectedVectorLayers?.has(row.entry.path)||hillshadePaths?.has(row.entry.path))&&<Check size={14} aria-label={t('Подключён к проекту')}/>}</span></button>:<button key={'folder:'+row.folder} type="button" className="store-row store-folder" onClick={()=>changeFolder(folder+row.folder+'/')}><span className="store-name"><Folder size={19}/><strong>{row.folder}</strong></span><span className="store-type">{t('Папка')}</span><span className="store-size"><ChevronRight size={15}/></span></button>)}</div>:<p className="store-empty muted">{t(term?'Файлы не найдены':'В этой папке нет файлов. Загрузите файл или перетащите его сюда.')}</p>}
  {(totalPages>1||currentPage>0)&&<nav className="data-pagination" aria-label={t('Страницы файлов')}><button className="icon-btn" type="button" disabled={pending||currentPage===0} aria-label={t('Предыдущая страница')} onClick={previous}><ChevronLeft size={17}/></button><span>{currentPage+1} / {totalPages}</span><button className="icon-btn" type="button" disabled={pending||!canNext} aria-label={t('Следующая страница')} onClick={next}><ChevronRight size={17}/></button></nav>}
  {isSharedArchive&&<div className="store-pbf-result" role="group" aria-label={t('Архив MBTiles')}>{!inspected?<p role="status">{t('Проверяем архив…')}</p>:inspected.error?<p role="alert" className="warning-text">{t('Не удалось проверить архив')} · {inspected.error}</p>:inspected.data?.kind==='raster'?<p>{t('Растровый архив проверен')} · {inspected.data.format.toUpperCase()} · {inspected.data.tile_size} px · z{inspected.data.min_zoom}–{inspected.data.max_zoom}</p>:inspected.data?.kind==='vector'?<><label className="field">{t('Векторный слой архива')}<select value={archiveLayer} onChange={e=>setArchiveLayer(e.target.value)}>{inspected.data.layers.map(l=><option key={l.id} value={l.id}>{l.id} · z{l.min_zoom}–{l.max_zoom}{selectedVectorLayers?.get(current!.path)?.has(l.id)?' · ✓':''}</option>)}</select></label><p>{t('Доступны только данные и масштабы самого архива. Это не исходная геометрия OSM.')}</p>{choiceLayer&&<details><summary>{t('Доступные поля для условий')} · {Object.keys(choiceLayer.fields).length}</summary><ul>{Object.entries(choiceLayer.fields).map(([field,type])=><li key={field}>{field} · {type}</li>)}</ul></details>}</>:null}</div>}
  <footer className="store-footer">{current?<><div className="store-selection"><strong>{current.name}</strong><small>{selectedConnected?t('Подключён к проекту'):hillshadePaths?.has(current.path)?t('Отмывка рельефа подключена'):current.import_required?t('Требуется импорт'):current.ready?t('Готов к подключению'):t('Формат пока не поддерживается')}{current.unsupported_reason?' · '+reasonLabel(current.unsupported_reason):''}{current.kind==='mbtiles'&&current.ready?' · '+t('Архив MBTiles'):''}</small></div><div className="store-action-buttons"><button type="button" className="primary" disabled={disabled||uploading||!current.ready||current.import_required||selectedConnected||archiveBlocked} onClick={()=>onAdd(current,choiceLayer)}><Plus size={16}/> {t('Добавить в проект')}</button>{current.kind==='osm_pbf'&&onPrepared&&<button type="button" className="secondary" disabled={checkingPbf||disabled||uploading} onClick={()=>void resolvePbf()}>{t(checkingPbf?'Проверяем импорт…':'Проверить импорт')}</button>}{onTerrain&&current.scope==='shared'&&current.kind==='geotiff'&&<button type="button" className="secondary" disabled={disabled||uploading} aria-expanded={terrainPanel} onClick={()=>setTerrainPanel(x=>!x)}><Mountain size={16}/> {t('Использовать как рельеф')}</button>}</div></>:<small className="muted">{t('Выберите файл. Для загрузки перетащите данные сюда.')}</small>}</footer>

  {terrain&&<div className="store-active-dem"><Mountain size={18}/><span><strong>{t('Рельеф 3D')}</strong><small>{terrain.path.replace(/^store:/,'')} · {terrain.surface_kind.toUpperCase()}</small></span><button type="button" className="secondary" disabled={disabled||uploading} onClick={()=>onTerrain?.(null)}>{t('Автоматический рельеф')}</button></div>}
  {terrainPanel&&current&&current.scope==='shared'&&current.kind==='geotiff'&&<div className="store-pbf-result"><strong>{t('Назначить рельеф для карты и 3D')}</strong><p>{t('Нужен GeoTIFF с числовыми высотами, не обычное изображение. Сервер проверит файл перед сохранением.')}</p><label className="field">{t('Тип модели высот')}<select value={terrainKind} onChange={e=>{setTerrainKind(e.target.value as 'dtm'|'dsm'|'');setApprox(false);}}><option value="">{t('Выберите')}</option><option value="dtm">DTM · {t('Земная поверхность без объектов')}</option><option value="dsm">DSM · {t('Поверхность с объектами')}</option></select></label><label className="checkbox-row"><input type="checkbox" checked={terrainConfirmed} onChange={e=>setTerrainConfirmed(e.target.checked)}/>{t('Высоты указаны в метрах')}</label><label className="checkbox-row"><input type="checkbox" checked={addHillshade} onChange={e=>setAddHillshade(e.target.checked)}/>{t('Добавить отмывку рельефа на 2D карту')}</label>{terrainKind==='dsm'&&<label className="checkbox-row"><input type="checkbox" checked={approx} onChange={e=>setApprox(e.target.checked)}/>{t('Разрешить приближённую привязку зданий к DSM')}</label>}<button type="button" className="primary" disabled={disabled||uploading||!terrainConfirmed||!terrainKind} onClick={()=>{if(terrainKind&&terrainConfirmed)onTerrain?.({path:current.path,units:'metres',surface_kind:terrainKind,allow_approximate_grounding:terrainKind==='dsm'&&approx},addHillshade);}}><Mountain size={16}/> {t('Назначить рельеф')}</button></div>}
  {pbfResult&&<div className="store-pbf-result" role="status">{pbfResult.error?<p className="warning-text">{t('Не удалось проверить импорт')} · {pbfResult.error}</p>:pbfResult.prepared?<><strong>{t('Совпадает с активным импортом')}</strong><p>{t(pbfResult.prepared.match_kind==='merged_input'?'Файл входит в объединённую базу. Подключены будут таблицы всей активной территории, а не только область файла.':'Файл соответствует текущей базе данных. Повторный импорт не нужен.')}</p><small>{pbfResult.prepared.tables.map(table=>table.table_id+' · '+table.geometry_type).join(', ')}</small><button type="button" className="primary" disabled={disabled||uploading} onClick={()=>onPrepared?.(pbfResult.prepared!)}><Plus size={16}/> {t('Добавить импортированные слои')}</button></>:<PbfLaunchCommand key={current?.path} path={pbfResult.path}/>}</div>}
  {uploadStatus&&<p role="status" className="store-upload-status">{uploadStatus}</p>}
  {onAdvancedUpload&&<button type="button" className="store-advanced-upload" onClick={onAdvancedUpload}>{t('Импорт GPKG, Shapefile и других форматов')}</button>}
 </section>;
}
