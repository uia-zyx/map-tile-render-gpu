import {StudioTabs} from "../layout/StudioGlassControls";
import {useState} from 'react';
import {useTranslation} from '../../i18n';
import {scaleRangeLabel,validScaleRange} from '../../domain';
import {zoomTrack} from '../../domain/ui/workspaceLayout';
import {clearsVisibilityConstraint,switchVisibilityUnit,visibilityUnit,type VisibilityPatch,type VisibilityUnit,type ZoomBounds} from '../../domain/style/visibilityDomain';
import type {ScaleRange} from '../../domain/types';

type Props={bounds:ZoomBounds;zoomRange:ZoomBounds;scaleRange:ScaleRange;effectiveZoom:ZoomBounds;effectiveScale:ScaleRange;zoom:number;disabled?:boolean;onChange:(patch:VisibilityPatch)=>void};
const choices=(lo:number,hi:number)=>Array.from({length:Math.max(0,hi-lo+1)},(_,i)=>lo+i);
const hasScale=(range:ScaleRange)=>range.min_scale_denominator!=null||range.max_scale_denominator!=null;

export function ProjectVisibilityOptions(p:Props){
 const {t}=useTranslation();
 const [mode,setMode]=useState<VisibilityUnit>(()=>visibilityUnit(p.bounds,p.zoomRange,p.scaleRange));
 const [min,max]=p.zoomRange,[lo,hi]=p.bounds;
 const rangeText=(range:ZoomBounds)=>range[0]>range[1]?t("Нет общего диапазона"):`z${range[0]}–${range[1]}`;
 const valid=validScaleRange(p.scaleRange);
 const track=zoomTrack(min,max,p.zoom);
 const selectMode=(next:VisibilityUnit)=>{
  if(next==='legacy'||next===mode||p.disabled)return;
  if(clearsVisibilityConstraint(next,p.bounds,p.zoomRange,p.scaleRange)&&
    !window.confirm(next==='zoom'?t("Перейти на z? Сохранённое ограничение 1:N будет снято."):t("Перейти на 1:N? Сохранённое ограничение z будет снято.")))return;
  p.onChange(switchVisibilityUnit(next,p.bounds));setMode(next);
 };
 const zoomEffective=p.effectiveZoom[0]!==min||p.effectiveZoom[1]!==max;
 const scaleEffective=p.effectiveScale.min_scale_denominator!==p.scaleRange.min_scale_denominator||p.effectiveScale.max_scale_denominator!==p.scaleRange.max_scale_denominator;
 const legacy=mode==='legacy';
 return <section className="inspector-section node-visibility" aria-label={t("Видимость")}>
  <div className="visibility-heading"><div className="section-title">{t("Видимость")}</div>{legacy||p.disabled?<select data-tool-help="zoom-range" aria-label={t("Единица видимости")} value={mode} disabled={p.disabled} onChange={e=>selectMode(e.target.value as VisibilityUnit)}>
   {legacy&&<option value="legacy" disabled>{t("Сохранённые два ограничения")}</option>}
   <option value="zoom">{t("Приближение (z)")}</option><option value="scale">{t("Масштаб (1:N)")}</option>
  </select>:<StudioTabs label={t("Единица видимости")} value={mode as "zoom"|"scale"} options={[{value:"zoom",label:t("Приближение (z)")},{value:"scale",label:t("Масштаб (1:N)")}]} onChange={selectMode}/>}</div>
  {legacy?<div className="visibility-legacy" role="status"><strong>{rangeText(p.zoomRange)} · {scaleRangeLabel(p.scaleRange)}</strong><small className="muted">{t("Действуют оба ограничения. Выберите единицу, чтобы оставить одно.")}</small></div>:mode==='zoom'?<>
   <div className="node-zoom-controls"><label className="field">{t("От z")}<select data-tool-help="zoom-range" aria-label={t("Минимальное приближение")} value={min} disabled={p.disabled} onChange={e=>p.onChange({min_zoom:Number(e.target.value)})}>{choices(lo,Math.min(hi,max)).map(z=><option key={z} value={z}>z{z}</option>)}</select></label><span aria-hidden="true">–</span><label className="field">{t("До z")}<select data-tool-help="zoom-range" aria-label={t("Максимальное приближение")} value={max} disabled={p.disabled} onChange={e=>p.onChange({max_zoom:Number(e.target.value)})}>{choices(Math.max(lo,min),hi).map(z=><option key={z} value={z}>z{z}</option>)}</select></label></div>
   <div className="zoom-range-track visibility-range-track" aria-hidden="true"><i style={{left:track.start+'%',width:track.width+'%'}}/><b className={!track.visible?'outside':''} style={{left:track.marker+'%'}}/></div>
  </>:<>
   <div className="node-zoom-controls scale-pair">
    <label className="field" title={t("Скрыть на указанном масштабе и ближе.")}>{t("При приближении")}<span className="scale-input"><span aria-hidden="true">1:</span><input data-tool-help="zoom-range" aria-label={t("Граница при приближении")} type="number" step="any" min="0" placeholder={t("Без ограничения")} value={p.scaleRange.min_scale_denominator??''} aria-invalid={!valid} disabled={p.disabled} onChange={e=>p.onChange({min_scale_denominator:e.target.value===''?undefined:Number(e.target.value)})}/></span></label>
    <span aria-hidden="true">–</span>
    <label className="field" title={t("Скрыть дальше указанного масштаба. На самой границе слой ещё виден.")}>{t("При отдалении")}<span className="scale-input"><span aria-hidden="true">1:</span><input data-tool-help="zoom-range" aria-label={t("Граница при отдалении")} type="number" step="any" min="0" placeholder={t("Без ограничения")} value={p.scaleRange.max_scale_denominator??''} aria-invalid={!valid} disabled={p.disabled} onChange={e=>p.onChange({max_scale_denominator:e.target.value===''?undefined:Number(e.target.value)})}/></span></label>
   </div>
   {!valid&&<small className="warning-text">{t("Проверьте границы масштаба")}</small>}
  </>}
  {(lo>0||hi<22)&&<small className="muted">{t("Ограничение источника: z{min}–{max}",{min:lo,max:hi})}</small>}
  {(zoomEffective||scaleEffective||mode==='zoom'&&hasScale(p.effectiveScale)||mode==='scale'&&(p.effectiveZoom[0]!==lo||p.effectiveZoom[1]!==hi))&&<small className="muted" role="status">{t("С учётом групп и источника:")} {rangeText(p.effectiveZoom)}{hasScale(p.effectiveScale)?' · '+scaleRangeLabel(p.effectiveScale):''}</small>}
  {mode==='zoom'&&(min!==lo||max!==hi)?<button className="text-button visibility-reset" type="button" disabled={p.disabled} onClick={()=>p.onChange({min_zoom:lo,max_zoom:hi})}>{t("Сбросить ограничения")}</button>:mode==='scale'&&hasScale(p.scaleRange)?<button className="text-button visibility-reset" type="button" disabled={p.disabled} onClick={()=>p.onChange({min_scale_denominator:undefined,max_scale_denominator:undefined})}>{t("Сбросить ограничения")}</button>:null}
 </section>;
}
