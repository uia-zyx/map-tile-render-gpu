import {useEffect,useState} from 'react';
import {Database} from 'lucide-react';
import {postJson} from '../../api/client';
import type {Health} from '../../domain/types';
import {useTranslation} from '../../i18n';
import {DiskCachePanel} from './DiskCachePanel';
type Issue={id:string;reason:string};
type Plan={compile_ready:boolean;maplibre_style_compatible:boolean;query_groups:number;issues:Issue[];maplibre_unsupported:Issue[];native_fidelity_issues:Issue[]};
type Props={prefix:string;revision:string|null;health:Health|null;dirty:boolean;busy:boolean;onChanged:()=>void};
export function TegolaCachePanel({prefix,revision,health,dirty,busy,onChanged}:Props){
 const {t}=useTranslation();const state=health?.tegola_cache;
 const [cap,setCap]=useState(14),[plan,setPlan]=useState<Plan|null>(null),[pending,setPending]=useState(false),[error,setError]=useState('');
 useEffect(()=>{setPlan(null);setError('');},[prefix,revision,cap]);
 useEffect(()=>{if(state?.available&&[14,18,22].includes(state.maxzoom??0))setCap(state.maxzoom!);},[state?.available,state?.maxzoom]);
 const fidelityBlocked=plan?.native_fidelity_issues.some(i=>i.reason!=='exact_point_coordinate_preview')??false;
 const canPlan=!!prefix&&!!revision&&!dirty&&!busy&&!pending&&health?.public_viewer!==true;
 async function check(){if(!canPlan)return;setPending(true);setError('');setPlan(null);try{const p=await postJson<Plan>(prefix+'/tegola/plan',{revision,cache_maxzoom:cap});setPlan(p);}catch(e){setError(String(e));}finally{setPending(false);}}
 async function activate(){if(!canPlan||!plan?.compile_ready||fidelityBlocked||!state?.activation_enabled)return;setPending(true);setError('');try{const result=await postJson<{active:boolean}>(prefix+'/tegola/activate',{revision,cache_maxzoom:cap,allow_quantized_preview:true,offline_only:false});if(!result.active)throw Error('Tegola activation not confirmed');onChanged();setPlan(null);}catch(e){setError(String(e));}finally{setPending(false);}}
 return <section id="live-vector-cache" className="data-card data-project-card" aria-label="Tegola" data-testid="tegola-cache-settings">
 <h2><Database size={18}/> {t('Кеш векторов · Tegola')}</h2>
 <strong role="status">{!health?t('Статус кеша ещё не подтверждён сервером.'):!prefix?t('Выберите или создайте сохранённый проект.'):state?.available?t('Tegola активен'):state?.selected?t('Tegola недоступен: проверьте поколение данных и сохранённый стиль.'):t('Tegola ещё не активирован. Управляемый источник требует проверенного поколения.')}</strong>
 {state?.available&&<small>{t('Логическая область z14')} · XYZ 0–{state.maxzoom} · {t('Поколение источника')}: {state.data_revision?.slice(0,12)}</small>}
 {prefix&&<><label className="field">{t('Максимальный уровень исходного PBF')}<select value={cap} disabled={pending} onChange={e=>setCap(Number(e.target.value))}><option value={14}>14</option><option value={18}>18</option><option value={22}>22</option></select></label>
 <small>{t('PBF квантует геометрию. Выше выбранного уровня MapLibre увеличивает исходный тайл, не добавляя деталей.')}</small>
 {dirty&&<p>{t('Сначала сохраните изменения проекта.')}</p>}
 {state?.activation_enabled!==true&&<p>{t('Активация Tegola отключена оператором: MAP_TEGOLA_ACTIVATION=1.')}</p>}
 {health?.style_features?.vector_mvt!==true&&<p>{t('Выдача PBF отключена оператором: MAP_MVT_ENABLE=1.')}</p>}
 <button type="button" className="secondary" disabled={!canPlan} onClick={()=>void check()}>{t('Проверить совместимость')}</button>
 {plan&&<div role="status"><strong>{plan.compile_ready&&plan.maplibre_style_compatible?t('План совместим с PBF'):t('Сохранённый стиль не полностью совместим с PBF')}</strong><small>{t('Группы запросов')}: {plan.query_groups}</small>
 <ul>{[...plan.issues,...plan.maplibre_unsupported,...plan.native_fidelity_issues].slice(0,30).map((i,n)=><li key={n}>{i.id}: {i.reason}</li>)}</ul>
 <button type="button" className="primary" disabled={!canPlan||!plan.compile_ready||fidelityBlocked||!state?.activation_enabled} onClick={()=>void activate()}>{t(plan.maplibre_style_compatible?'Активировать Tegola':'Активировать Tegola для PNG')}</button></div>}
 {pending&&<small role="status">{t('Проверяем Tegola…')}</small>}{error&&<p role="alert">{error}</p>}</>}
 <small>{t('Растровые файлы и готовые PNG остаются производными данными, а не вторым векторным кешем.')}</small>
 {prefix&&health?.public_viewer!==true&&<DiskCachePanel prefix={prefix} cache={health?.disk_tile_cache} onChanged={onChanged}/>}
 </section>;
}
