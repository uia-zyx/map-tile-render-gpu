import {useEffect,useState} from 'react';
import {Database,Info} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {postJson} from '../../api/client';
import type {Health,ParentCacheMode,ParentCacheModeStatus} from '../../domain/types';
import {DiskCachePanel} from './DiskCachePanel';

export function CacheModePanel({prefix,health,editable,onChanged,onClear}:{prefix:string;health?:Health;editable:boolean;onChanged:()=>void;onClear:()=>void}){
 const {language}=useTranslation(),ru=language==='ru';
 const server=health?.cache_mode;
 const [status,setStatus]=useState<ParentCacheModeStatus|undefined>(server),[busy,setBusy]=useState(false),[notice,setNotice]=useState('');
 useEffect(()=>{setStatus(server);},[server?.requested,server?.effective,server?.available,server?.compiled,server?.managed,server?.min_zoom]);
 const parent=health?.postgis_query_cache?.parent,disk=parent?.disk,raster=health?.raster_source_cache;
 const valid=editable&&!health?.public_viewer&&!!status;
 const mib=(n:number)=> (n/1048576).toFixed(2)+' MiB';
 const modeLabel=(m:ParentCacheMode)=>m==='compact'?(ru?'Компактный z20–22':'Compact z20–22'):m==='standard'?(ru?'Обычный':'Standard'):(ru?'Как на сервере':'Server default');
 async function change(mode:ParentCacheMode){
  if(!valid||busy||mode==='compact'&&!status?.available)return;
  setBusy(true);setNotice('');
  try{
   const next=await postJson<ParentCacheModeStatus>(prefix+'/cache/mode',{mode});
   setStatus(next);setNotice(ru?'Настройка сохранена.':'Setting saved.');onChanged();
  }catch{setNotice(ru?'Не удалось сохранить. Обновите состояние сервера.':'Could not save. Refresh server status.');onChanged();}
  finally{setBusy(false);}
 }
 return <section className="data-card" data-testid="cache-mode-settings">
  <h2><Database size={18}/> {ru?'Кеш':'Cache'}</h2>
  <div className="renderer-active">
   <label className="field">{ru?'Векторный кеш':'Vector cache'} <span title={ru?'Режим проекта. Обычный сохраняет исходные страницы. Компактный ускоряет z20–22 и занимает больше диска.':'Project setting. Standard uses raw pages. Compact accelerates z20–22 and uses more disk.'}><Info size={14} aria-hidden="true"/></span>
    <select aria-label={ru?'Режим векторного кеша':'Vector cache mode'} value={status?.requested??'inherit'} disabled={!valid||busy} onChange={e=>void change(e.target.value as ParentCacheMode)}>
     <option value="inherit">{modeLabel('inherit')}</option><option value="standard">{modeLabel('standard')}</option>
     <option value="compact" disabled={!status?.available}>{modeLabel('compact')}</option>
    </select>
   </label>
   {status&&<span className="tag">{ru?'Активный режим: ':'Active mode: '}{modeLabel(status.effective)}</span>}
   {status&&!status.available&&<small>{!status.managed?(ru?'Нет управляемого источника для компактного кеша.':'No managed source eligible for compact cache.'):
    !status.compiled?(ru?'Сборка без кодека. Пересоберите renderer с MAP_POSTGIS_PARENT_PACKED=auto.':'Codec not compiled. Rebuild renderer with MAP_POSTGIS_PARENT_PACKED=auto.'):(ru?'Сервер отключил компактный режим или нет строгого кеша без квоты. Проверьте MAP_POSTGIS_PARENT_PACKED=auto.':'Server disabled compact mode or lacks strict unlimited cache. Check MAP_POSTGIS_PARENT_PACKED=auto.')}</small>}
   {status?.available&&<small title={ru?'Существующие исходные страницы не преобразуются автоматически; при повреждении используется обычный кеш.':'Existing raw pages are not backfilled automatically; damaged packed data falls back to raw.'}>{ru?'Без удаления данных · z20–22 · больше места на диске':'No data deleted · z20–22 · more disk space'}</small>}
   {notice&&<small role="status">{notice}</small>}
   {parent&&<><span className="tag">{parent.enabled?(ru?'Векторный диск включён':'Vector disk enabled'):(ru?'Векторный кеш выключен':'Vector cache off')}{parent.strict_anchor!=null?' · z'+parent.strict_anchor:''}</span>
    {!!parent.bands?.length&&<small title={ru?'Уровни подготовки родительских блоков':'Parent block preparation bands'}>{ru?'Полосы: ':'Bands: '}{parent.bands.map(b=>'z'+b.min_zoom+'–'+b.max_zoom).join(' · ')}</small>}
    {disk?.bytes!=null&&<small>{ru?'Векторный диск: ':'Vector disk: '}{mib(disk.bytes)}</small>}
    {disk?.available_bytes!=null&&<small>{ru?'Свободно: ':'Free: '}{mib(disk.available_bytes)}</small>}
    {disk?.session_read_bytes!=null&&<small>{ru?'Прочитано за сеанс: ':'Session reads: '}{mib(disk.session_read_bytes)}{disk.packed_read_bytes!=null&&' · '+(ru?'компактный: ':'packed: ')+mib(disk.packed_read_bytes)}</small>}
    {disk?.packed_hits!=null&&status?.available&&<small>{ru?'Компактные попадания (сервер): ':'Packed hits (server): '}{disk.packed_hits}{disk.packed_errors!=null&&' · '+(ru?'ошибки: ':'errors: ')+disk.packed_errors}</small>}
   </>}
   {raster&&<><span className="tag">{raster.enabled?(ru?'Растровый кеш включён':'Raster cache enabled'):(ru?'Растровый кеш выключен':'Raster cache off')}</span>{raster.disk_bytes!=null&&<small>{ru?'Растровый диск (сервер): ':'Raster disk (server): '}{mib(raster.disk_bytes)}</small>}</>}
  </div>
  {editable&&!health?.public_viewer&&<DiskCachePanel prefix={prefix} cache={health?.disk_tile_cache} onChanged={onClear}/>}
 </section>;
}
