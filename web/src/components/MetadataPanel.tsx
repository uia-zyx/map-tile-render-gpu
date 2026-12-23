import {useEffect,useMemo,useState} from 'react';
import {Database,Filter,Code2} from 'lucide-react';
import type {Catalog,CatalogNode,Layer} from '../types';
import {getJson,postJson} from '../api';
type Column={name:string;pg_type:string;kind:'integer'|'number'|'boolean'|'text'|'uuid'|'geometry'|'unsupported';nullable:boolean;operators:string[]};
type Meta={id:string;schema:string;table:string;geometry_column:string;geometry_type:string;srid:number;columns:Column[]};
const opNames:Record<string,string>={eq:'Равно',ne:'Не равно',lt:'Меньше',lte:'Меньше или равно',gt:'Больше',gte:'Больше или равно',is_null:'Пустое значение',is_not_null:'Не пустое'};
function locate(catalog:Catalog|null,id:string){
 function visit(nodes:CatalogNode[],parents:unknown[]):unknown[]|null{for(const n of nodes){const f=n.filter?[...parents,n.filter]:parents;if(n.kind==='layer'&&n.layer_id===id)return f;if(n.kind==='group'){const hit=visit(n.children,f);if(hit!==null)return hit;}}return null;}
 for(const tree of catalog?.trees??[]){const filters=visit(tree.nodes,[]);if(filters!==null)return {...tree,filters};}return null;
}
export function MetadataPanel({catalog,layer,onGeometry}:{catalog:Catalog|null;layer:Layer;onGeometry?:(g:string)=>void}){
 const ref=useMemo(()=>locate(catalog,layer.id),[catalog,layer.id]),[opened,setOpened]=useState(false),[data,setData]=useState<Meta|null>(null),[error,setError]=useState(''),[column,setColumn]=useState(''),[operator,setOperator]=useState('eq'),[value,setValue]=useState(''),[limit,setLimit]=useState(100),[preview,setPreview]=useState<{sql:string;parameters:unknown[];executed:boolean}|null>(null),[busy,setBusy]=useState(false);
 const path=ref?'/api/catalog/'+encodeURIComponent(ref.source_id)+'/'+encodeURIComponent(ref.table_id):'';
 useEffect(()=>{setData(null);setError('');setPreview(null);setColumn('');if(!path||!opened)return;const ctrl=new AbortController();getJson<Meta>(path,ctrl.signal).then(result=>{setData(result);if(typeof result.geometry_type==="string"&&result.geometry_type.trim())onGeometry?.(result.geometry_type);const c=result.columns.find(v=>v.operators.length);if(c){setColumn(c.name);setOperator(c.operators[0]);}}).catch(e=>{if(!ctrl.signal.aborted)setError(e.message)});return()=>ctrl.abort();},[path,opened]);
 const field=data?.columns.find(c=>c.name===column);
 async function build(){if(!field||busy)return;setBusy(true);setError('');setPreview(null);try{
  const empty=operator==='is_null'||operator==='is_not_null';
  let v:unknown=value;
  if(!empty&&(field.kind==='integer'||field.kind==='number')){if(!value.trim()||!Number.isFinite(Number(value))||field.kind==='integer'&&!Number.isSafeInteger(Number(value)))throw Error('Введите корректное число');v=Number(value);}
  if(!empty&&field.kind==='boolean'){if(!['true','false'].includes(value))throw Error('Выберите логическое значение');v=value==='true';}
  const filter={op:operator,column,...(empty?{}:{value:v})};
  const r=await postJson<{sql:string;parameters:unknown[];executed:boolean}>(path+'/query-preview',{filter,limit});if(r.executed!==false)throw Error('Сервер не подтвердил режим предварительного просмотра');setPreview(r);
 }catch(e){setError(e instanceof Error?e.message:'Предпросмотр недоступен');}finally{setBusy(false);}}
 return <details className="inspector-section" onToggle={e=>setOpened(e.currentTarget.open)}><summary><Database size={16}/> Данные и фильтры</summary>
  <dl className="metadata-grid"><dt>Идентификатор</dt><dd>{layer.id}</dd><dt>Тип</dt><dd>{layer.kind}</dd><dt>Масштабы</dt><dd>z{layer.min_zoom}–{layer.max_zoom}</dd>{layer.geometry_type&&<><dt>Геометрия</dt><dd>{layer.geometry_type}</dd></>}{layer.feature_count!==undefined&&<><dt>Объекты с геометрией</dt><dd>{layer.feature_count.toLocaleString("ru-RU")}</dd></>}</dl>
  {!ref?<p className="muted small">Сервер не предоставил таблицу и дерево фильтров для этого слоя. Фильтры не имитируются.</p>:<>
   {ref.filters.length>0&&<div className="small"><strong>Фильтры слоя (наследуются)</strong><pre>{JSON.stringify(ref.filters,null,2)}</pre></div>}
   {data?<><dl className="metadata-grid"><dt>Таблица</dt><dd>{data.schema}.{data.table}</dd><dt>Геометрия</dt><dd>{data.geometry_type} · EPSG:{data.srid}</dd><dt>Колонка</dt><dd>{data.geometry_column}</dd></dl>
    <div className="section-title"><Filter size={15}/> Предпросмотр фильтра</div><p className="small muted">Только проверка параметризованного SQL. Не выполняет запрос и не меняет конфигурацию.</p>
    <label className="field">Атрибут<select value={column} onChange={e=>{setColumn(e.target.value);setOperator(data.columns.find(c=>c.name===e.target.value)?.operators[0]??'eq');setValue('');}}>{data.columns.filter(c=>c.operators.length).map(c=><option key={c.name} value={c.name}>{c.name} · {c.pg_type}</option>)}</select></label>
    {field&&<><label className="field">Оператор<select value={operator} onChange={e=>setOperator(e.target.value)}>{field.operators.map(op=><option key={op} value={op}>{opNames[op]||op}</option>)}</select></label>
     {!operator.startsWith('is_')&&<label className="field">Значение{field.kind==='boolean'?<select value={value} onChange={e=>setValue(e.target.value)}><option value="">Выбрать</option><option value="true">Да</option><option value="false">Нет</option></select>:<input value={value} onChange={e=>setValue(e.target.value)}/>}</label>}
    </>}
    <label className="field">Лимит строк<input type="number" min={1} max={1000} value={limit} onChange={e=>setLimit(Math.min(1000,Math.max(1,Math.floor(Number(e.target.value)||1))))}/></label>
    <button className="secondary wide" disabled={!field||busy} onClick={build}><Code2 size={15}/>{busy?'Проверка…':'Проверить фильтр'}</button>
    {preview&&<div className="small"><strong>SQL · не выполнен</strong><pre>{preview.sql}</pre><pre>{JSON.stringify(preview.parameters,null,2)}</pre></div>}
   </>:!error?<p className="muted small">Получаем атрибуты…</p>:null}
  </>}
  {error&&<div className="notice warning" role="alert">{error}</div>}
 </details>;
}
