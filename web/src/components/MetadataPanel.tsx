import {useEffect,useMemo,useRef,useState} from 'react';
import {Database,Filter,Code2} from 'lucide-react';
import type {Catalog,CatalogNode,Layer,ProjectDraft} from '../types';
import {getJson,postJson} from '../api';
import {projectMetadataRef} from '../projectDomain';
type Column={name:string;pg_type:string;kind:'integer'|'number'|'boolean'|'text'|'uuid'|'geometry'|'unsupported';nullable:boolean;operators:string[]};
type Meta={id:string;schema:string;table:string;geometry_column:string;geometry_type:string;srid:number;columns:Column[]};
const opNames:Record<string,string>={eq:'Равно',ne:'Не равно',lt:'Меньше',lte:'Меньше или равно',gt:'Больше',gte:'Больше или равно',is_null:'Пустое значение',is_not_null:'Не пустое'};
function locate(catalog:Catalog|null,id:string){
 function visit(nodes:CatalogNode[],parents:unknown[]):unknown[]|null{for(const n of nodes){const f=n.filter?[...parents,n.filter]:parents;if(n.kind==='layer'&&n.layer_id===id)return f;if(n.kind==='group'){const hit=visit(n.children,f);if(hit!==null)return hit;}}return null;}
 for(const tree of catalog?.trees??[]){const filters=visit(tree.nodes,[]);if(filters!==null)return {...tree,filters};}return null;
}
export function MetadataPanel({catalog,layer,project,prefix,onGeometry}:{catalog:Catalog|null;layer:Layer;project:ProjectDraft|null;prefix:string;onGeometry?:(g:string)=>void}){
 const scoped=!!prefix,projectRef=useMemo(()=>projectMetadataRef(project,layer),[project,layer.id,layer.source_id,layer.table_id]),legacyRef=useMemo(()=>locate(catalog,layer.id),[catalog,layer.id]),ref=scoped?projectRef:legacyRef,[opened,setOpened]=useState(false),[data,setData]=useState<Meta|null>(null),[error,setError]=useState(''),[column,setColumn]=useState(''),[operator,setOperator]=useState('eq'),[value,setValue]=useState(''),[limit,setLimit]=useState(100),[preview,setPreview]=useState<{sql:string;parameters:unknown[];executed:boolean}|null>(null),[busy,setBusy]=useState(false);
 const previewRequest=useRef<AbortController|null>(null);
 const path=ref?(scoped?prefix+'/catalog/':'/api/catalog/')+encodeURIComponent(ref.source_id)+'/'+encodeURIComponent(ref.table_id):'';
 useEffect(()=>()=>{previewRequest.current?.abort();},[path]);
 useEffect(()=>{setData(null);setError('');setPreview(null);setColumn('');if(!path||!opened)return;const ctrl=new AbortController();getJson<Meta>(path,ctrl.signal).then(result=>{if(ctrl.signal.aborted)return;if(!Array.isArray(result.columns)||result.id!==ref?.table_id)throw Error('Некорректные метаданные таблицы');setData(result);if(typeof result.geometry_type==="string"&&result.geometry_type.trim())onGeometry?.(result.geometry_type);const c=result.columns.find(v=>v.operators.length);if(c){setColumn(c.name);setOperator(c.operators[0]);}}).catch(e=>{if(!ctrl.signal.aborted)setError(e.message)});return()=>ctrl.abort();},[path,opened]);
 const field=data?.columns.find(c=>c.name===column);
 async function build(){if(scoped||!field||busy||!path)return;previewRequest.current?.abort();const ctrl=new AbortController();previewRequest.current=ctrl;setBusy(true);setError('');setPreview(null);try{
  const empty=operator==='is_null'||operator==='is_not_null';
  let v:unknown=value;
  if(!empty&&(field.kind==='integer'||field.kind==='number')){if(!value.trim()||!Number.isFinite(Number(value))||field.kind==='integer'&&!Number.isSafeInteger(Number(value)))throw Error('Введите корректное число');v=Number(value);}
  if(!empty&&field.kind==='boolean'){if(!['true','false'].includes(value))throw Error('Выберите логическое значение');v=value==='true';}
  const filter={op:operator,column,...(empty?{}:{value:v})};
  const r=await postJson<{sql:string;parameters:unknown[];executed:boolean}>(path+'/query-preview',{filter,limit},ctrl.signal);if(ctrl.signal.aborted)return;if(r.executed!==false)throw Error('Сервер не подтвердил режим предварительного просмотра');setPreview(r);
 }catch(e){if(!ctrl.signal.aborted)setError(e instanceof Error?e.message:'Предпросмотр недоступен');}finally{if(previewRequest.current===ctrl){setBusy(false);previewRequest.current=null;}}}
 return <details className="inspector-section" onToggle={e=>setOpened(e.currentTarget.open)}><summary><Database size={16}/> Данные и фильтры</summary>
  <dl className="metadata-grid"><dt>Идентификатор</dt><dd>{layer.id}</dd><dt>Тип</dt><dd>{layer.kind}</dd><dt>Масштабы</dt><dd>z{layer.min_zoom}–{layer.max_zoom}</dd>{layer.geometry_type&&<><dt>Геометрия</dt><dd>{layer.geometry_type}</dd></>}{layer.feature_count!==undefined&&<><dt>Объекты с геометрией</dt><dd>{layer.feature_count.toLocaleString("ru-RU")}</dd></>}</dl>
  {!ref?<p className="muted small">{scoped?'Для выбранного слоя проекта нет подтверждённой сервером привязки к таблице PostGIS.':'Сервер не предоставил таблицу и дерево фильтров для этого слоя. Фильтры не имитируются.'}</p>:<>
   {scoped&&<p className="small muted">Источник PostGIS: {ref.source_id} / {ref.table_id}. Метаданные запрашиваются в текущем проекте.</p>}
   {scoped&&projectRef?projectRef.filters.length>0&&<div className="small"><strong>Фильтры проекта (наследуются)</strong>{projectRef.filters.map((entry,i)=><div key={i}><span>{entry.title}</span><pre>{JSON.stringify(entry.filter)}</pre></div>)}</div>:ref.filters.length>0&&<div className="small"><strong>Фильтры слоя (наследуются)</strong><pre>{JSON.stringify(ref.filters,null,2)}</pre></div>}
   {scoped&&projectRef?.configured&&<p className="small muted">У подключённого серверного слоя могут быть дополнительные исходные фильтры оператора.</p>}
   {data?<><dl className="metadata-grid"><dt>Таблица</dt><dd>{data.schema}.{data.table}</dd><dt>Геометрия</dt><dd>{data.geometry_type} · EPSG:{data.srid}</dd><dt>Колонка</dt><dd>{data.geometry_column}</dd></dl>
    {scoped?<><div className="section-title">Атрибуты ({data.columns.length})</div><dl className="metadata-grid">{data.columns.map(c=><div key={c.name} style={{display:'contents'}}><dt style={{overflowWrap:'anywhere'}}>{c.name}</dt><dd>{c.pg_type} · {c.kind}{c.nullable?' · допускает NULL':''}</dd></div>)}</dl></>:<>
    <div className="section-title"><Filter size={15}/> Предпросмотр фильтра</div><p className="small muted">Только проверка параметризованного SQL. Не выполняет запрос и не меняет конфигурацию.</p>
    <label className="field">Атрибут<select value={column} onChange={e=>{setColumn(e.target.value);setOperator(data.columns.find(c=>c.name===e.target.value)?.operators[0]??'eq');setValue('');}}>{data.columns.filter(c=>c.operators.length).map(c=><option key={c.name} value={c.name}>{c.name} · {c.pg_type}</option>)}</select></label>
    {field&&<><label className="field">Оператор<select value={operator} onChange={e=>setOperator(e.target.value)}>{field.operators.map(op=><option key={op} value={op}>{opNames[op]||op}</option>)}</select></label>
     {!operator.startsWith('is_')&&<label className="field">Значение{field.kind==='boolean'?<select value={value} onChange={e=>setValue(e.target.value)}><option value="">Выбрать</option><option value="true">Да</option><option value="false">Нет</option></select>:<input value={value} onChange={e=>setValue(e.target.value)}/>}</label>}
    </>}
    <label className="field">Лимит строк<input type="number" min={1} max={1000} value={limit} onChange={e=>setLimit(Math.min(1000,Math.max(1,Math.floor(Number(e.target.value)||1))))}/></label>
    <button className="secondary wide" disabled={!field||busy} onClick={build}><Code2 size={15}/>{busy?'Проверка…':'Проверить фильтр'}</button>
    {preview&&<div className="small"><strong>SQL · не выполнен</strong><pre>{preview.sql}</pre><pre>{JSON.stringify(preview.parameters,null,2)}</pre></div>}</>}
   </>:!error?<p className="muted small">Получаем атрибуты…</p>:null}
   {scoped&&<p className="small muted">Для добавления или изменения фильтра откройте «Источники и группы». SQL-предпросмотр здесь недоступен для проекта; глобальный запрос не выполняется.</p>}
  </>}
  {error&&<div className="notice warning" role="alert">{error}</div>}
 </details>;
}
