import {defaultGeneralization,clamp} from '../domain';
import type {Generalization,Style} from '../types';
function NumberRule({name,value,min=0,max,step=.25,change}:{name:string;value:number;min?:number;max:number;step?:number;change:(n:number)=>void}){return <label className="field">{name}<input type="number" min={min} max={max} step={step} value={value} onChange={e=>{const s=e.target.value;if(s!==''&&Number.isFinite(Number(s)))change(clamp(Number(s),min,max));}}/></label>}
export function GeneralizationOptions({style,onChange,point,line,polygon}:{style:Style;onChange:(s:Partial<Style>)=>void;point:boolean;line:boolean;polygon:boolean}){
 const g=style.generalization;
 const update=(patch:Partial<Generalization>)=>onChange({generalization:{...(g??defaultGeneralization),...patch}});
 return <><p className="muted small">Упрощение линий и ограниченная агрегация мелких зданий; не топологическое объединение.</p>
 {style.generalize&&<><label className="checkbox-row"><input type="checkbox" checked={!!g} onChange={e=>onChange({generalization:e.target.checked?structuredClone(defaultGeneralization):null})}/> Настроить правила по масштабу</label>
 {g&&<>
 <NumberRule name="До масштаба z включительно" value={g.max_zoom} max={22} step={1} change={n=>update({max_zoom:Math.round(n)})}/>
 {line&&<div className="field-grid"><NumberRule name="Точность линии, px" value={g.line_tolerance_px} max={3} change={line_tolerance_px=>update({line_tolerance_px})}/><NumberRule name="Мин. диагональ, px" value={g.min_line_extent_px} max={16} change={min_line_extent_px=>update({min_line_extent_px})}/></div>}
 {point&&<><label className="checkbox-row"><input type="checkbox" checked={g.point_cell_px>0} onChange={e=>update({point_cell_px:e.target.checked?8:0})}/> Прореживать точки по сетке</label>{g.point_cell_px>0&&<NumberRule name="Ячейка, px" value={g.point_cell_px} min={2} max={32} step={1} change={point_cell_px=>update({point_cell_px})}/>}<p className="small muted">По одной существующей точке на ячейку; со включёнными подписями прореживание отключается.</p></>}
 {polygon&&<><NumberRule name="Мин. площадь габаритов, px²" value={g.min_polygon_bbox_px2} max={64} change={min_polygon_bbox_px2=>update({min_polygon_bbox_px2})}/><label className="checkbox-row"><input type="checkbox" checked={g.aggregate_buildings} disabled={!!style.building_aggregation} onChange={e=>update({aggregate_buildings:e.target.checked})}/> Группировать мелкие здания</label>{style.building_aggregation&&<p className="small muted">Простое группирование не действует при включённом общем контуре; сохранённое значение остаётся без изменений.</p>}<NumberRule name="Точность отдельных полигонов, px" value={g.polygon_tolerance_px} max={2} change={polygon_tolerance_px=>update({polygon_tolerance_px})}/><p className="small muted">Для смежных границ оставьте точность полигонов 0. Отверстия и сложные полигоны не упрощаются.</p></>}
 <p className="small muted">Ноль отключает порог. Правила меняют только изображение слоя, исходная геометрия сохраняется.</p></>}
 </>}
 </>;
}
