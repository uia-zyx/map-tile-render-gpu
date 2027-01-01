import {useTranslation} from '../../i18n';
import {useEffect,useState} from 'react';
import {getJson} from '../../api/client';
import {previewable,type FilterColumn} from '../../domain/data/filterDomain';
import type {ToolHelpId} from '../../domain/ui/toolHelp';
import type {Layer} from '../../domain/types';

/** Select only fields discovered for the actual selected source. A manually named
 * feature property remains supported for local files and nested JSON tags;
 * it is not interpreted as SQL or a PostgreSQL expression. */
export function MaskAttributeField({source,prefix='',value,onChange,label='Атрибут источника маски',manualLabel='Поле маски вручную',maxLength=128,help}:{source?:Layer;prefix?:string;value:string;onChange:(field:string)=>void;label?:string;manualLabel?:string;maxLength?:number;help?:ToolHelpId}){
 const {t,language}=useTranslation();
 const path=source?.source_id&&source?.table_id?(prefix?prefix+'/catalog/':'/api/catalog/')+encodeURIComponent(source.source_id)+'/'+encodeURIComponent(source.table_id):'';
 const [metadata,setMetadata]=useState<{path:string;columns:FilterColumn[]}|null>(null),[error,setError]=useState(''),[manual,setManual]=useState(false);
 const fields=metadata?.path===path?[
  ...previewable(metadata.columns),...metadata.columns.filter(f=>['json','jsonb'].includes(f.pg_type??''))
 ]:(source?.field_hints??Object.entries(source?.vector_tile_fields??{}).map(([name,type])=>({name,types:[type]}))).map(f=>({name:f.name,kind:f.types.join(' / '),pg_type:undefined}));
 useEffect(()=>{setMetadata(null);setError('');setManual(false);if(!path)return;const ctrl=new AbortController();getJson<{id:string;columns:FilterColumn[]}>(path,ctrl.signal).then(result=>{
  if(ctrl.signal.aborted)return;
  if(result.id!==source?.table_id||!Array.isArray(result.columns))throw Error('Некорректная схема источника');
  setMetadata({path,columns:result.columns});
 }).catch(()=>{if(!ctrl.signal.aborted)setError('Атрибуты источника недоступны; можно указать известное поле вручную.');});return()=>ctrl.abort();},[path,source?.id]);
 const custom=manual||!fields.some(f=>f.name===value);
 return <>
  {fields.length>0&&<label className="field" data-tool-help={help}>{t(label)}<select aria-label={t(label)} value={custom?'':value} onChange={e=>{if(e.target.value){setManual(false);onChange(e.target.value);}else setManual(true);}}><option value="">{t("Другое поле (например, вложенный тег)")}</option>{fields.map(f=><option key={f.name} value={f.name}>{f.name} · {f.pg_type??f.kind}</option>)}</select></label>}
  {custom&&<label className="field" data-tool-help={help}>{t("Поле атрибутов")}<input aria-label={t(manualLabel)} maxLength={maxLength} value={value} placeholder={t("name или details.height")} onChange={e=>{setManual(true);onChange(e.target.value);}}/></label>}
  {path&&!metadata&&!error&&<p className="small muted">{t("Получаем атрибуты выбранного слоя…")}</p>}
  {error&&<p className="small muted">{t(error)}</p>}
  {!path&&!fields.length&&<p className="small muted">{t("Список полей недоступен. Укажите точное имя свойства.")}</p>}
 </>;
}

