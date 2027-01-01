import type {ToolHelpId} from '../../domain/ui/toolHelp';
import {useTranslation} from '../../i18n';
import {clamp,defaultPointDeclutter} from '../../domain';
import type {PointDeclutter,Style} from '../../domain/types';
function NumberRule({name,value,min,max,step,change,help}:{name:string;value:number;min:number;max:number;step:number;change:(n:number)=>void;help:ToolHelpId}){return <label className="field" data-tool-help={help}>{name}<input type="number" min={min} max={max} step={step} value={value} onChange={e=>{const s=e.target.value;if(s!==''&&Number.isFinite(Number(s)))change(clamp(Number(s),min,max));}}/></label>}
export function PointDeclutterOptions({style,onChange,point}:{style:Style;onChange:(s:Partial<Style>)=>void;point:boolean}){
 const {t,language}=useTranslation();
 const d=style.point_declutter;
 const update=(patch:Partial<PointDeclutter>)=>onChange({point_declutter:{...(d??defaultPointDeclutter),...patch}});
 return <div className="advanced-style"><label className="checkbox-row" data-tool-help="declutter"><input type="checkbox" checked={!!d} onChange={e=>onChange({point_declutter:e.target.checked?structuredClone(defaultPointDeclutter):null})}/>{" "+t("Приоритет и разнесение объектов")}</label>
 {d&&<>
 {point&&<label className="field" data-tool-help="label-priority">{t("Числовое поле важности (больше = выше приоритет)")}<input maxLength={128} placeholder="priority" value={d.priority_field??''} onChange={e=>update({priority_field:e.target.value||null})}/></label>}
 <NumberRule help="declutter-spacing" name={t("Расстояние между габаритами, px")} value={d.buffer_px} min={0} max={32} step={1} change={buffer_px=>update({buffer_px})}/>
 <div className="field-grid"><NumberRule help="zoom-range" name={t("Мин. z")} value={d.min_zoom} min={0} max={d.max_zoom} step={1} change={min_zoom=>update({min_zoom:Math.round(min_zoom)})}/><NumberRule help="zoom-range" name={t("Макс. z")} value={d.max_zoom} min={d.min_zoom} max={22} step={1} change={max_zoom=>update({max_zoom:Math.round(max_zoom)})}/></div>
 <p className="small muted">{point?(t("Значок и его подпись выбираются вместе, лишние точки скрываются.")+" "):''}{t("Расстояние между подписями в пикселях карты. Отдельные слои рассчитываются независимо.")}</p>
 </>}
 </div>;
}

