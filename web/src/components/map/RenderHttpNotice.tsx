import {RefreshCw} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {failureMessage} from '../../domain/render/renderDiagnosticsDomain';
import {renderFailureMessage,stageMessages,type RenderFailure} from '../../domain/render/renderHttpError';
import type {Layer} from '../../domain/types';
import './RenderHttpNotice.css';
export function RenderHttpNotice({failure,layers,composite,busy,onRetry,onSelect}:{failure:RenderFailure;layers:Layer[];composite:boolean;busy:boolean;onRetry?:()=>void;onSelect?:(id:string)=>void}){
 const {t}=useTranslation();const titles=new Map(layers.map(l=>[l.id,l.title]));
 const name=(id:string)=>titles.has(id)?`${titles.get(id)} (${id})`:id;
 const layerName=(id:string)=>onSelect&&titles.has(id)?<button className="text-button error-layer-link" onClick={()=>onSelect(id)}>{name(id)}</button>:name(id);
 return <aside className="map-tile-error render-http-notice" role="alert" aria-label={t('Ошибка запроса тайла')}>
  <div><strong>{failure.status?`HTTP ${failure.status} · `:''}{t(renderFailureMessage(failure))}</strong>{failure.layer_id&&<div>{t('Слой')}: {layerName(failure.layer_id)}</div>}</div>
  {failure.retryable&&onRetry&&<button className="secondary render-http-retry" onClick={onRetry} disabled={busy}><RefreshCw size={13}/>{t('Повторить запрос')}</button>}
  <details><summary>{t('Где ошибки')}</summary><dl>
   {failure.code&&<><dt>{t('Код ошибки')}</dt><dd>{failure.code}</dd></>}
   {failure.stage&&<><dt>{t('Этап')}</dt><dd>{t(stageMessages[failure.stage])} ({failure.stage})</dd></>}
   {failure.request_id!==null&&<><dt>{t('ID запроса')}</dt><dd>{failure.request_id}</dd></>}
   <dt>{t('Повтор')}</dt><dd>{t(failure.retryable?'Допустим после устранения причины.':'Автоматический повтор не выполняется.')}</dd>
  </dl>{failure.omitted_sources.length>0&&<><strong>{t('Не обработаны')}</strong><ul>{failure.omitted_sources.map((issue,i)=><li key={i}>{layerName(issue.layer_id)} · {t(failureMessage[issue.code])}{issue.source_alias&&<small> · {t('Источник:')} {issue.source_alias}</small>}{issue.mask_source_id&&<small> · {t('Маска недоступна:')} {layerName(issue.mask_source_id)}</small>}</li>)}</ul></>}{composite&&<small>{t('Раздельные запросы не выполняются.')}</small>}</details>
 </aside>;
}
