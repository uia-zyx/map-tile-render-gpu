import {StudioButton} from "../layout/StudioGlassControls";
import {useEffect,useRef,useState} from 'react';
import {Database,RefreshCw} from 'lucide-react';
import {useTranslation} from '../../i18n';
import type {CatalogSource} from '../../domain/types';
type TableHealth={id:string;status:'ready'|'metadata_unavailable'|'not_checked';srid?:number;geometry_type?:string};
type ConnectionHealth={id:string;status:'ready'|'partial'|'unavailable'|'not_configured'|'busy';query_mode:'read_only';tables:TableHealth[];elapsed_ms?:number;checkedAt?:number};
const connectionStatus:Record<ConnectionHealth['status']|'unchecked'|'checking'|'error',string>={
 ready:'Подключение работает',partial:'Есть ошибки таблиц',unavailable:'База недоступна',not_configured:'Подключение не настроено',
 busy:'Сервер занят',unchecked:'Не проверено',checking:'Проверяем…',error:'Проверка недоступна'
};
const tableStatus:Record<TableHealth['status'],string>={ready:'Таблица доступна',metadata_unavailable:'Недоступна таблица, геометрия или CRS',not_checked:'Таблица не проверена'};
function parseStatus(value:unknown,source:CatalogSource):ConnectionHealth{
 const x=value as ConnectionHealth;
 if(!x||x.id!==source.id||x.query_mode!=='read_only'||!['ready','partial','unavailable','not_configured','busy'].includes(x.status)||!Array.isArray(x.tables)||x.tables.length!==source.tables.length
 ||new Set(x.tables.map(t=>t.id)).size!==x.tables.length
 ||x.tables.some(t=>!source.tables.some(s=>s.id===t.id)||!['ready','metadata_unavailable','not_checked'].includes(t.status)
   ||t.status==='ready'&&(!Number.isInteger(t.srid)||(t.srid??0)<1||typeof t.geometry_type!=='string')))throw Error('invalid status');
 return x;
}
export function ConnectionsPanel({sources,onSelect}:{sources:CatalogSource[];onSelect?:(source:string,table:string)=>void}){
 const {t,language}=useTranslation();
 const [checks,setChecks]=useState<Record<string,ConnectionHealth|'checking'|'error'>>({}),[working,setWorking]=useState(false);
 const controller=useRef<AbortController|null>(null);
 const fingerprint=JSON.stringify(sources.map(s=>[s.id,s.tables.map(t=>t.id)]));
 useEffect(()=>{controller.current?.abort();controller.current=null;setChecks({});setWorking(false);return()=>controller.current?.abort();},[fingerprint]);
 async function probe(ids:string[]){
  if(controller.current)return;
  const abort=new AbortController();controller.current=abort;setWorking(true);
  for(let i=0;i<ids.length&&!abort.signal.aborted;i+=2){
   await Promise.all(ids.slice(i,i+2).map(async id=>{
    const source=sources.find(s=>s.id===id);if(!source)return;
    setChecks(old=>({...old,[id]:'checking'}));
    try{
     const response=await fetch('/api/catalog/connections/'+encodeURIComponent(id)+'/status',{signal:abort.signal,cache:'no-store'});
     if(!response.ok)throw Error('status unavailable');const status=parseStatus(await response.json(),source);
     if(!abort.signal.aborted)setChecks(old=>({...old,[id]:{...status,checkedAt:Date.now()}}));
    }catch{if(!abort.signal.aborted)setChecks(old=>({...old,[id]:'error'}));}
   }));
  }
  if(controller.current===abort){controller.current=null;setWorking(false);}
 }
 return <section className="data-card connections-panel" aria-label={t("Подключения к базам данных")}>
  <div className="data-section-heading"><h2><Database size={18}/> {t("Подключения к базам данных")} <span className="tag">{sources.length}</span></h2>{sources.length>0&&<StudioButton className="secondary" disabled={working} onClick={()=>void probe(sources.map(s=>s.id))}><RefreshCw size={15}/> {working?t("Проверяем подключения…"):t("Проверить все подключения")}</StudioButton>}</div>
  {!sources.length?<p className="data-empty muted">{t("Нет настроенных подключений PostGIS. Добавьте алиас и разрешённые таблицы в конфигурацию сервера.")}</p>:<>
      {sources.map(source=>{
    const check=checks[source.id];const state=typeof check==='string'?check:check?.status??'unchecked';
    return <details key={source.id} className="connection-card data-disclosure" data-source={source.id} open={sources.length===1||undefined}>
     <summary><Database size={16}/><span className="connection-name"><strong>{source.title}</strong><small>{source.id} · PostGIS · {source.tables.length} {t("таблиц")}</small></span><span className={state==='ready'?'tag connection-state':'small muted connection-state'}>{t(connectionStatus[state])}</span></summary>
     <div className="connection-toolbar"><span className="small muted">{t("Только чтение")}{typeof check==='object'&&typeof check.elapsed_ms==='number'?' · '+check.elapsed_ms+' ms':''}</span>
     {typeof check==='object'&&check.checkedAt&&<p className="small muted">{t("Последняя проверка")}: {new Date(check.checkedAt).toLocaleTimeString(language==='en'?'en-US':'ru-RU')}</p>}
     <StudioButton className="secondary" disabled={working} onClick={()=>void probe([source.id])}>{t("Проверить подключение")}</StudioButton></div>
     <div className="data-connection-tables">{source.tables.map(table=>{
      const health=typeof check==='object'?check.tables.find(v=>v.id===table.id):undefined;
      const available=health?.status==='ready';
      return <div key={table.id} className="structure-row data-table-row" data-table={table.id}>
       <div className="data-table-name"><strong>{table.schema}.{table.table}</strong><p className="small muted">{table.geometry_column} · {table.id}{available?' · EPSG:'+health?.srid+' · '+health?.geometry_type:''}</p>
        </div><span className={health?.status==='metadata_unavailable'?'small warning-text':'small muted'}>{t(health?tableStatus[health.status]:'Таблица не проверена')}</span>
       {onSelect&&<StudioButton className="secondary" disabled={!available} onClick={()=>onSelect(source.id,table.id)}>{t("Выбрать таблицу")}</StudioButton>}
      </div>
     })}</div>
    </details>
   })}
  </>}
 </section>;
}
