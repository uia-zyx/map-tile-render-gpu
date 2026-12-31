import {StudioButton} from "../layout/StudioGlassControls";
import {useEffect,useRef,useState} from 'react';
import {Filter,Plus,X} from 'lucide-react';
import type {Layer,Style} from '../../domain/types';
import {useTranslation} from '../../i18n';
import {ConditionEditor} from './StyleExpressionOptions';
import {normalizeFeatureFilter,type FeatureFilter,type ExpressionCondition} from '../../domain/style/styleExpressionDomain';

const initial=():ExpressionCondition=>({input:{kind:'field',field:''},op:'eq',value:''});
export function FeatureFilterOptions({style,layer,prefix,onChange}:{style:Style;layer:Layer;prefix?:string;onChange:(p:Partial<Style>)=>void}){
 const {t}=useTranslation(),[open,setOpen]=useState(false),[draft,setDraft]=useState<FeatureFilter>({mode:'all',conditions:[initial()]}),ref=useRef<HTMLDialogElement>(null);
 useEffect(()=>{if(open&&ref.current&&!ref.current.open)ref.current.showModal();},[open]);
 const normalized=normalizeFeatureFilter(draft);
 const change=(i:number,c:ExpressionCondition)=>setDraft({...draft,conditions:draft.conditions.map((r,j)=>i===j?c:r)});
 return <><StudioButton type="button" data-tool-help="display-filter" className="secondary wide feature-filter-trigger" onClick={()=>{setDraft(style.feature_filter?structuredClone(style.feature_filter):{mode:'all',conditions:[initial()]});setOpen(true);}}><Filter size={16}/> {t("Фильтр отображения")}{style.feature_filter&&<span className="tag">{style.feature_filter.conditions.length}</span>}</StudioButton>
 {open&&<dialog ref={ref} className="project-structure-modal focused-node-modal feature-filter-dialog" aria-label={t("Фильтр отображения")} onCancel={e=>{e.preventDefault();setOpen(false);}} onClose={()=>setOpen(false)}>
 <header className="structure-header"><h2>{t("Фильтр отображения")} · {layer.title}</h2><StudioButton type="button" className="icon-btn" aria-label={t("Закрыть")} onClick={()=>setOpen(false)}><X size={18}/></StudioButton></header>
 <div className="structure-content"><label className="field">{t("Логика группы")}<select value={draft.mode} onChange={e=>setDraft({...draft,mode:e.target.value as FeatureFilter['mode']})}><option value="all">{t("Все условия (И)")}</option><option value="any">{t("Любое условие (ИЛИ)")}</option></select></label>
 {draft.conditions.map((c,i)=><ConditionEditor key={i} condition={c} layer={layer} prefix={prefix} index={i+1} onChange={v=>change(i,v)} onRemove={draft.conditions.length>1?()=>setDraft({...draft,conditions:draft.conditions.filter((_,j)=>j!==i)}):undefined}/>)}
 <StudioButton type="button" className="secondary wide" disabled={draft.conditions.length>=8} onClick={()=>setDraft({...draft,conditions:[...draft.conditions,initial()]})}><Plus size={14}/> {t("Добавить условие")}</StudioButton><small className="muted">{t("Только отображение; исходные данные не изменяются.")}</small></div>
 <footer className="structure-footer"><StudioButton type="button" className="secondary" disabled={!style.feature_filter} onClick={()=>{onChange({feature_filter:null});setOpen(false);}}>{t("Удалить фильтр")}</StudioButton><StudioButton type="button" className="primary" disabled={!normalized} onClick={()=>{if(normalized){onChange({feature_filter:normalized});setOpen(false);}}}>{t("Готово")}</StudioButton></footer>
 </dialog>}</>;
}
