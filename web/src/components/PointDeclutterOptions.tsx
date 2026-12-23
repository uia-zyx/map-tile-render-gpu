import {clamp,defaultPointDeclutter} from '../domain';
import type {PointDeclutter,Style} from '../types';
function NumberRule({name,value,min,max,step,change}:{name:string;value:number;min:number;max:number;step:number;change:(n:number)=>void}){return <label className="field">{name}<input type="number" min={min} max={max} step={step} value={value} onChange={e=>{const s=e.target.value;if(s!==''&&Number.isFinite(Number(s)))change(clamp(Number(s),min,max));}}/></label>}
export function PointDeclutterOptions({style,onChange,point}:{style:Style;onChange:(s:Partial<Style>)=>void;point:boolean}){
 const d=style.point_declutter;
 const update=(patch:Partial<PointDeclutter>)=>onChange({point_declutter:{...(d??defaultPointDeclutter),...patch}});
 return <div className="advanced-style"><label className="checkbox-row"><input type="checkbox" checked={!!d} onChange={e=>onChange({point_declutter:e.target.checked?structuredClone(defaultPointDeclutter):null})}/> Приоритет и разнесение объектов</label>
 {d&&<>
 {point&&<label className="field">Числовое поле важности (больше = выше приоритет)<input maxLength={128} placeholder="priority" value={d.priority_field??''} onChange={e=>update({priority_field:e.target.value||null})}/></label>}
 <NumberRule name="Расстояние между габаритами, px" value={d.buffer_px} min={0} max={32} step={1} change={buffer_px=>update({buffer_px})}/>
 <div className="field-grid"><NumberRule name="Мин. z" value={d.min_zoom} min={0} max={d.max_zoom} step={1} change={min_zoom=>update({min_zoom:Math.round(min_zoom)})}/><NumberRule name="Макс. z" value={d.max_zoom} min={d.min_zoom} max={22} step={1} change={max_zoom=>update({max_zoom:Math.round(max_zoom)})}/></div>
 <p className="small muted">{point?'Значок и его подпись выбираются вместе, лишние точки скрываются. ':''}Расстояние применяется между надписями. Отдельно запрошенные слои выбираются независимо. Размеры значков и шрифта уже заданы в пикселях карты.</p>
 </>}
 </div>;
}
