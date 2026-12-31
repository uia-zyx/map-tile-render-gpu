import {StudioButton} from "../layout/StudioGlassControls";
import {useState} from 'react';
import {Database,Trash2} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {postJson} from '../../api/client';
import type {DiskTileCacheStatus} from '../../domain/types';

export function DiskCachePanel({prefix,cache,onChanged}:{prefix:string;cache?:DiskTileCacheStatus;onChanged:()=>void}){
 const {language}=useTranslation();
 const ru=language==='ru';
 const [busy,setBusy]=useState(false),[notice,setNotice]=useState('');
 const mib=(n?:number|null)=>typeof n==='number'?(n/1048576).toFixed(2):'—';
 async function clear(){
  if(!cache?.enabled||busy)return;
  setBusy(true);setNotice('');
  try{
   const result=await postJson<{removed:number;failed:number;complete:boolean}>(prefix+'/cache/clear',{});
   setNotice(result.complete?(ru?'Удалено тайлов: ':'Tiles removed: ')+result.removed:
      (ru?'Не удалось удалить часть кеша. Чтение отключено.':'Some cache entries could not be removed. Reads disabled.'));
   onChanged();
  }catch{setNotice(ru?'Кеш занят или недоступен. Повторите.':'Cache busy or unavailable. Retry.');}
  finally{setBusy(false);}
 }
 return <div className="renderer-active" data-testid="project-disk-cache">
  <strong><Database size={16}/> {ru?'Готовые PNG и производные тайлы':'Rendered PNG and derived tiles'}</strong>
  {!cache?.enabled?<small>{ru?'Выключен или недоступен. Настраивается на сервере (.env).':'Disabled or unavailable. Configure on the server (.env).'}</small>:<>
   <span className="tag">{cache.mode==='write'?(ru?'Только запись · онлайн':'Write only · live'):(ru?'Чтение и запись':'Read and write')}</span>
   <small>{ru?'Тайлы текущей версии':'Current revision tiles'}: {cache.project_entries??'—'} · {mib(cache.project_bytes)} MiB</small>
   {(cache.space_skips??0)>0&&<small role="alert">{ru?'Запись ограничена свободным местом':'Writes limited by free space'}</small>}
   <details className="data-disclosure">
    <summary>{ru?'Объём и хранение':'Storage details'}</summary>
    <small>{ru?'Общий объём / лимит':'Managed size / quota'}: {mib(cache.managed_bytes)} MiB / {cache.unlimited?(ru?'без лимита':'unlimited'):mib(cache.quota_bytes)+' MiB'}</small>
    {cache.unlimited&&<small>{ru?'Резерв свободного места':'Free space reserve'}: {mib(cache.reserve_bytes)} MiB</small>}
    <small>TTL: {cache.ttl_seconds??'—'} s</small>
   </details>
   {cache.degraded&&<small role="alert">{ru?'Чтение отключено из-за ошибки диска.':'Reads disabled due to a disk error.'}</small>}
   <StudioButton className="secondary wide" disabled={busy} onClick={clear}><Trash2 size={15}/> {ru?'Очистить готовые тайлы текущей версии':'Clear current revision rendered tiles'}</StudioButton>
   {notice&&<small role="status">{notice}</small>}
  </>}
 </div>;
}
