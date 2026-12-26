import {useTranslation} from '../i18n';
import {RotateCcw} from 'lucide-react';
import {formatScale,scaleIncludes,tileScaleDenominator,validScaleRange} from '../domain';
import type {ScaleRange} from '../types';

const presets=[500,1000,2500,5000,10000,25000,50000,100000,200000,250000,500000,1000000,2000000,5000000];
type Props={range:ScaleRange;effective:ScaleRange;zoom:number;disabled?:boolean;onChange:(patch:ScaleRange)=>void};
type Bound='min_scale_denominator'|'max_scale_denominator';

export function ScaleVisibilityOptions({range,effective,zoom,disabled,onChange}:Props){
 const {t,language}=useTranslation();
 const localScale=(n:number)=>language==='ru'?formatScale(n):'1:'+n.toLocaleString('en',{maximumFractionDigits:3});
 const localRange=(r:ScaleRange)=>!validScaleRange(r)?t("Нет общего диапазона"):r.min_scale_denominator==null?(r.max_scale_denominator==null?t("На всех масштабах"):t("Не дальше {scale}",{scale:localScale(r.max_scale_denominator)})):r.max_scale_denominator==null?t("Дальше {scale}",{scale:localScale(r.min_scale_denominator)}):t("Дальше {near} · не дальше {far}",{near:localScale(r.min_scale_denominator),far:localScale(r.max_scale_denominator)});
 const current=tileScaleDenominator(zoom),valid=validScaleRange(range),effectiveValid=validScaleRange(effective);
 const fits=valid&&effectiveValid&&scaleIncludes(effective,current);
 function boundary(key:Bound){
  const near=key==='min_scale_denominator',value=range[key],caption=near?t("При приближении"):t("При отдалении");
  const set=(v:number|undefined)=>onChange({[key]:v});
  return <div className="scale-bound compact-scale-bound">
   <label className="field" title={near?t("Скрыть на указанном масштабе и ближе."):t("Скрыть дальше указанного масштаба. На самой границе слой ещё виден.")}>{caption}
   <div className="scale-input-row">
    <span className="scale-input"><span aria-hidden="true">1:</span><input type="number" step="any" min="0" placeholder={t("Без ограничения")} aria-label={(t("Граница")+" ")+caption.toLowerCase()} aria-invalid={!valid} value={value??''} disabled={disabled} onChange={e=>set(e.target.value===''?undefined:Number(e.target.value))}/></span>
    <button className="secondary scale-reset" type="button" aria-label={(t("Снять ограничение")+" ")+caption.toLowerCase()} title={t("Снять ограничение")} disabled={disabled||value==null} onClick={()=>set(undefined)}><RotateCcw size={15}/></button>
   </div></label>
   <select className="scale-presets" aria-label={(t("Готовый масштаб")+" ")+caption.toLowerCase()} value="" disabled={disabled} onChange={e=>{if(e.target.value==='none')set(undefined);else if(e.target.value)set(Number(e.target.value));}}>
    <option value="">{t("Выбрать готовый масштаб…")}</option><option value="none">{t("Без ограничения")}</option>
    {presets.map(n=><option key={n} value={n}>{localScale(n)}</option>)}
   </select>
  </div>;
 }
 return <section className="scale-visibility compact-scale-visibility" aria-label={t("Видимость по масштабу")}>
  <div className="scale-visibility-grid">{boundary('min_scale_denominator')}{boundary('max_scale_denominator')}</div>
  <div className="compact-scale-status" role="status"><small className="muted">{t("Текущий масштаб карты")}: {localScale(current)} · {fits?t("В диапазоне"):t("Вне диапазона")}</small><small className="scale-effective">{!valid?t("Проверьте границы масштаба"):localRange(effective)}</small></div>
  <button className="text-button" type="button" disabled={disabled||range.min_scale_denominator==null&&range.max_scale_denominator==null} onClick={()=>onChange({min_scale_denominator:undefined,max_scale_denominator:undefined})}>{t("Сбросить ограничения")}</button>
  {!valid&&<p className="small warning-text">{t("Введите положительные значения. Граница приближения должна быть ближе границы отдаления (например, 1:10 000 и 1:50 000).")}</p>}
 </section>;
}
