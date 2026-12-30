import {useEffect,useRef,useState} from 'react';
import {useTranslation} from '../../i18n';
import {filterable,type FilterColumn} from '../../domain/data/filterDomain';

type Props={columns:FilterColumn[];sourceId:string;tableId:string};
type Sample={column:string;values:(string|null)[]};
export function CatalogFieldBrowser({columns,sourceId,tableId}:Props){
 const {t}=useTranslation();
 const [search,setSearch]=useState(''),[sample,setSample]=useState<Sample|null>(null),[busy,setBusy]=useState(false),[error,setError]=useState('');
 const request=useRef<AbortController|null>(null);
 const fields=filterable(columns),shown=fields.filter(c=>c.name.toLocaleLowerCase().includes(search.toLocaleLowerCase()));
 const schemaKey=JSON.stringify(fields.map(f=>[f.name,f.kind,f.pg_type,f.nullable]));
 useEffect(()=>{setSearch('');setSample(null);setBusy(false);setError('');return()=>{request.current?.abort();request.current=null;}},[sourceId,tableId,schemaKey]);
 async function view(column:string){
   if(!fields.some(c=>c.name===column))return;
   request.current?.abort();const ctrl=new AbortController();request.current=ctrl;setBusy(true);setError('');setSample(null);
   try{
    const path='/api/catalog/'+encodeURIComponent(sourceId)+'/'+encodeURIComponent(tableId)+'/field-sample';
    const response=await fetch(path,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({column}),signal:ctrl.signal});
    if(!response.ok)throw Error(t('Не удалось получить примеры значений'));
    const v=await response.json();
    if(v.executed!==true||v.sample_only!==true||v.columns?.length!==1||v.columns[0]!==column||!Array.isArray(v.rows)||v.rows.length>20||
       v.rows.some((r:unknown)=>!Array.isArray(r)||r.length!==1||r[0]!==null&&(typeof r[0]!=='string'||Array.from(r[0]).length>256)))throw Error(t('Не удалось получить примеры значений'));
    if(!ctrl.signal.aborted&&request.current===ctrl)setSample({column,values:v.rows.map((r:(string|null)[])=>r[0])});
   }catch(e){if(!ctrl.signal.aborted&&request.current===ctrl)setError(e instanceof Error?e.message:t('Не удалось получить примеры значений'));}
   finally{if(request.current===ctrl){request.current=null;setBusy(false);}}
 }
 const label=(c:FilterColumn)=>({integer:t('Целое число'),number:t('Число'),boolean:t('Да / нет'),text:t('Текст'),uuid:t('Идентификатор')} as Record<string,string>)[c.kind]??c.kind;
 return <details className="data-disclosure source-field-list catalog-field-samples">
   <summary>{t('Доступные поля для условий')} ({fields.length})</summary>
   {fields.length?<>
    <label className="field">{t('Поиск полей')}<input aria-label={t('Поиск полей')} value={search} onChange={e=>setSearch(e.target.value)}/></label>
    <ul className="source-attributes">{shown.map(c=><li key={c.name}><strong>{c.name}</strong><span>{label(c)}{c.nullable?' · NULL':''}</span>
      <button type="button" className="secondary" disabled={busy} onClick={()=>void view(c.name)} aria-label={t('Примеры значений поля {field}',{field:c.name})}>{t('Примеры')}</button></li>)}</ul>
    {!shown.length&&<p className="small muted">{t('Поля не найдены')}</p>}
    {error&&<p role="alert" className="notice warning">{error}</p>}
    {busy&&<p role="status" className="small muted">{t('Получаем примеры…')}</p>}
    {sample&&<div className="small"><strong>{sample.column}</strong><p className="muted">{t('До 20 строк, до 256 символов. Это примеры, не полный список значений.')}</p>
       <ul>{sample.values.map((v,i)=><li key={i}><code style={{overflowWrap:'anywhere'}}>{v===null?'NULL':JSON.stringify(v)}</code></li>)}</ul></div>}
   </>:<p className="small muted">{t('Скалярные поля для фильтра не найдены.')}</p>}
 </details>;
}
