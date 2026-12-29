import {useState} from 'react';
import {Database,Trash2} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {postJson} from '../../api/client';
import type {Layer,PostgisQueryCacheStatus} from '../../domain/types';

export function PostgisQueryCachePanel({prefix,cache,layers,onChanged,initialSelected}:{initialSelected?:string;prefix:string;cache?:PostgisQueryCacheStatus;layers:Layer[];onChanged:()=>void}){
 const {language}=useTranslation(),ru=language==='ru';
 const available=layers.filter(l=>l.kind==='postgis');
 const [selected,setSelected]=useState(initialSelected??''),[busy,setBusy]=useState(false),[notice,setNotice]=useState('');
 const parent=available.length?cache?.parent:undefined;
 const exact=available.length?cache?.exact_disk:undefined;
 const selectedId=available.some(l=>l.id===selected)?selected:available[0]?.id??'';
 const mib=(n?:number|null)=>typeof n==='number'?(n/1048576).toFixed(2):'—';
 async function clear(){
  if(!(cache?.enabled||parent?.enabled||exact?.enabled)||!selectedId||busy)return;
  setBusy(true);setNotice('');
  try{
   const result=await postJson<{removed:number;parent_blocks_removed?:number;complete:boolean}>(prefix+'/query-cache/clear/'+encodeURIComponent(selectedId),{});
   setNotice((ru?'Удалено ответов: ':'Query results removed: ')+result.removed+((parent?.enabled||exact?.enabled)?(ru?' · блоки: ':' · blocks: ')+(result.parent_blocks_removed??0):''));onChanged();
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
  </>}
  {exact?.enabled&&<div data-testid="exact-vector-cache">
   <strong>{ru?'Точные векторные данные на диске':'Exact vector data on disk'}</strong>
   <span className="tag">{exact.disk?.available?(ru?'Диск доступен':'Disk ready'):(ru?'Диск недоступен · онлайн':'Disk unavailable · live')} · {exact.disk?.unlimited?(ru?'Без квоты':'No quota'):mib(exact.disk?.quota_bytes)+' MiB'}</span>
   <small>{ru?'Попадания / записи / пропуски':'Hits / writes / skips'}: {exact.hits??0} / {exact.writes??0} / {exact.skipped??0}</small>
   <small>{ru?'Свободно / резерв':'Free / reserve'}: {mib(exact.disk?.available_bytes)} / {mib(exact.disk?.reserve_bytes)} MiB · {ru?'Отказы по месту':'Space skips'}: {exact.disk?.space_skips??0}</small>
  </div>}
  {parent?.enabled&&<div data-testid="parent-vector-cache">
   <strong>{ru?'Векторные блоки на диске':'Persistent vector blocks'}</strong>
   <span className="tag">{parent.disk?.available?(ru?'Диск доступен':'Disk ready'):(ru?'Диск недоступен · онлайн':'Disk unavailable · live')} · z{parent.parent_zoom}–{parent.max_zoom}</span>
   <small>{ru?'Диск / лимит':'Disk / quota'}: {mib(parent.disk?.bytes)} / {parent.disk?.unlimited?(ru?'без квоты':'no quota'):mib(parent.disk?.quota_bytes)+' MiB'} · {parent.disk?.entries??'—'} {ru?'блоков':'blocks'}</small>
   <small>RAM: {mib(parent.ram_bytes)} MiB · {ru?'Попадания / SQL':'Hits / SQL loads'}: {parent.hits??0} / {parent.loads_started??0} · TTL {parent.ttl_seconds??0} s</small>
   {parent.coverage&&<details><summary>{ru?'Слои векторного блока':'Layers in vector block'}: {parent.coverage.complete?(ru?'готово':'ready'):(ru?'частичное':'partial')}</summary><small>z{parent.coverage.tile[0]} · {parent.coverage.tile[1]}/{parent.coverage.tile[2]}</small>{parent.coverage.layers.map(row=><small key={row.id} className="renderer-active">{layers.find(l=>l.id===row.id)?.title??row.id} · {ru?({ready:'Блок готов',pending:'Ожидает',unsupported:'Не поддерживается',fallback:'Запрос БД'} as Record<string,string>)[row.status]??row.status:row.status}{row.reason&&<> · {ru?({expired:'Срок истёк',disk_missing_or_evicted:'Нет на диске',source_refreshed:'Источник обновлён',block_replaced:'Блок заменён',disk_unavailable:'Диск недоступен',child_exact_query:'Точная выборка SQL',feature_budget:'Лимит данных',connection_unavailable:'Нет подключения',query_timeout:'Таймаут',prefetch_timeout:'Таймаут подготовки',retry_available:'Можно повторить',missing_relation:'Нет таблицы',invalid_filter:'Ошибка фильтра',unsupported_or_block_budget:'Неподдерживаемые данные или лимит',unsupported_or_source_error:'Ошибка источника',disk_unavailable_or_expired:'Диск недоступен или срок истёк',unsupported_or_disk_unavailable:'Не поддерживается или нет диска'} as Record<string,string>)[row.reason]??row.reason:row.reason.replaceAll('_',' ')}</>}</small>)}</details>}
  </div>}
  {(cache?.enabled||parent?.enabled||exact?.enabled)&&available.length>0&&<>
    <label className="field">{ru?'Источник выбранного слоя':'Source of selected layer'}<select value={selectedId} disabled={busy} onChange={e=>{setSelected(e.target.value);setNotice('');}}>{available.map(l=><option key={l.id} value={l.id}>{l.title}</option>)}</select></label>
    <button className="secondary wide" disabled={busy||!selectedId} onClick={clear}><Trash2 size={15}/> {ru?'Очистить кеш запросов источника':'Clear source query cache'}</button>
    <small>{(parent?.enabled||exact?.enabled)?(ru?'Сбрасываются и векторные блоки источника.':'Source vector blocks are also refreshed.'):(ru?'Готовые PNG не удаляются.':'Rendered PNGs are not removed.')}</small>
   </>}
   {notice&&<small role="status">{notice}</small>}
 </div>;
}
