import {useTranslation} from '../../i18n';
import {defaultGeneralization,clamp} from '../../domain';
import type {Generalization,Style} from '../../domain/types';
function NumberRule({name,value,min=0,max,step=.25,change}:{name:string;value:number;min?:number;max:number;step?:number;change:(n:number)=>void}){return <label className="field">{name}<input type="number" min={min} max={max} step={step} value={value} onChange={e=>{const s=e.target.value;if(s!==''&&Number.isFinite(Number(s)))change(clamp(Number(s),min,max));}}/></label>}
export function GeneralizationOptions({style,onChange,point,line,polygon,expressionActive=false}:{style:Style;onChange:(s:Partial<Style>)=>void;point:boolean;line:boolean;polygon:boolean;expressionActive?:boolean}){
 const {t,language}=useTranslation();
 const g=style.generalization;
 const update=(patch:Partial<Generalization>)=>onChange({generalization:{...(g??defaultGeneralization),...patch}});
 return <>
 {style.generalize&&<><label className="checkbox-row"><input type="checkbox" checked={!!g} onChange={e=>onChange({generalization:e.target.checked?{...structuredClone(defaultGeneralization),aggregate_buildings:expressionActive?false:defaultGeneralization.aggregate_buildings}:null})}/>{" "+t("Настроить правила по масштабу")}</label>
 {g&&<>
 <NumberRule name={t("До уровня приближения (z)")} value={g.max_zoom} max={22} step={1} change={n=>update({max_zoom:Math.round(n)})}/>
 {line&&<div className="field-grid"><NumberRule name={t("Точность линии, px")} value={g.line_tolerance_px} max={3} change={line_tolerance_px=>update({line_tolerance_px})}/><NumberRule name={t("Мин. размер линии, px")} value={g.min_line_extent_px} max={16} change={min_line_extent_px=>update({min_line_extent_px})}/></div>}
 {point&&<><label className="checkbox-row"><input type="checkbox" checked={g.point_cell_px>0} onChange={e=>update({point_cell_px:e.target.checked?8:0})}/>{" "+t("Прореживать точки по сетке")}</label>{g.point_cell_px>0&&<NumberRule name={t("Ячейка, px")} value={g.point_cell_px} min={2} max={32} step={1} change={point_cell_px=>update({point_cell_px})}/>}<p className="small muted">{t("По одной существующей точке на ячейку; со включёнными подписями прореживание отключается.")}</p></>}
 {polygon&&<><NumberRule name={t("Мин. размер полигона, px²")} value={g.min_polygon_bbox_px2} max={64} change={min_polygon_bbox_px2=>update({min_polygon_bbox_px2})}/><label className="checkbox-row"><input type="checkbox" checked={g.aggregate_buildings} disabled={!!style.building_aggregation||expressionActive} onChange={e=>update({aggregate_buildings:e.target.checked})}/>{" "+t("Группировка мелких полигонов")}</label><small className="muted">{t("Только объекты с признаком здания.")}</small>{style.building_aggregation&&<p className="small muted">{t("Недоступно при включённом контуре.")}</p>}<NumberRule name={t("Точность отдельных полигонов, px")} value={g.polygon_tolerance_px} max={2} change={polygon_tolerance_px=>update({polygon_tolerance_px})}/><p className="small muted">{t("0 — сохранить смежные границы.")}</p></>}
 <p className="small muted">{t("Ноль отключает порог.")}</p></>}
 </>}
 </>;
}
