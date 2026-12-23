import {clamp,defaultBuildingAggregation,nominalScale} from '../domain';
import type {BuildingAggregation,Style} from '../types';
function Num({name,value,min,max,step,change}:{name:string;value:number;min:number;max:number;step:number;change:(n:number)=>void}){return <label className="field">{name}<input type="number" min={min} max={max} step={step} value={value} onChange={e=>{const s=e.target.value;if(s!==''&&Number.isFinite(Number(s)))change(clamp(Number(s),min,max));}}/></label>}
export function BuildingAggregationOptions({style,onChange}:{style:Style;onChange:(s:Partial<Style>)=>void}){
 const a=style.building_aggregation;
 const update=(patch:Partial<BuildingAggregation>)=>onChange({building_aggregation:{...(a??defaultBuildingAggregation),...patch}});
 return <div className="advanced-style"><label className="checkbox-row"><input type="checkbox" checked={!!a} onChange={e=>onChange({building_aggregation:e.target.checked?structuredClone(defaultBuildingAggregation):null})}/> Общий контур застройки (аппроксимация)</label>
 {a&&<>
 {!style.generalize&&<p className="muted small">Включите генерализацию слоя.</p>}
 <div className="field-grid"><Num name="Мин. z" value={a.min_zoom} min={0} max={a.max_zoom} step={1} change={min_zoom=>update({min_zoom:Math.round(min_zoom)})}/><Num name="Макс. z" value={a.max_zoom} min={a.min_zoom} max={22} step={1} change={max_zoom=>update({max_zoom:Math.round(max_zoom)})}/></div>
 <div className="field-grid"><label className="field">Ячейка контура, px<select value={a.cell_px} onChange={e=>update({cell_px:Number(e.target.value)})}><option value={.5}>0,5</option><option value={1}>1</option><option value={2}>2</option></select></label><Num name="Закрыть промежутки, px" value={a.gap_px} min={0} max={4} step={.5} change={gap_px=>update({gap_px})}/></div>
 <div className="field-grid"><Num name="Макс. габарит здания, px" value={a.max_footprint_px} min={2} max={16} step={1} change={max_footprint_px=>update({max_footprint_px})}/><Num name="Барьер дороги, px" value={a.barrier_width_px} min={0} max={8} step={.5} change={barrier_width_px=>update({barrier_width_px})}/></div>
 <label className="checkbox-row"><input type="checkbox" checked={a.min_scale_denominator!=null} onChange={e=>update({min_scale_denominator:e.target.checked?100000:null})}/> Дополнительный порог масштаба 1:N</label>
 {a.min_scale_denominator!=null&&<><Num name="Минимальный знаменатель N" value={a.min_scale_denominator} min={100} max={500000000} step={1000} change={min_scale_denominator=>update({min_scale_denominator})}/><Num name="Опорная широта, °" value={a.reference_latitude} min={-85} max={85} step={.1} change={reference_latitude=>update({reference_latitude})}/><p className="small muted">На z{a.max_zoom}: 1:{Math.round(nominalScale(a.max_zoom,a.reference_latitude)).toLocaleString('ru')}, условный пиксель OGC 0,28 мм.</p></>}
 <p className="small muted">Контур объединяет близкие мелкие здания по ячейкам, не заменяя их прямоугольником. Дороги и вода могут ограничивать заполнение только если присутствуют в том же исходном слое; отдельные слои не учитываются. Отверстия и одиночные здания сохраняются. Узор, штрих и составная обводка отключают агрегацию.</p>
 </>}
 </div>;
}
