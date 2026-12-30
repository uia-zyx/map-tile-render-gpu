import {Database} from 'lucide-react';
import type {Health} from '../../domain/types';
import {useTranslation} from '../../i18n';
import {DiskCachePanel} from './DiskCachePanel';
import type {TegolaPreparation} from './useTegolaPreparation';
import {TegolaPlanDetails} from './TegolaPlanDetails';
type Props={previewActive?:boolean;prefix:string;health:Health|null;dirty:boolean;currentRevision:string|null;preparation:TegolaPreparation;titles:Record<string,string>;onChanged:()=>void};
export function TegolaCachePanel({previewActive,prefix,health,dirty,currentRevision,preparation:p,titles,onChanged}:Props){
 const {t}=useTranslation();const state=health?.tegola_cache;const current=!!state?.available&&!!currentRevision&&state.style_revision===currentRevision;
 return <section id="live-vector-cache" className="data-card data-project-card" aria-label="Tegola" data-testid="tegola-cache-settings">
 <h2><Database size={18}/> {t('Кеш векторов · Tegola')}</h2>
 <strong role="status">{previewActive?t('Частичный просмотр Tegola'):!health?t('Статус кеша ещё не подтверждён сервером.'):!prefix?t('Выберите или создайте сохранённый проект.'):current?t('Tegola активен'):state?.selected?t('Tegola недоступен: проверьте поколение данных и сохранённый стиль.'):t('Tegola ещё не активирован. Управляемый источник требует проверенного поколения.')}</strong>
 {current&&<small>{t('Логическая область z14')} · XYZ 0–{state?.maxzoom} · {t('Поколение источника')}: {state?.data_revision?.slice(0,12)}</small>}
 {current&&state?.maplibre_unsupported===true&&<small>{t('Полный стиль доступен в PNG; PBF не воспроизводит все элементы.')}</small>}
 {prefix&&<><label className="field">{t('Максимальный уровень исходного PBF')}<select value={p.cap} disabled={!!p.phase} onChange={e=>p.setCap(Number(e.target.value))}><option value={14}>14</option><option value={18}>18</option><option value={22}>22</option></select></label>
 <small>{t('PBF квантует геометрию. Выше выбранного уровня MapLibre увеличивает исходный тайл, не добавляя деталей.')}</small>
 {dirty&&<p>{t('Сначала сохраните изменения проекта.')}</p>}
 {state?.activation_enabled!==true&&<p>{t('Активация Tegola отключена оператором: MAP_TEGOLA_ACTIVATION=1.')}</p>}
 {health?.style_features?.vector_mvt!==true&&<p>{t('Выдача PBF отключена оператором: MAP_MVT_ENABLE=1.')}</p>}
 <button type="button" className="primary" disabled={!p.canPrepare} onClick={()=>void p.prepare()}>{t('Подготовить кеш Tegola')}</button>
 <button type="button" className="secondary" disabled={!p.canPlan} onClick={()=>void p.check()}>{t('Проверить совместимость')}</button>
 <TegolaPlanDetails preparation={p} titles={titles}/>
 {p.plan&&p.plan.safe_automatic_native!==true&&<button type="button" className="secondary" disabled={!p.canActivate} onClick={()=>void p.activate()}>{t(p.requiresConfirmation?'Подтвердить точность и активировать PNG':p.plan.partial_preview_ready?'Показать исправные слои':p.plan.maplibre_style_compatible?'Активировать Tegola':'Активировать Tegola для PNG')}</button>}
 </>}
 <small>{t('Растровые файлы и готовые PNG остаются производными данными, а не вторым векторным кешем.')}</small>
 {prefix&&health?.public_viewer!==true&&<DiskCachePanel prefix={prefix} cache={health?.disk_tile_cache} onChanged={onChanged}/>}
 </section>;
}
