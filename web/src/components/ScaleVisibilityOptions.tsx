import {useTranslation} from '../i18n';
import {CheckCircle2,EyeOff,RotateCcw,ZoomIn,ZoomOut} from 'lucide-react';
import {formatScale,scaleIncludes,scaleRangeLabel,tileScaleDenominator,validScaleRange} from '../domain';
import type {ScaleRange} from '../types';

const presets=[500,1000,2500,5000,10000,25000,50000,100000,200000,250000,500000,1000000,2000000,5000000];
type Props={range:ScaleRange;effective:ScaleRange;zoom:number;onChange:(patch:ScaleRange)=>void};
type Bound='min_scale_denominator'|'max_scale_denominator';

export function ScaleVisibilityOptions({range,effective,zoom,onChange}:Props){
 const {t,language}=useTranslation();
 const localScale=(n:number)=>language==='ru'?formatScale(n):'1:'+n.toLocaleString('en',{maximumFractionDigits:3});
 const localRange=(r:ScaleRange)=>!validScaleRange(r)?t("Нет общего диапазона"):r.min_scale_denominator==null?(r.max_scale_denominator==null?t("На всех масштабах"):t("Не дальше {scale}",{scale:localScale(r.max_scale_denominator)})):r.max_scale_denominator==null?t("Дальше {scale}",{scale:localScale(r.min_scale_denominator)}):t("Дальше {near} · не дальше {far}",{near:localScale(r.min_scale_denominator),far:localScale(r.max_scale_denominator)});
 const current=tileScaleDenominator(zoom),valid=validScaleRange(range),effectiveValid=validScaleRange(effective);
 const fits=valid&&effectiveValid&&scaleIncludes(effective,current);
 function boundary(key:Bound){
  const near=key==='min_scale_denominator',value=range[key],caption=near?(t("При приближении")):(t("При отдалении")),Icon=near?ZoomIn:ZoomOut;
  const set=(v:number|undefined)=>onChange({[key]:v});
  return <fieldset className="scale-bound">
   <legend><Icon size={16}/>{caption}</legend>
   <p className="small muted">{near?(t("Скрыть на указанном масштабе и ближе.")):(t("Скрыть дальше указанного масштаба. На самой границе слой ещё виден."))}</p>
   <div className="scale-input-row">
    <label className="scale-input"><span aria-hidden="true">1:</span><input type="number" step="any" min="0" placeholder={t("Без ограничения")} aria-label={(t("Граница")+" ")+caption.toLowerCase()} aria-invalid={!valid} value={value??''} onChange={e=>set(e.target.value===''?undefined:Number(e.target.value))}/></label>
    <button className="secondary scale-reset" type="button" aria-label={(t("Снять ограничение")+" ")+caption.toLowerCase()} title={t("Снять ограничение")} disabled={value==null} onClick={()=>set(undefined)}><RotateCcw size={15}/></button>
   </div>
   <select className="scale-presets" aria-label={(t("Готовый масштаб")+" ")+caption.toLowerCase()} value="" onChange={e=>{if(e.target.value==='none')set(undefined);else if(e.target.value)set(Number(e.target.value));}}>
    <option value="">{t("Выбрать готовый масштаб…")}</option><option value="none">{t("Без ограничения")}</option>
    {presets.map(n=><option key={n} value={n}>{localScale(n)}</option>)}
   </select>
   <div className="scale-bound-hint">{value==null?(t("Без ограничения")):near?(t("{scale} и ближе — скрыто",{scale:localScale(value)})):(t("Дальше {scale} — скрыто",{scale:localScale(value)}))}</div>
  </fieldset>;
 }
 return <section className="scale-visibility" aria-label={t("Видимость по масштабу")}>
  <div className="scale-visibility-head"><div className="section-title">{t("Видимость по масштабу")}</div><button className="text-button" type="button" disabled={range.min_scale_denominator==null&&range.max_scale_denominator==null} onClick={()=>onChange({min_scale_denominator:undefined,max_scale_denominator:undefined})}>{t("Сбросить ограничения")}</button></div>
  <div className="scale-visibility-grid">{boundary('min_scale_denominator')}{boundary('max_scale_denominator')}</div>
  <div className={'scale-preview'+(fits?' fits':' outside')} role="status">
   <div><small>{t("Текущий масштаб карты")}</small><strong>{localScale(current)}</strong></div>
   <span className="scale-fit">{fits?<CheckCircle2 size={16}/>:<EyeOff size={16}/>} {fits?(t("В диапазоне")):(t("Вне диапазона"))}</span>
   <div className="scale-effective"><small>{t("Итоговый диапазон с учётом группы и источника")}</small><strong>{!valid?(t("Проверьте границы масштаба")):localRange(effective)}</strong></div>
  </div>
  {!valid&&<p className="small warning-text">{t("Введите положительные значения. Граница приближения должна быть ближе границы отдаления (например, 1:10 000 и 1:50 000).")}</p>}
  <p className="small muted scale-note">{t("Настройки действуют вместе с видимостью и уровнем карты z. При экспорте PNG масштаб определяется размером выбранной области и изображения, для тайлов — уровнем z.")}</p>
 </section>;
}
