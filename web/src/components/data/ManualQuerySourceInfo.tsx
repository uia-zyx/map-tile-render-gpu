import {useTranslation} from '../../i18n';
import {filterable,type FilterColumn} from '../../domain/data/filterDomain';
import {quotedManualColumn} from '../../domain/data/manualQueryDomain';
type Meta={schema?:string;table?:string;geometry_type?:string;geometry_column?:string;srid?:number;columns:FilterColumn[]};
const types:Record<string,string>={integer:'Целое число',number:'Число',boolean:'Да / нет',text:'Текст',uuid:'Идентификатор'};
/** Capability comes from server discovery, never inferred from project name
 * or a SQL string. No claims of arbitrary SQL execution are made here. */
export function ManualQuerySourceInfo({meta,enabled,onField}:{meta:Meta;enabled:boolean;onField?:(text:string)=>void}){
 const {t}=useTranslation();const fields=filterable(meta.columns);
 return <details className="data-disclosure manual-query-source" data-testid="manual-query-source">
 <summary>{t('Контракт источника и поля')} · {fields.length}</summary>
 <dl className="metadata-grid">
 {meta.schema&&meta.table&&<><dt>{t('Таблица')}</dt><dd>{meta.schema}.{meta.table}</dd></>}
 {meta.geometry_type&&<><dt>{t('Геометрия')}</dt><dd>{meta.geometry_type}</dd></>}
 {meta.geometry_column&&<><dt>{t('Поле геометрии')}</dt><dd>{meta.geometry_column}</dd></>}
 {typeof meta.srid==='number'&&<><dt>{t('Координаты')}</dt><dd>EPSG:{meta.srid}</dd></>}
 </dl>
 <p className="small muted">{t(enabled?'SQL-WHERE сохраняет только условие отбора. Геометрия, SRID и поля исходного каталога не меняются.':'SQL-WHERE отключён в этой установке; визуальные условия доступны.')}</p>
 <p className="small muted">{t('Сложные SELECT, объединения и вычисляемая геометрия требуют отдельного разрешённого источника в каталоге. Произвольный SQL здесь не выполняется.')}</p>
 {fields.length>0&&<ul className="source-attributes">{fields.map(c=><li key={c.name}><strong>{c.name}</strong><span>{c.pg_type??t(types[c.kind]??c.kind)}</span>{onField&&<button type="button" className="text-button" title={t('Вставить имя поля')} aria-label={t('Вставить имя поля')+' '+c.name} onClick={()=>onField(quotedManualColumn(c.name))}>+</button>}</li>)}</ul>}
 </details>;
}
