import type {Layer,Renderer} from '../types';
import {download} from '../domain';
import {possibleSharedOverlay,MAX_COMPOSITE_LAYERS,rasterMapStyle,sharedLayerLimit,sharedSelection} from '../sharedComposite';
export function SharedCompositeControls({layers,enabled,onEnabled,buffer,onBuffer,priorities,onPriority,maxLayers,previewLimit,renderer,prefix}:{layers:Layer[];maxLayers?:number;previewLimit?:number;renderer:Renderer;prefix:string;enabled:boolean;onEnabled:(v:boolean)=>void;buffer:number;onBuffer:(v:number)=>void;priorities:Record<string,number>;onPriority:(id:string,v:number)=>void}){
 const selection=sharedSelection(layers,priorities,buffer,maxLayers,previewLimit),max=previewLimit?Math.min(previewLimit,MAX_COMPOSITE_LAYERS):sharedLayerLimit(maxLayers),active=layers.filter(l=>l.visible&&l.opacity>0);
 return <div className="left-actions shared-overlap">
  <label className="field">Режим карты<select aria-label="Режим карты" value={enabled?'single':'layers'} onChange={e=>onEnabled(e.target.value==='single')}><option value="single">Единый серверный PNG</option><option value="layers">Многослойная карта / JSON</option></select></label>
  <p className="small muted">Единый PNG из 1–{max} видимых слоёв, включая снимки, растры и рельеф. Не более 16 слоёв со знаками или надписями на каждом тайле; превышение вызовет ошибку рендера. Больший приоритет побеждает, фон сохраняет порядок.</p>
  {enabled&&<><details><summary>Приоритеты и расстояния</summary><label className="field">Отступ между объектами, px<input type="number" min="0" max="32" step="1" value={buffer} onChange={e=>onBuffer(Number(e.target.value))}/></label>
    {active.slice(0,max).map((l,i)=>possibleSharedOverlay(l)?<label className="field" key={l.id}>{l.title}<input type="number" min="-1000" max="1000" step="1" aria-label={'Приоритет '+l.title} value={Object.prototype.hasOwnProperty.call(priorities,l.id)?priorities[l.id]:i} onChange={e=>onPriority(l.id,Number(e.target.value))}/></label>:null)}
    </details><p className={selection.config?'small muted':'small danger-text'} role="status">{selection.config?'Единый рендер активен.':selection.reason+' Раздельные запросы не выполняются.'}</p></>}
  {!enabled&&<><p className="small muted">Отдельные XYZ-слои, временный анализ рельефа и JSON для MapLibre GL. Векторные данные здесь отрисованы сервером в PNG; выдача MVT не реализована.</p><button className="secondary wide" disabled={!active.length||active.some(l=>l.override)} onClick={()=>download(new Blob([JSON.stringify(rasterMapStyle(layers,renderer,prefix),null,2)],{type:'application/json'}),'maplibre-raster-style.json')}>Скачать JSON-стиль MapLibre</button>{active.some(l=>l.override)&&<p className="small muted">Сначала сохраните стили.</p>}</>}
 </div>;
}
