import {useEffect,useMemo,useRef,useState} from 'react';
import {Database,Filter,Code2} from 'lucide-react';
import type {Catalog,CatalogNode,Layer,ProjectDraft} from '../types';
import {getJson,postJson} from '../api';
import {projectMetadataRef} from '../projectDomain';
import {FilterTreeBuilder} from './FilterTreeBuilder';
import {buildFilter,filterError,filterSummary,newCondition,previewable,type FilterColumn,type FilterDraft} from '../filterDomain';
type Meta={id:string;schema:string;table:string;geometry_column:string;geometry_type:string;srid:number;columns:FilterColumn[]};
function locate(catalog:Catalog|null,id:string){
 function visit(nodes:CatalogNode[],parents:unknown[]):unknown[]|null{for(const n of nodes){const f=n.filter?[...parents,n.filter]:parents;if(n.kind==='layer'&&n.layer_id===id)return f;if(n.kind==='group'){const hit=visit(n.children,f);if(hit!==null)return hit;}}return null;}
 for(const tree of catalog?.trees??[]){const filters=visit(tree.nodes,[]);if(filters!==null)return {...tree,filters};}return null;
}
export function MetadataPanel({catalog,layer,project,prefix,onGeometry}:{catalog:Catalog|null;layer:Layer;project:ProjectDraft|null;prefix:string;onGeometry?:(g:string)=>void}){
 const scoped=!!prefix,projectRef=useMemo(()=>projectMetadataRef(project,layer),[project,layer.id,layer.source_id,layer.table_id]),legacyRef=useMemo(()=>locate(catalog,layer.id),[catalog,layer.id]),ref=scoped?projectRef:legacyRef,[opened,setOpened]=useState(false),[metadata,setMetadata]=useState<{path:string;data:Meta}|null>(null),[error,setError]=useState(''),[condition,setCondition]=useState<FilterDraft|null>(null),[chooseColumns,setChooseColumns]=useState(false),[selectedColumns,setSelectedColumns]=useState<string[]>([]),[limit,setLimit]=useState(100),[preview,setPreview]=useState<{sql:string;parameters:unknown[];executed:boolean}|null>(null),[busy,setBusy]=useState(false),[extraFilter,setExtraFilter]=useState(false);
 const previewRequest=useRef<AbortController|null>(null);
 const path=ref?(scoped?prefix+'/catalog/':'/api/catalog/')+encodeURIComponent(ref.source_id)+'/'+encodeURIComponent(ref.table_id):'';
 const previewPath=path?(scoped?prefix+'/layers/'+encodeURIComponent(layer.id)+'/query-preview':path+'/query-preview'):'';
 const wantsExtra=!scoped||extraFilter;
 const data=metadata?.path===path?metadata.data:null;
 useEffect(()=>()=>{previewRequest.current?.abort();},[previewPath]);
 useEffect(()=>{previewRequest.current?.abort();previewRequest.current=null;setBusy(false);setMetadata(null);setError('');setPreview(null);setCondition(null);setChooseColumns(false);setSelectedColumns([]);setExtraFilter(false);if(!path||!opened)return;const ctrl=new AbortController();getJson<Meta>(path,ctrl.signal).then(result=>{if(ctrl.signal.aborted)return;if(!Array.isArray(result.columns)||result.id!==ref?.table_id)throw Error('Некорректные метаданные таблицы');setMetadata({path,data:result});setCondition(newCondition(result.columns));if(typeof result.geometry_type==="string"&&result.geometry_type.trim())onGeometry?.(result.geometry_type);}).catch(e=>{if(!ctrl.signal.aborted)setError(e.message)});return()=>ctrl.abort();},[path,opened]);
 const conditionError=wantsExtra&&condition&&data?filterError(condition,data.columns):'';
 const choices=data?previewable(data.columns):[];
 function invalidatePreview(){previewRequest.current?.abort();previewRequest.current=null;setBusy(false);setPreview(null);setError('');}
 async function build(){if(busy||!previewPath||!data||wantsExtra&&(!condition||!!conditionError)||chooseColumns&&!selectedColumns.length)return;previewRequest.current?.abort();const ctrl=new AbortController();previewRequest.current=ctrl;setBusy(true);setError('');setPreview(null);try{
  const filter=wantsExtra&&condition?buildFilter(condition,data.columns):undefined;
  const r=await postJson<{sql:string;parameters:unknown[];executed:boolean}>(previewPath,{...(filter===undefined?{}:{filter}),...(chooseColumns?{columns:selectedColumns}:{}),limit},ctrl.signal);
  if(ctrl.signal.aborted)return;if(r.executed!==false||typeof r.sql!=='string'||!Array.isArray(r.parameters))throw Error('Сервер не подтвердил режим предварительного просмотра');setPreview(r);
 }catch(e){if(!ctrl.signal.aborted)setError(e instanceof Error?e.message:'Предпросмотр недоступен');}finally{if(previewRequest.current===ctrl){setBusy(false);previewRequest.current=null;}}}
 return <details className="inspector-section" onToggle={e=>setOpened(e.currentTarget.open)}><summary><Database size={16}/> Данные и фильтры</summary>
  <dl className="metadata-grid"><dt>Идентификатор</dt><dd>{layer.id}</dd><dt>Тип</dt><dd>{layer.kind}</dd><dt>Масштабы</dt><dd>z{layer.min_zoom}–{layer.max_zoom}</dd>{layer.geometry_type&&<><dt>Геометрия</dt><dd>{layer.geometry_type}</dd></>}{layer.feature_count!==undefined&&<><dt>Объекты с геометрией</dt><dd>{layer.feature_count.toLocaleString("ru-RU")}</dd></>}</dl>
  <a href={prefix+'/tilejson/'+encodeURIComponent(layer.id)} target="_blank" rel="noreferrer">TileJSON · подключение XYZ</a>
  {!ref?<p className="muted small">{scoped?'Для выбранного слоя проекта нет подтверждённой сервером привязки к таблице PostGIS.':'Сервер не предоставил таблицу и дерево фильтров для этого слоя. Фильтры не имитируются.'}</p>:<>
   {scoped&&<p className="small muted">Источник PostGIS: {ref.source_id} / {ref.table_id}. Метаданные запрашиваются в текущем проекте.</p>}
   {scoped&&projectRef?projectRef.filters.length>0&&<div className="small"><strong>Фильтры проекта (наследуются)</strong>{projectRef.filters.map((entry,i)=><div key={i}><span>{entry.title}</span><p style={{overflowWrap:'anywhere'}}>{filterSummary(entry.filter)}</p></div>)}</div>:ref.filters.length>0&&<div className="small"><strong>Фильтры слоя (наследуются)</strong>{ref.filters.map((f,i)=><p key={i} style={{overflowWrap:'anywhere'}}>{filterSummary(f)}</p>)}</div>}
   {scoped&&projectRef?.configured&&<p className="small muted">У подключённого серверного слоя могут быть дополнительные исходные фильтры оператора.</p>}
   {data?<><dl className="metadata-grid"><dt>Таблица</dt><dd>{data.schema}.{data.table}</dd><dt>Геометрия</dt><dd>{data.geometry_type} · EPSG:{data.srid}</dd><dt>Колонка</dt><dd>{data.geometry_column}</dd></dl>
    {scoped?<><div className="section-title">Атрибуты ({data.columns.length})</div><dl className="metadata-grid">{data.columns.map(c=><div key={c.name} style={{display:'contents'}}><dt style={{overflowWrap:'anywhere'}}>{c.name}</dt><dd>{c.pg_type} · {c.kind}{c.nullable?' · допускает NULL':''}</dd></div>)}</dl></>:null}
    <div className="section-title"><Filter size={15}/> Конструктор запроса</div><p className="small muted">{scoped?'Условия проекта, групп и исходного слоя действуют всегда. Здесь можно сформировать дополнительный запрос, не меняя карту.':'Выберите поля и условия. Шаблон не выполняется и не меняет конфигурацию.'} Параметры запроса защищены от подстановки SQL.</p>
    <label className="checkbox-row"><input type="checkbox" checked={chooseColumns} onChange={e=>{invalidatePreview();setChooseColumns(e.target.checked);}}/> Выбрать поля запроса</label>
    {chooseColumns&&<div className="style-block"><p className="small muted">Выбрано {selectedColumns.length}/32 скалярных полей. Геометрия и неподдерживаемые типы исключены.</p>{choices.map(c=><label className="checkbox-row" key={c.name} style={{overflowWrap:'anywhere'}}><input type="checkbox" checked={selectedColumns.includes(c.name)} disabled={!selectedColumns.includes(c.name)&&selectedColumns.length>=32} onChange={e=>{invalidatePreview();setSelectedColumns(old=>e.target.checked?[...old,c.name]:old.filter(x=>x!==c.name));}}/>{c.name}</label>)}{!choices.length&&<p className="small muted">Нет доступных полей.</p>}</div>}
    {scoped&&<label className="checkbox-row"><input type="checkbox" checked={extraFilter} onChange={e=>{invalidatePreview();setExtraFilter(e.target.checked);}}/> Дополнительное условие (только для шаблона)</label>}
    {wantsExtra&&condition&&<FilterTreeBuilder columns={data.columns} value={condition} onChange={next=>{invalidatePreview();setCondition(next);}} disabled={busy}/>}
    {conditionError&&<p className="small warning-text">{conditionError}</p>}
    <label className="field">Лимит строк<input type="number" min={1} max={1000} value={limit} onChange={e=>{invalidatePreview();setLimit(Math.min(1000,Math.max(1,Math.floor(Number(e.target.value)||1))));}}/></label>
    <button className="secondary wide" disabled={wantsExtra&&(!condition||!!conditionError)||chooseColumns&&!selectedColumns.length||busy} onClick={build}><Code2 size={15}/>{busy?'Проверка…':scoped?'Сформировать SQL':'Проверить фильтр'}</button>
    {preview&&<div className="small"><strong>SQL · не выполнен</strong><p className="small muted">Шаблон готов. Запрос не выполнялся, строки из базы не получены.</p><details className="inspector-section"><summary>Посмотреть SQL и типы параметров</summary><pre>{preview.sql}</pre><pre>{JSON.stringify(preview.parameters,null,2)}</pre></details></div>}
   </>:!error?<p className="muted small">Получаем атрибуты…</p>:null}
   {scoped&&<p className="small muted">Для добавления или изменения действующего фильтра откройте «Источники и группы». Шаблон SQL сам ничего не меняет.</p>}
  </>}
  {error&&<div className="notice warning" role="alert">{error}</div>}
 </details>;
}
