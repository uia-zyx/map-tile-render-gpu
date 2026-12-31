import {StudioButton} from "../layout/StudioGlassControls";
import {Database} from 'lucide-react';
import type {Health} from '../../domain/types';
import {useTranslation} from '../../i18n';
import {DiskCachePanel} from './DiskCachePanel';
import type {TegolaPreparation} from './useTegolaPreparation';
import {TegolaPlanDetails} from './TegolaPlanDetails';
type Props={previewActive?:boolean;prefix:string;health:Health|null;dirty:boolean;currentRevision:string|null;preparation:TegolaPreparation;titles:Record<string,string>;onChanged:()=>void};
export function TegolaCachePanel({previewActive,prefix,health,dirty,currentRevision,preparation:p,titles,onChanged}:Props){
 const {t}=useTranslation();const state=health?.tegola_cache;const current=!!state?.available&&!!currentRevision&&state.style_revision===currentRevision;
 const sameCap=current&&p.cap===state?.maxzoom;
 const actionNeeded=!sameCap||previewActive;
 // One primary action for the current plan; don't repeat activation when the
 // saved generation is already ready. A manual compatibility check is optional.
 const activate=p.canActivate&&!!p.plan;
 const blocked=dirty?t('Сначала сохраните изменения проекта.'):health&&state?.activation_enabled===false?t('Активация Tegola отключена оператором: MAP_TEGOLA_ACTIVATION=1.'):'';
 return <section id="live-vector-cache" className="data-card data-project-card" aria-label="Tegola" data-testid="tegola-cache-settings">
 <h2><Database size={18}/> {t('Кеш векторов · Tegola')}</h2>
 {!p.phase&&<strong role="status">{previewActive?t('Частичный просмотр Tegola'):!health?t('Статус кеша ещё не подтверждён сервером.'):!prefix?t('Выберите или создайте сохранённый проект.'):current?t('Tegola активен'):state?.selected?t('Tegola недоступен: проверьте поколение данных и сохранённый стиль.'):t('Tegola ещё не активирован. Управляемый источник требует проверенного поколения.')}</strong>}
 {current&&<small>XYZ 0–{state?.maxzoom}</small>}
 {current&&state?.maplibre_unsupported===true&&!p.plan&&<small className="muted">{t(state.maplibre_preview_available?'Часть эффектов пропущена или упрощена в PBF. PNG сохраняет исходный стиль.':'PBF-предпросмотр недоступен для текущего набора слоёв.')}</small>}
 {prefix&&<>
  <label className="field">{t('Максимальный уровень исходного PBF')}<select value={p.cap} disabled={!!p.phase} onChange={e=>p.setCap(Number(e.target.value))}><option value={14}>14</option><option value={18}>18</option><option value={22}>22</option></select></label>
  {blocked&&<small className="muted">{blocked}</small>}
  {actionNeeded&&!p.phase&&<StudioButton type="button" data-tool-help="tegola" className="primary" disabled={activate?!p.canActivate:!p.canPrepare} onClick={()=>void (activate?p.activate():p.prepare())}>{t(activate?p.requiresConfirmation?'Подтвердить точность и активировать PNG':p.plan?.partial_preview_ready?'Показать исправные слои':p.plan?.maplibre_style_compatible?'Активировать Tegola':'Активировать Tegola для PNG':previewActive?'Повторить проверку':'Подготовить кеш Tegola')}</StudioButton>}
  <TegolaPlanDetails preparation={p} titles={titles} active={sameCap&&!previewActive}/>
  <details className="data-disclosure">
   <summary>{t('Совместимость и детали кеша')}</summary>
   {current&&<small>{t('Логическая область z14')} · {t('Поколение источника')}: {state?.data_revision?.slice(0,12)}</small>}
   <small>{t('PBF квантует геометрию. Выше выбранного уровня MapLibre увеличивает исходный тайл, не добавляя деталей.')}</small>
   {health&&health.style_features?.vector_mvt===false&&<small>{t('Выдача PBF отключена оператором: MAP_MVT_ENABLE=1.')}</small>}
   <small>{t('Растровые файлы и готовые PNG остаются производными данными, а не вторым векторным кешем.')}</small>
   <StudioButton type="button" className="secondary" disabled={!p.canPlan} onClick={()=>void p.check()}>{t('Проверить совместимость')}</StudioButton>
  </details>
 </>}
 {prefix&&health?.public_viewer!==true&&<DiskCachePanel prefix={prefix} cache={health?.disk_tile_cache} onChanged={onChanged}/>}
 </section>;
}
