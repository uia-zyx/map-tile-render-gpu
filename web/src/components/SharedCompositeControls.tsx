import type {Layer} from '../types';
import {sharedSelection} from '../sharedComposite';
export function SharedCompositeControls({layers,enabled,onEnabled,buffer,onBuffer,priorities,onPriority}:{layers:Layer[];enabled:boolean;onEnabled:(v:boolean)=>void;buffer:number;onBuffer:(v:number)=>void;priorities:Record<string,number>;onPriority:(id:string,v:number)=>void}){
 const selection=sharedSelection(layers,priorities,buffer),active=layers.filter(l=>l.visible&&l.opacity>0);
 return <details className="left-actions shared-overlap"><summary>Общая раскладка</summary>
  <label className="checkbox-row"><input type="checkbox" checked={enabled} onChange={e=>onEnabled(e.target.checked)}/> Согласовать подписи и точки между слоями</label>
  <p className="small muted">Единый PNG из 1–8 видимых слоёв. Серверные стиль и прозрачность; больший приоритет побеждает. Это не меняет обычные тайлы слоёв.</p>
  {enabled&&<><label className="field">Отступ между объектами, px<input type="number" min="0" max="32" step="1" value={buffer} onChange={e=>onBuffer(Number(e.target.value))}/></label>
    {active.slice(0,8).map((l,i)=><label className="field" key={l.id}>{l.title}<input type="number" min="-1000" max="1000" step="1" aria-label={'Приоритет '+l.title} value={Object.prototype.hasOwnProperty.call(priorities,l.id)?priorities[l.id]:i} onChange={e=>onPriority(l.id,Number(e.target.value))}/></label>)}
    <p className={selection.config?'small muted':'small danger-text'} role="status">{selection.config?'Общая раскладка активна.':selection.reason+' Пока показаны обычные слои.'}</p></>}
 </details>;
}
