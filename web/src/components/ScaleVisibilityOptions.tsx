import {CheckCircle2,EyeOff,RotateCcw,ZoomIn,ZoomOut} from 'lucide-react';
import {formatScale,scaleIncludes,scaleRangeLabel,tileScaleDenominator,validScaleRange} from '../domain';
import type {ScaleRange} from '../types';

const presets=[500,1000,2500,5000,10000,25000,50000,100000,200000,250000,500000,1000000,2000000,5000000];
type Props={range:ScaleRange;effective:ScaleRange;zoom:number;onChange:(patch:ScaleRange)=>void};
type Bound='min_scale_denominator'|'max_scale_denominator';

export function ScaleVisibilityOptions({range,effective,zoom,onChange}:Props){
 const current=tileScaleDenominator(zoom),valid=validScaleRange(range),effectiveValid=validScaleRange(effective);
 const fits=valid&&effectiveValid&&scaleIncludes(effective,current);
 function boundary(key:Bound){
  const near=key==='min_scale_denominator',value=range[key],caption=near?'При приближении':'При отдалении',Icon=near?ZoomIn:ZoomOut;
  const set=(v:number|undefined)=>onChange({[key]:v});
  return <fieldset className="scale-bound">
   <legend><Icon size={16}/>{caption}</legend>
   <p className="small muted">{near?'Скрыть на указанном масштабе и ближе.':'Скрыть дальше указанного масштаба. На самой границе слой ещё виден.'}</p>
   <div className="scale-input-row">
    <label className="scale-input"><span aria-hidden="true">1:</span><input type="number" step="any" min="0" placeholder="Без ограничения" aria-label={'Граница '+caption.toLowerCase()} aria-invalid={!valid} value={value??''} onChange={e=>set(e.target.value===''?undefined:Number(e.target.value))}/></label>
    <button className="secondary scale-reset" type="button" aria-label={'Снять ограничение '+caption.toLowerCase()} title="Снять ограничение" disabled={value==null} onClick={()=>set(undefined)}><RotateCcw size={15}/></button>
   </div>
   <select className="scale-presets" aria-label={'Готовый масштаб '+caption.toLowerCase()} value="" onChange={e=>{if(e.target.value==='none')set(undefined);else if(e.target.value)set(Number(e.target.value));}}>
    <option value="">Выбрать готовый масштаб…</option><option value="none">Без ограничения</option>
    {presets.map(n=><option key={n} value={n}>{formatScale(n)}</option>)}
   </select>
   <div className="scale-bound-hint">{value==null?'Без ограничения':near?`${formatScale(value)} и ближе — скрыто`:`Дальше ${formatScale(value)} — скрыто`}</div>
  </fieldset>;
 }
 return <section className="scale-visibility" aria-label="Видимость по масштабу">
  <div className="scale-visibility-head"><div className="section-title">Видимость по масштабу</div><button className="text-button" type="button" disabled={range.min_scale_denominator==null&&range.max_scale_denominator==null} onClick={()=>onChange({min_scale_denominator:undefined,max_scale_denominator:undefined})}>Сбросить ограничения</button></div>
  <div className="scale-visibility-grid">{boundary('min_scale_denominator')}{boundary('max_scale_denominator')}</div>
  <div className={'scale-preview'+(fits?' fits':' outside')} role="status">
   <div><small>Текущий масштаб карты</small><strong>{formatScale(current)}</strong></div>
   <span className="scale-fit">{fits?<CheckCircle2 size={16}/>:<EyeOff size={16}/>} {fits?'В диапазоне':'Вне диапазона'}</span>
   <div className="scale-effective"><small>Итоговый диапазон с учётом группы и источника</small><strong>{!valid?'Проверьте границы масштаба':scaleRangeLabel(effective)}</strong></div>
  </div>
  {!valid&&<p className="small warning-text">Введите положительные значения. Граница приближения должна быть ближе границы отдаления (например, 1:10 000 и 1:50 000).</p>}
  <p className="small muted scale-note">Настройки действуют вместе с видимостью и уровнем карты z. При экспорте PNG масштаб определяется размером выбранной области и изображения, для тайлов — уровнем z.</p>
 </section>;
}
