import {useTranslation} from "../../i18n";
import type {Layer,Renderer} from '../../domain/types';
import {normalizeBlendMode} from '../../domain/style/blendDomain';
import {download} from '../../domain';
import {possibleSharedOverlay,MAX_COMPOSITE_LAYERS,rasterMapStyle,sharedLayerLimit,sharedSelection} from '../../domain/render/sharedComposite';
import type {MapMode} from '../../domain/render/vectorPreviewDomain';
import {supportsMetatile,type MetaSpan,type MetaCapabilities,type WmsWorkerCapabilities} from '../../domain/render/metatileDomain';
export function SharedCompositeControls({layers,mode,onMode,zoom,buffer,onBuffer,priorities,onPriority,maxLayers,previewLimit,renderer,prefix,mvtEnabled,attribution,metaSpan=1,onMetaSpan,metaCaps=null,metaProblem='',wmsWorkers}:{attribution?:string;metaSpan?:MetaSpan;onMetaSpan?:(v:MetaSpan)=>void;metaCaps?:MetaCapabilities|null;metaProblem?:string;wmsWorkers?:WmsWorkerCapabilities['tile_workers'];layers:Layer[];mvtEnabled?:boolean;maxLayers?:number;previewLimit?:number;renderer:Renderer;prefix:string;mode:MapMode;onMode:(v:MapMode)=>void;zoom:number;buffer:number;onBuffer:(v:number)=>void;priorities:Record<string,number>;onPriority:(id:string,v:number)=>void}){
 const {t,language,setLanguage}=useTranslation();
 const selection=sharedSelection(layers,priorities,buffer,maxLayers,previewLimit),max=previewLimit?Math.min(previewLimit,MAX_COMPOSITE_LAYERS):sharedLayerLimit(maxLayers),active=layers.filter(l=>l.visible&&l.opacity>0);
 const draft=active.some(l=>l.override);
 const rasterJson=()=>JSON.stringify(rasterMapStyle(layers,renderer,prefix,location.origin,attribution),null,2);
 const saveJson=(raw:string,name:string)=>download(new Blob([raw],{type:'application/json'}),name);
 return <div className="left-actions shared-overlap">
  <label className="field">{t("Режим карты")}<select aria-label={t("Режим карты")} value={mode} onChange={e=>onMode(e.target.value as MapMode)}><option value="single">{t("Единый серверный PNG")}</option><option value="layers">{t("Многослойный PNG / JSON")}</option></select></label>
  {mode==='single'&&<>{onMetaSpan&&<><label className="field">{t("Размер группы тайлов")}<select aria-label={t("Размер группы тайлов")} value={metaSpan} onChange={e=>onMetaSpan(Number(e.target.value) as MetaSpan)}><option value={1}>{t("Обычный тайл · 256 px")}</option><option value={2} disabled={!supportsMetatile(metaCaps,2)}>{t("Метатайл 2×2 · 512 px (CPU)")}</option><option value={4} disabled={!supportsMetatile(metaCaps,4)}>{t("Метатайл 4×4 · 1024 px (CPU)")}</option></select></label>{metaSpan!==1&&<p className={metaProblem?'small danger-text':'small muted'} role="status">{metaProblem||t("Одна общая карта группы; масштаб не меняется. Строгий режим: при ошибке слоя группа не рисуется.")}</p>}</>}
  {wmsWorkers&&Number.isInteger(wmsWorkers.small)&&Number.isInteger(wmsWorkers.large)&&<small className="muted">{t("WMS: параллельно до {small} обычных / {large} больших тайлов",{small:wmsWorkers.small,large:wmsWorkers.large})}</small>}
  <details className="mode-details"><summary>{t("Приоритеты, расстояния и ограничения")}</summary><p className="small muted">{t("Единый PNG из 1–")}{max} {t("видимых слоёв. До 16 с символами или подписями на тайл; иначе ошибка. При коллизии выигрывает больший приоритет. Фон по порядку.")}</p><label className="field">{t("Отступ между объектами, px")}<input type="number" min="0" max="32" step="1" value={buffer} onChange={e=>onBuffer(Number(e.target.value))}/></label>
    {active.slice(0,max).map((l,i)=>possibleSharedOverlay(l)?<label className="field" key={l.id}>{l.title}<input type="number" min="-1000" max="1000" step="1" aria-label={t("Приоритет ")+l.title} value={Object.prototype.hasOwnProperty.call(priorities,l.id)?priorities[l.id]:i} onChange={e=>onPriority(l.id,Number(e.target.value))}/></label>:null)}
    </details><p className={selection.config&&!metaProblem?'small muted':'small danger-text'} role="status">{metaProblem?t("Раздельные запросы не выполняются."):selection.config?t("Единый рендер активен."):selection.reason+t(" Раздельные запросы не выполняются.")}</p></>}
  {mode!=='single'&&<>
   <p className="small muted">{t("Раздельные PNG-слои ·")} PNG</p>
   {mode==='layers'&&active.some(l=>normalizeBlendMode(l.blend_mode)!=="normal")&&<p role="status" className="small muted">{t("Смешивание с нижними слоями доступно только в едином серверном PNG. Раздельная карта и экспорт JSON не воспроизводят эти режимы.")}</p>}
   <details className="mode-details"><summary>{t("О режиме")}</summary><p className="small muted">{t("Отдельные XYZ-слои, временный анализ рельефа и JSON.")}</p></details>
   {mode==='layers'&&<button className="secondary wide" disabled={!active.length||draft} onClick={()=>saveJson(rasterJson(),'maplibre-raster-style.json')}>{t("Скачать JSON-стиль MapLibre")}</button>}

   {draft&&mode==='layers'&&<p className="small muted">{t("Сначала сохраните стили.")}</p>}
  </>}

 </div>;
}
