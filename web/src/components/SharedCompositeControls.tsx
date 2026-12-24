import type {Layer} from '../types';
import {possibleSharedOverlay,sharedLayerLimit,sharedSelection} from '../sharedComposite';
export function SharedCompositeControls({layers,enabled,onEnabled,buffer,onBuffer,priorities,onPriority,maxLayers}:{layers:Layer[];maxLayers?:number;enabled:boolean;onEnabled:(v:boolean)=>void;buffer:number;onBuffer:(v:number)=>void;priorities:Record<string,number>;onPriority:(id:string,v:number)=>void}){
 const selection=sharedSelection(layers,priorities,buffer,maxLayers),max=sharedLayerLimit(maxLayers),active=layers.filter(l=>l.visible&&l.opacity>0);
 return <details className="left-actions shared-overlap"><summary>Единый рендер карты</summary>
  <label className="checkbox-row"><input type="checkbox" checked={enabled} onChange={e=>onEnabled(e.target.checked)}/> Один серверный тайл для всех видимых слоёв</label>
  <p className="small muted">Единый PNG из 1–{max} видимых слоёв. Не более 16 слоёв со знаками или надписями на каждом тайле; превышение вызовет ошибку рендера. Больший приоритет побеждает, фон сохраняет порядок.</p>
  {enabled&&<><label className="field">Отступ между объектами, px<input type="number" min="0" max="32" step="1" value={buffer} onChange={e=>onBuffer(Number(e.target.value))}/></label>
    {active.slice(0,max).map((l,i)=>possibleSharedOverlay(l)?<label className="field" key={l.id}>{l.title}<input type="number" min="-1000" max="1000" step="1" aria-label={'Приоритет '+l.title} value={Object.prototype.hasOwnProperty.call(priorities,l.id)?priorities[l.id]:i} onChange={e=>onPriority(l.id,Number(e.target.value))}/></label>:null)}
    <p className={selection.config?'small muted':'small danger-text'} role="status">{selection.config?'Единый рендер активен.':selection.reason+' Пока показаны обычные слои.'}</p></>}
 </details>;
}
