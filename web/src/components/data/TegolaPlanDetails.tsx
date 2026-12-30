import type {TegolaIssue,TegolaPreparation} from './useTegolaPreparation';
import {nativePlanCompatible} from './useTegolaPreparation';
import {useTranslation} from '../../i18n';
const reasonLabels:Record<string,string>={
 native_style_not_maplibre_basic:'Сложное оформление требует серверный PNG',
 non_tegola_source:'Источник не относится к векторным тайлам Tegola',
 exact_point_coordinate_preview:'Координаты точечных объектов: проверенный точный профиль',
 coarser_overlay_quantization:'Недостаточная точность геометрии вспомогательного слоя',
 shared_extent_requires_covered_viewport:'Для совместной области требуется покрытие исходного тайла',
 typed_catalog_predicate_unsupported:'Условие выборки не поддерживается компилятором',
 typed_catalog_predicate_or_measured_profile_unsupported:'Условие или линейный профиль не поддерживается',
 line_full_path_dash_phase:'Требуется исходная фаза штрихов по полной линии',
 line_full_path_label_anchor:'Требуется исходная привязка подписи по полной линии',
 line_full_path_arrow_phase:'Требуется исходная фаза стрелок по полной линии',
 line_complete_geometry_generalization:'Генерализация требует полной линии',
 polygon_complete_geometry_generalization:'Генерализация требует полного полигона',
 polygon_complete_geometry_anchor:'Подпись требует привязку к полному полигону',
 polygon_full_ring_dash_phase:'Штриховка контура требует полного кольца',
 external_data_revision_required:'Внешнему источнику нужна подтверждённая версия данных',
 managed_generation_verification_required:'Управляемая версия данных не подтверждена',
 stale_managed_generation:'Версия управляемого источника изменилась',
 multiple_or_stale_source_scopes:'Разные или устаревшие области подключения',
 unsupported_crs_dimension_or_geometry:'Геометрия, размерность или система координат не поддерживается этим профилем',
 native_style_or_public_fields_unsupported:'Стиль или набор атрибутов не поддерживается этим профилем',
 source_simplification_depends_on_actual_zoom:'Упрощение зависит от реального уровня исходных тайлов',
 style_search_buffer_exceeds_tegola_anchor:'Область поиска стиля выходит за покрытие исходного тайла',
 unbound_or_overlay_source:'Нет совместимой привязки исходной геометрии',
 no_postgis_sources:'В проекте нет источников PostGIS',
 query_group_budget:'Превышен допустимый объём групп запроса',
 exact_point_transport_field_budget:'Превышено допустимое число полей точечного профиля',
 managed_mask_source_profile_unsupported:'Взаимодействие с маской не поддерживается текущим профилем',

};
const guidance:Record<string,string>={
 external_data_revision_required:'Оператору: укажите версию разрешённого источника в MAP_TEGOLA_EXTERNAL_REVISIONS_JSON.',
 managed_generation_verification_required:'Проверьте опубликованную версию источника и подключение проекта.',
 stale_managed_generation:'Обновите подключение к актуальной версии данных и повторите подготовку.',
 multiple_or_stale_source_scopes:'Текущий профиль требует совместимой области доступа. Проверьте подключения; сохранённые слои не изменены.',
 unsupported_crs_dimension_or_geometry:'Проверьте геометрию, SRID и размерность в данных источника.',
 native_style_or_public_fields_unsupported:'Проверьте поля и свойства оформления слоя; не отключайте нужное оформление ради подготовки.',
 source_simplification_depends_on_actual_zoom:'Проверьте максимальный уровень исходных тайлов и настройки генерализации.',
 style_search_buffer_exceeds_tegola_anchor:'Проверьте покрытие исходного тайла; больший зум не всегда решает проблему.',
 unbound_or_overlay_source:'Проверьте привязку разрешённого источника в данных проекта.',
 no_postgis_sources:'Используйте обычный PNG или подключите разрешённый источник PostGIS.',
};
export function TegolaPlanDetails({preparation,titles={},onLayer}:{preparation:TegolaPreparation;titles?:Record<string,string>;onLayer?:(id:string)=>void}){
 const {t}=useTranslation();const p=preparation.plan;
 if(!p&&!preparation.phase&&!preparation.error)return null;
  const groups=(kind:string,issues:TegolaIssue[])=>{
  const grouped=new Map<string,Set<string>>();for(const i of issues){const ids=grouped.get(i.reason)??new Set<string>();ids.add(i.id);grouped.set(i.reason,ids);}
  return grouped.size>0&&<details className="data-disclosure"><summary>{t(kind)} · {issues.length}</summary>{[...grouped].map(([reason,ids])=><div key={reason}><strong>{t(reasonLabels[reason]??reason)}</strong><small> ({reason})</small>{guidance[reason]&&<p className="small muted">{t(guidance[reason])}</p>}<ul>{[...ids].map(id=><li key={id}>{titles[id]&&onLayer?<button type="button" className="text-button" onClick={()=>onLayer(id)} aria-label={t('Открыть слой на карте')+' '+titles[id]}>{titles[id]}{titles[id]!==id?' · '+id:''}</button>:titles[id]??id}</li>)}</ul></div>)}</details>;
 };

 return <div className="tegola-plan" data-testid="tegola-plan">
 {preparation.phase&&<p role="status">{t(preparation.phase==='planning'?'Проверяем Tegola…':'Подготавливаем и проверяем кеш Tegola…')}</p>}
 {preparation.error&&<p role="alert">{preparation.error}</p>}
 {p&&<><strong role="status">{!nativePlanCompatible(p)?t('Подготовка заблокирована: сохранённый стиль не изменён.'):p.maplibre_style_compatible?t('План совместим с PBF'):t('Полный стиль доступен в PNG; PBF не воспроизводит все элементы.')}</strong><small>{t('Группы запросов')}: {p.query_groups}</small>
 {groups('Ошибки подготовки',p.issues)}{groups('Точность PNG',p.native_fidelity_issues)}{groups('Ограничения PBF',p.maplibre_unsupported)}
 </>}
 </div>;
}
