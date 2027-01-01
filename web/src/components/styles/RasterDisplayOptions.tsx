import {useTranslation} from '../../i18n';
import type {RasterDisplaySettings} from '../../domain/types';
import {validRasterDisplay} from '../../domain/style/rasterDisplayDomain';
type Props={value:RasterDisplaySettings;onChange:(value:RasterDisplaySettings)=>void;onReset?:()=>void;disabled?:boolean;nativeRgb?:boolean};
export function RasterDisplayOptions({value:s,onChange,disabled=false,onReset,nativeRgb=false}:Props){
 const {t}=useTranslation();
 const number=(field:'black'|'white'|'gamma',text:string,min:number,max:number,step:number|string)=> <label className="field" data-tool-help="raster-contrast">{t(text)}<input type="number" aria-label={t(text)} min={min} max={max} step={step} disabled={disabled} value={Number.isFinite(s[field])?s[field]:''} onChange={e=>onChange({...s,[field]:e.target.valueAsNumber})}/></label>;
 const source=s.bands!==undefined;
 return <details className="inspector-section" open><summary data-tool-help="raster-style">{t("Оформление растра")}</summary>
  <label className="field" data-tool-help="raster-bands">{t("Каналы изображения")}<select aria-label={t("Каналы изображения")} value={source?'bands':'auto'} disabled={disabled} onChange={e=>{const next={...s,black:0,white:255};if(e.target.value==='bands')next.bands=[1,2,3];else delete next.bands;onChange(next);}}><option value="auto">{t("Автоматическое RGB")}</option><option value="bands">{t("Выбрать каналы источника")}</option></select></label>
  {s.bands&&<><div className="field-grid">{(['R','G','B'] as const).map((c,i)=><label className="field" data-tool-help="raster-bands" key={c}>{c}<input aria-label={t("Канал {channel}",{channel:c})} type="number" min="1" max={nativeRgb?3:64} step="1" disabled={disabled} value={Number.isFinite(s.bands?.[i])?s.bands?.[i]:''} onChange={e=>{const bands=[...s.bands!] as [number,number,number];bands[i]=e.target.valueAsNumber;onChange({...s,bands});}}/></label>)}</div><p className="small muted">{t("Номера каналов с 1; альфа и палитровые каналы недоступны.")}</p></>}
  <div className="field-grid">{number('black',source&&!nativeRgb?'Чёрный (значение канала)':'Чёрный (0–255)',source&&!nativeRgb?-1e12:0,source&&!nativeRgb?1e12:255,source&&!nativeRgb?'any':1)}{number('white',source&&!nativeRgb?'Белый (значение канала)':'Белый (0–255)',source&&!nativeRgb?-1e12:0,source&&!nativeRgb?1e12:255,source&&!nativeRgb?'any':1)}</div>
  {number('gamma','Гамма изображения',.1,10,.1)}
  <label className="checkbox-row" data-tool-help="raster-transparent"><input type="checkbox" checked={!!s.transparent_rgb} disabled={disabled} onChange={e=>{const next={...s};if(e.target.checked)next.transparent_rgb=[0,0,0];else delete next.transparent_rgb;onChange(next);}}/>{t("Прозрачный цвет")}</label>
  {s.transparent_rgb&&<label className="field" data-tool-help="raster-transparent">{t("Цвет прозрачности после коррекции")}<input type="color" aria-label={t("Цвет прозрачности после коррекции")} disabled={disabled} value={'#'+s.transparent_rgb.map(v=>v.toString(16).padStart(2,'0')).join('')} onChange={e=>{const hex=e.target.value;onChange({...s,transparent_rgb:[parseInt(hex.slice(1,3),16),parseInt(hex.slice(3,5),16),parseInt(hex.slice(5,7),16)]});}}/></label>}
  <p className="small muted">{t("NoData источника сохраняется; прозрачный цвет сравнивается точно.")}</p>
  {onReset&&<button type="button" className="secondary wide" disabled={disabled} onClick={onReset}>{t("Восстановить оформление источника")}</button>}
  {(!validRasterDisplay(s)||(nativeRgb&&(s.black<0||s.white>255||s.bands?.some(n=>n>3))))&&<p className="small warning-text" role="alert">{t("Недопустимые параметры изображения.")}</p>}
 </details>;
}

