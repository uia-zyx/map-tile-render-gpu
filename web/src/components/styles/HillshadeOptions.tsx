import {useTranslation} from '../../i18n';
import type {HillshadeMode,HillshadeSettings} from '../../domain/types';
import {changeHillshadeMode,validHillshadeSettings} from '../../domain/style/hillshadeDomain';
type Props={value:HillshadeSettings;onChange:(value:HillshadeSettings)=>void;disabled?:boolean;derived?:boolean};
export function HillshadeOptions({value:s,onChange,disabled=false,derived=false}:Props){
 const {t,language}=useTranslation();
 const number=(field:'azimuth'|'altitude'|'z_factor'|'scale',label:string,fallback:number,min:number,max:number,step:number)=> <label className="field">{label}<input aria-label={label} type="number" min={min} max={max} step={step} disabled={disabled} value={Number.isFinite(s[field]??fallback)?s[field]??fallback:''} onChange={e=>onChange({...s,[field]:e.target.valueAsNumber})}/></label>;
 return <div className="inspector-section">
  <div className="section-title">{t("Освещение рельефа")}</div>
  <label className="field">{t("Режим отмывки")}<select aria-label={t("Режим отмывки")} value={s.mode} disabled={disabled} onChange={e=>onChange(changeHillshadeMode(s,e.target.value as HillshadeMode))}><option value="regular">{t("Направленный свет")}</option><option value="combined">{t("Свет и уклон (Combined)")}</option><option value="multidirectional">{t("Многонаправленный свет")}</option><option value="igor">{t("Мягкая отмывка (Igor)")}</option></select></label>
  {!derived&&<label className="field">{t("Представление отмывки")}<select aria-label={t("Представление отмывки")} value={s.blend??'grayscale'} disabled={disabled} onChange={e=>{const next={...s};if(e.target.value==='overlay')next.blend='overlay';else delete next.blend;onChange(next);}}><option value="grayscale">{t("Серая растровая карта")}</option><option value="overlay">{t("Прозрачные свет и тень")}</option></select></label>}
  <label className="field">{t("Метод градиента")}<select value={s.algorithm} disabled={disabled} onChange={e=>onChange({...s,algorithm:e.target.value as HillshadeSettings['algorithm']})}><option value="horn">Horn</option><option value="zevenbergen_thorne">Zevenbergen–Thorne</option></select></label>
  {s.mode==='multidirectional'?<p className="small muted">{t("Четыре фиксированных азимута: 225°, 270°, 315° и 360°.")}</p>:number('azimuth',(t("Азимут света, °")),315,0,360,1)}
  {s.mode==='igor'?<p className="small muted">{t("Igor не использует высоту солнца.")}</p>:number('altitude',(t("Высота солнца, °")),45,0,90,1)}
  {number('z_factor',(t("Усиление высот")),1,.01,100,.1)}
  <label className="field">{t("Масштаб единиц")}<select value={s.scale===undefined?'default':'manual'} disabled={disabled} onChange={e=>{const next={...s};if(e.target.value==='default')delete next.scale;else next.scale=1;onChange(next);}}><option value="default">{t("По умолчанию GDAL")}</option><option value="manual">{t("Явное отношение единиц")}</option></select></label>
  {s.scale!==undefined&&number('scale',(t("Отношение вертикальных и горизонтальных единиц")),1,.01,1000,.01)}
  <p className="small muted">{derived?(t("Горизонтальные единицы — метры зарегистрированной UTM.")):(t("Горизонтальные единицы — метры Web Mercator (EPSG:3857). Это не автоматическая поправка на широту."))}{" "+t("Для высот и координат в метрах используйте 1.")}</p>
  <label className="field"><span><input type="checkbox" checked={s.compute_edges} disabled={disabled} onChange={e=>onChange({...s,compute_edges:e.target.checked})}/>{" "+t("Интерполировать края и соседей NoData")}</span></label>
  {!validHillshadeSettings(s)&&<p className="small warning-text" role="alert">{t("Проверьте диапазоны параметров отмывки.")}</p>}
 </div>;
}
