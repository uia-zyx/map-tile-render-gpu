import {AlertTriangle,RefreshCw} from 'lucide-react';
import './RenderDiagnostics.css';
import {useTranslation} from '../../i18n';
import {tegolaReasonLabels} from '../data/TegolaPlanDetails';
import {failureMessage,type LayerIssue,type summarizeDiagnostics} from '../../domain/render/renderDiagnosticsDomain';
import type {Layer} from '../../domain/types';
export function LayerDiagnosticsBadge({issues}:{issues:LayerIssue[]}){
 const {t}=useTranslation();if(!issues.length)return null;
 return <span className="tag pending layer-diagnostic-badge" role="status" title={issues.map(i=>t(i.reason?tegolaReasonLabels[i.reason]??failureMessage[i.code]:failureMessage[i.code])).join(' · ')}><AlertTriangle size={12}/>{t('Ошибка источника')}</span>;
}
export function RenderDiagnostics({summary,layers,onRetry,onSelect}:{summary:ReturnType<typeof summarizeDiagnostics>;layers:Layer[];onRetry:()=>void;onSelect:(id:string)=>void}){
 const {t}=useTranslation();if(!summary.partialTiles)return null;
 const titles=new Map(layers.map(l=>[l.id,l.title]));
 return <aside className="render-diagnostics notice warning" role="alert" aria-label={t('Ошибки отрисовки')}>
  <div className="render-diagnostics-heading"><AlertTriangle size={16}/><strong>{t('Карта отрисована частично')}</strong><button className="secondary" onClick={onRetry}><RefreshCw size={14}/>{t('Повторить запрос')}</button></div>
  {summary.allFailedTiles>0&&<p>{t('Ни один слой не отрисован на части карты.')}</p>}
  <p>{t('Частичные тайлы этого масштаба: {count}',{count:summary.partialTiles})}. {t('Исправные слои остаются на карте.')}</p>
  {summary.expiredTiles>0&&<p>{t('Карта содержит ранее отрисованные частичные тайлы. Повторите запрос для обновления.')}</p>}
  {summary.unknownTiles>0&&<p>{t('Подробности отдельных ошибок недоступны. Повторите запрос.')}</p>}
  {summary.layers.size>0&&<details><summary>{t('Где ошибки')}</summary><ul>{[...summary.layers].map(([id,issues])=><li key={id}><button className="text-button" onClick={()=>onSelect(id)}>{titles.get(id)??id}</button>{issues.map((i,n)=><div key={n}>{i.source_alias&&<small>{t('Источник:')} {i.source_alias}</small>}<div>{t(i.reason?tegolaReasonLabels[i.reason]??failureMessage[i.code]:failureMessage[i.code])}{i.reason&&<small> ({i.reason})</small>}</div>{i.mask_source_id&&<small>{t('Маска недоступна:')} {titles.get(i.mask_source_id)??i.mask_source_id}. {t('Слой скрыт целиком.')}</small>}</div>)}</li>)}</ul></details>}
 </aside>;
}
