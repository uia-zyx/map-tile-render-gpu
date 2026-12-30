import type {TegolaIssue,TegolaPreparation} from './useTegolaPreparation';
import {nativePlanCompatible} from './useTegolaPreparation';
import {useTranslation} from '../../i18n';
export const tegolaReasonLabels:Record<string,string>={
 tegola_query_relation_or_column_missing:'SQL Tegola обращается к отсутствующей таблице или колонке.',
 tegola_query_permission_denied:'Роль PostgreSQL не может прочитать данные запроса Tegola.',
 tegola_query_type_unsupported:'Тип поля или функция SQL Tegola не поддерживается.',
 tegola_query_syntax_invalid:'Сформированный SQL Tegola не прошёл синтаксическую проверку.',
 tegola_query_preflight_timeout:'Проверка SQL Tegola не завершилась вовремя.',
 tegola_query_validation_unavailable:'Не удалось проверить сформированный SQL Tegola.',
 tegola_query_output_schema_mismatch:'SQL Tegola возвращает неожиданный набор полей или типы.',
 query_preflight_budget:'Превышен безопасный лимит проверок SQL Tegola. Исправьте ошибки и повторите.',
 catalog_relation_or_geometry_missing:'Таблица или колонка геометрии не найдена. Проверьте источник слоя.',
 catalog_metadata_timeout:'Метаданные источника не получены вовремя. Повторите проверку.',
 catalog_connection_unavailable:'Источник данных недоступен. Проверьте подключение.',
 catalog_permission_denied:'У роли PostgreSQL нет прав чтения источника. Проверьте разрешения подключения.',
 catalog_metadata_or_geometry_unsupported:'Тип геометрии или метаданные источника не поддерживаются.',
 catalog_metadata_unavailable:'Метаданные источника не удалось проверить.',
 required_field_not_authorized:'Поле оформления не разрешено политикой источника.',
 required_scalar_field_missing:'Поле оформления или маски отсутствует. Проверьте источник.',
 required_scalar_field_type_unsupported:'Тип поля оформления или маски не поддерживается.',
 managed_tag_schema_unavailable:'Схема атрибутов тегов не соответствует профилю источника.',
 invalid_or_reserved_field:'Недопустимое или зарезервированное имя поля.',
 projected_field_budget:'Слишком много полей для профиля Tegola. Сократите выборку.',
 mask_dependency_unavailable:'Источник пространственной маски несовместим. Слой скрыт целиком.',
 native_style_not_maplibre_basic:'Сложное оформление требует серверный PNG',
 non_tegola_source:'Источник не относится к векторным тайлам Tegola',
 exact_point_coordinate_preview:'Координаты точечных объектов: проверенный точный профиль',
 native_complete_geometry_bounded_preview:'Исходная геометрия для PNG: проверяемый профиль с ограничениями объёма',
 managed_zero_buffer_mask_quantized_preview:'Маски без буфера: проверяемый профиль MVT',
 coarser_overlay_quantization:'Недостаточная точность геометрии вспомогательного слоя',
 shared_extent_requires_covered_viewport:'Для совместной области требуется покрытие исходного тайла',
 typed_catalog_predicate_unsupported:'Условие выборки не поддерживается компилятором',
 typed_catalog_predicate_or_measured_profile_unsupported:'Условие или линейный профиль не поддерживается',
 line_full_path_dash_phase:'Требуется исходная фаза штрихов по полной линии',
 line_full_path_label_anchor:'Требуется исходная привязка подписи по полной линии',
};
export function TegolaPlanDetails({preparation,titles={},active=false}:{preparation:TegolaPreparation;titles?:Record<string,string>;active?:boolean}){
 const {t}=useTranslation();const p=preparation.plan;
 if(!p&&!preparation.phase&&!preparation.error)return null;
 const groups=(kind:string,issues:TegolaIssue[])=>{const grouped=new Map<string,string[]>();for(const i of issues)grouped.set(i.reason,[...(grouped.get(i.reason)??[]),titles[i.id]&&titles[i.id]!==i.id?titles[i.id]+' · '+i.id:i.id]);return grouped.size>0&&<details className="data-disclosure"><summary>{t(kind)} · {issues.length}</summary>{[...grouped].map(([reason,ids])=><div key={reason}><strong>{t(tegolaReasonLabels[reason]??reason)}</strong><small> ({reason})</small><ul>{[...new Set(ids)].map(id=><li key={id}>{id}</li>)}</ul></div>)}</details>};
 return <div className="tegola-plan" data-testid="tegola-plan">
 {preparation.phase&&<p role="status">{t(preparation.phase==='planning'?'Проверяем Tegola…':'Подготавливаем и проверяем кеш Tegola…')}</p>}
 {preparation.error&&<p role="alert">{preparation.error}</p>}
 {p&&<>{!preparation.phase&&(!active||p.issues.length>0||preparation.requiresConfirmation)&&<strong role="status">{preparation.requiresConfirmation?t('План PNG готов к активации. Требуется подтвердить ограничения точности на отдельных масштабах.'):p.partial_preview_ready?t('Ошибки исключают полную публикацию. Исправные слои доступны в частичном просмотре.'):!nativePlanCompatible(p)?t('Подготовка заблокирована: есть неподдерживаемые параметры PNG или ошибки источников.'):p.maplibre_style_compatible?t('План совместим с PBF'):t('Полный стиль доступен в PNG; PBF не воспроизводит все элементы.')}</strong>}
 {!active&&<small>{t('Группы запросов')}: {p.query_groups}</small>}
 {groups('Ошибки подготовки',p.issues)}{groups('Точность PNG',p.native_fidelity_issues)}{groups('Ограничения PBF',p.maplibre_unsupported)}
 </>}
 </div>;
}
