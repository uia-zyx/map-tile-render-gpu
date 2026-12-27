import {useEffect,useRef,useState} from 'react';
import {ScanSearch,Table2,X,ChevronLeft,ChevronRight} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {layerAtZoom,HALF} from '../../domain';
import type {Layer} from '../../domain/types';

type Scalar=string|number|boolean|null;
export type InspectorFeature={type:'Feature';layer_id:string;layer_title:string;geometry:unknown;properties:Record<string,Scalar>};
type Result={type:'FeatureCollection';features:InspectorFeature[];columns:string[];has_more?:boolean;offset?:number;skipped_layers?:string[];shared_points_excluded?:boolean};
const PAGE=20;
export function inspectorUrl(prefix:string,layers:string[],coordinate:number[],resolution:number,shared:boolean){
 const [x,y]=coordinate;if(!Number.isFinite(x)||!Number.isFinite(y)||!Number.isFinite(resolution)||resolution<=0||Math.abs(x)>HALF||Math.abs(y)>HALF||!layers.length||layers.length>32)return null;
 const h=resolution/2,b=[x-h,y-h,x+h,y+h];if(b.some(v=>Math.abs(v)>HALF+.001))return null;
 const q=new URLSearchParams({SERVICE:'WMS',VERSION:'1.3.0',REQUEST:'GetFeatureInfo',CRS:'EPSG:3857',BBOX:b.join(','),WIDTH:'1',HEIGHT:'1',LAYERS:layers.join(','),QUERY_LAYERS:layers.join(','),STYLES:'',FORMAT:'image/png',INFO_FORMAT:'application/geo+json',I:'0',J:'0',FEATURE_COUNT:'20',INFO_TOLERANCE:'5'});if(shared)q.set('DECLUTTER','shared');return `${prefix}/wms?${q}`;
}
export function useObjectInspector(prefix:string,layers:Layer[],zoom:number,shared:boolean,blocked:boolean,epoch:number){
 const [open,setOpen]=useState(false),[mode,setMode]=useState<'hit'|'table'>('hit'),[result,setResult]=useState<Result|null>(null),[selected,setSelected]=useState<InspectorFeature|null>(null),[busy,setBusy]=useState(false),[error,setError]=useState(false),[table,setTable]=useState('');
 const ctrl=useRef<AbortController|null>(null);
 const queryable=layers.filter(l=>l.queryable&&l.visible&&l.opacity>0&&layerAtZoom(l,zoom));
 const tables=layers.filter(l=>l.attributesQueryable&&l.visible&&l.opacity>0&&(l.kind!=='postgis'||(l.source_id&&l.table_id)));
 function reset(){ctrl.current?.abort();ctrl.current=null;setResult(null);setSelected(null);setBusy(false);setError(false);}
 useEffect(()=>{reset();return()=>ctrl.current?.abort();},[prefix,epoch,blocked,mode]);
 useEffect(()=>{if(!tables.some(l=>l.id===table))setTable(tables[0]?.id??'');},[table,tables.map(l=>l.id).join(',')]);
 async function request(url:string){ctrl.current?.abort();const next=new AbortController();ctrl.current=next;setBusy(true);setError(false);setSelected(null);setResult(null);
  try{const response=await fetch(url,{signal:next.signal,cache:'no-store'});if(!response.ok)throw Error('HTTP '+response.status);const data=await response.json() as Result;if(data.type!=='FeatureCollection'||!Array.isArray(data.features)||!Array.isArray(data.columns))throw Error('unexpected response');if(!next.signal.aborted){setResult(data);setSelected(data.features[0]??null);}}
  catch{if(!next.signal.aborted)setError(true);}finally{if(!next.signal.aborted)setBusy(false);}}
 function hit(coordinate:number[],resolution:number){if(!open||blocked||mode!=='hit')return;const url=inspectorUrl(prefix,queryable.map(l=>l.id),coordinate,resolution,shared);if(url)void request(url);else{reset();setError(true);}}
 function page(offset:number,id=table){if(blocked||!id||offset<0||offset>10000||!tables.some(l=>l.id===id))return;void request(`${prefix}/layers/${encodeURIComponent(id)}/attributes?offset=${offset}&limit=${PAGE}`);}
 return {open,mode,result,selected,busy,error,blocked,table,tables,queryable,shared,toggle:()=>{reset();setOpen(x=>!x);},close:()=>{reset();setOpen(false);},setMode,setTable:(v:string)=>{reset();setTable(v);},setSelected,hit,page};
}
export function ObjectInspector({model:m}:{model:ReturnType<typeof useObjectInspector>}){
 const {t}=useTranslation();const f=m.selected,r=m.result,offset=r?.offset??0;
 return <aside className="object-inspector" aria-label={t('Объекты карты')}><header><strong><ScanSearch size={18}/> {t('Объекты карты')}</strong><button className="icon-btn" aria-label={t('Закрыть объекты карты')} onClick={m.close}><X size={18}/></button></header>
 <nav><button className={m.mode==='hit'?'active':''} onClick={()=>m.setMode('hit')}><ScanSearch size={15}/> {t('На карте')}</button><button className={m.mode==='table'?'active':''} onClick={()=>m.setMode('table')}><Table2 size={15}/> {t('Таблица')}</button></nav>
 {m.blocked?<p className="notice">{t('Сначала сохраните или отмените изменения карты.')}</p>:m.mode==='hit'?<p className="small muted">{t('Нажмите на геометрию объекта. Подписи и скрытые символы не выбираются.')}{m.shared&&<><br/>{t('В едином PNG точки с общей расстановкой не выбираются.')}</>}</p>:<div className="object-page-controls"><label className="field">{t('Слой')}<select aria-label={t('Слой атрибутов')} value={m.table} onChange={e=>m.setTable(e.target.value)}>{m.tables.map(l=><option key={l.id} value={l.id}>{l.title}</option>)}</select></label><button className="primary wide" disabled={m.busy||!m.table} onClick={()=>m.page(0)}>{t('Показать атрибуты')}</button><p className="small muted">{t('Только чтение. Сохранённые фильтры слоя, все масштабы.')}</p></div>}
 {!m.blocked&&<>{m.busy&&<p role="status">{t('Получение объектов…')}</p>}{m.error&&<p className="notice" role="alert">{t('Не удалось получить объекты. Приблизьте карту или повторите запрос.')}</p>}{r&&<><p className="small muted">{t('Объектов: {count}',{count:r.features.length})}</p>{!r.features.length&&<p>{t('Объекты не найдены.')}</p>}{m.mode==='table'&&<div className="object-table" tabIndex={0}><table><thead><tr><th>№</th>{r.columns.filter(c=>r.features.some(f=>Object.hasOwn(f.properties,c))).map(c=><th key={c}>{c}</th>)}</tr></thead><tbody>{r.features.map((f,i)=><tr key={i} className={m.selected===f?'active':''}><td><button className="text-button" onClick={()=>m.setSelected(f)} aria-label={t('Выбрать объект {number}',{number:offset+i+1})}>{offset+i+1}</button></td>{r.columns.filter(c=>r.features.some(f=>Object.hasOwn(f.properties,c))).map(c=><td key={c}>{String(f.properties[c]??'—')}</td>)}</tr>)}</tbody></table></div>}{m.mode==='hit'&&r.features.length>0&&<div className="object-results">{r.features.map((f,i)=><button key={i} className={m.selected===f?'active':''} onClick={()=>m.setSelected(f)}>{f.properties.name??f.properties.ref??f.layer_title}</button>)}</div>}{m.mode==='table'&&<div className="object-pagination"><button className="icon-btn" disabled={offset===0||m.busy} aria-label={t('Предыдущая страница')} onClick={()=>m.page(Math.max(0,offset-PAGE))}><ChevronLeft size={18}/></button><span>{offset+1}–{offset+r.features.length}</span><button className="icon-btn" disabled={!r.has_more||offset>=10000||m.busy} aria-label={t('Следующая страница')} onClick={()=>m.page(offset+PAGE)}><ChevronRight size={18}/></button></div>}</>}{f&&<section className="object-details"><h3>{f.layer_title}</h3>{Object.keys(f.properties).length?<dl>{Object.entries(f.properties).map(([k,v])=><div key={k}><dt>{k}</dt><dd>{v===null?'—':String(v)}</dd></div>)}</dl>:<p>{t('Нет разрешённых атрибутов.')}</p>}{!f.geometry&&<p className="small muted">{t('Геометрия слишком велика для подсветки.')}</p>}</section>}</>}
 </aside>;
}
