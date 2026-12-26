import {useState} from 'react';
import {Database,Trash2} from 'lucide-react';
import {useTranslation} from '../i18n';
import {postJson} from '../api';
import type {Layer,PostgisQueryCacheStatus} from '../types';

export function PostgisQueryCachePanel({prefix,cache,layers,onChanged}:{prefix:string;cache?:PostgisQueryCacheStatus;layers:Layer[];onChanged:()=>void}){
 const {language}=useTranslation(),ru=language==='ru';
 const available=layers.filter(l=>l.kind==='postgis');
 const [selected,setSelected]=useState(''),[busy,setBusy]=useState(false),[notice,setNotice]=useState('');
 const selectedId=available.some(l=>l.id===selected)?selected:available[0]?.id??'';
 const mib=(n?:number)=>typeof n==='number'?(n/1048576).toFixed(2):'—';
 async function clear(){
  if(!cache?.enabled||!selectedId||busy)return;
  setBusy(true);setNotice('');
  try{
   const result=await postJson<{removed:number;complete:boolean}>(prefix+'/query-cache/clear/'+encodeURIComponent(selectedId),{});
   setNotice((ru?'Удалено ответов: ':'Query results removed: ')+result.removed);onChanged();
  }catch{setNotice(ru?'Не удалось очистить кеш источника.':'Could not clear source query cache.');}
  finally{setBusy(false);}
 }
 return <div className="renderer-active" data-testid="project-query-cache">
  <strong><Database size={16}/> {ru?'Кеш запросов PostGIS':'PostGIS query cache'}</strong>
  {!cache?.enabled?<small>{ru?'Выключен. Настраивается на сервере (.env).':'Off. Configure on the server (.env).'}</small>:<>
   <span className="tag">{cache.mode==='write'?(ru?'Только запись · онлайн':'Write only · live'):(ru?'Чтение и запись':'Read and write')}</span>
   {cache.disk_miss_reuse&&<small>{ru?'Повтор SQL при смене стиля не нужен; срок PNG ограничен возрастом ответа.':'Disk miss may reuse queries; PNG age is capped by the source result.'}</small>}
   <small>{ru?'Запросы / попадания':'Queries / hits'}: {cache.queries_started??0} / {cache.hits??0} · TTL {cache.ttl_seconds??0} s</small>
   <small>{ru?'Проект / лимит':'Project / quota'}: {mib(cache.bytes)} / {mib(cache.max_bytes_per_scope)} MiB · {ru?'Источник':'Source'} ≤ {mib(cache.max_bytes_per_source)} MiB</small>
   {available.length>0&&<>
    <label className="field">{ru?'Источник выбранного слоя':'Source of selected layer'}<select value={selectedId} disabled={busy} onChange={e=>{setSelected(e.target.value);setNotice('');}}>{available.map(l=><option key={l.id} value={l.id}>{l.title}</option>)}</select></label>
    <button className="secondary wide" disabled={busy||!selectedId} onClick={clear}><Trash2 size={15}/> {ru?'Очистить кеш запросов источника':'Clear source query cache'}</button>
    <small>{ru?'Готовые PNG не удаляются.':'Rendered PNGs are not removed.'}</small>
   </>}
   {notice&&<small role="status">{notice}</small>}
  </>}
 </div>;
}
