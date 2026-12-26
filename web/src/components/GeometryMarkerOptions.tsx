import {Plus,Trash2,ChevronUp,ChevronDown} from 'lucide-react';
import {useTranslation} from '../i18n';
import type {GeometryMarkers,Style,SymbolComponent} from '../types';
import {Ink,Size,ShapeSelect,StackPreview} from './SymbolizationOptions';
import {hex} from '../domain';
const component=():SymbolComponent=>({shape:'diamond',radius:4,color:[.12,.13,.14,1],offset:[0,0],angle:0});
function initial():GeometryMarkers{return {placement:'interval',orientation:'tangent',spacing_px:32,phase_px:0,min_zoom:12,max_zoom:22,components:[{...component(),radius:6,color:[1,1,1,1]},component()]};}
export function GeometryMarkerOptions({style,polygon,onChange}:{style:Style;polygon:boolean;onChange:(markers:GeometryMarkers|null)=>void}){
 const {t}=useTranslation(),m=style.line_options?.markers;
 const blocked=!!(style.road_attributes||style.spatial_mask||style.building_aggregation||style.generalization?.aggregate_buildings);
 const patch=(p:Partial<GeometryMarkers>)=>{if(m)onChange({...m,...p});};
 const update=(i:number,p:Partial<SymbolComponent>)=>patch({components:m!.components.map((c,j)=>i===j?{...c,...p}:c)});
 const move=(i:number,delta:number)=>{const a=[...m!.components];[a[i],a[i+delta]]=[a[i+delta],a[i]];patch({components:a});};
 return <details className="inspector-section geometry-marker-options" open={!!m||undefined}><summary>{t("Символы на геометрии")}{m&&<span className="tag">{m.components.length}/8</span>}</summary>
  <label className="checkbox-row"><input type="checkbox" checked={!!m} disabled={blocked&&!m} onChange={e=>onChange(e.target.checked?initial():null)}/>{t("Размещать символы")}</label>
  {blocked&&<small className="muted">{t("Недоступно с маской, группировкой или атрибутами дорог.")}</small>}
  {m&&<>
   <div className="field-grid"><label className="field">{t("Размещение знаков")}<select value={m.placement} onChange={e=>{const placement=e.target.value as GeometryMarkers['placement'];patch({placement,...(placement==='interior'?{orientation:'screen'}:{})});}}>
    <option value="interval">{t("Через интервал")}</option><option value="start">{t("Начало линии")}</option><option value="end">{t("Конец линии")}</option><option value="vertices">{t("Вершины")}</option>{(polygon||m.placement==='interior')&&<option value="interior">{t("Внутри полигона")}</option>}</select></label>
    <label className="field">{t("Ориентация знаков")}<select value={m.orientation} disabled={m.placement==='interior'} onChange={e=>patch({orientation:e.target.value as GeometryMarkers['orientation']})}><option value="screen">{t("По экрану")}</option><option value="tangent">{t("Вдоль касательной")}</option><option value="perpendicular">{t("Поперёк линии")}</option></select></label></div>
   {m.placement==='interval'&&<div className="field-grid"><Size label={t("Интервал знаков, px")} value={m.spacing_px} min={8} max={512} step={1} onChange={spacing_px=>patch({spacing_px})}/><Size label={t("Фаза знаков, px")} value={m.phase_px} min={-2048} max={2048} step={1} onChange={phase_px=>patch({phase_px})}/></div>}
   <div className="field-grid"><Size label={t("Минимальный зум знаков")} value={m.min_zoom} min={0} max={m.max_zoom} step={1} onChange={z=>patch({min_zoom:Math.round(z)})}/><Size label={t("Максимальный зум знаков")} value={m.max_zoom} min={m.min_zoom} max={22} step={1} onChange={z=>patch({max_zoom:Math.round(z)})}/></div>
   <StackPreview components={m.components} anchor="center"/>
   {style.symbol?.components?.length&&<button type="button" className="secondary wide" onClick={()=>patch({components:style.symbol!.components!.map(c=>({...c,color:[...c.color],offset:[...c.offset]}))})}>{t("Использовать текущий составной знак")}</button>}
   {m.components.map((c,i)=><details key={i} className="inspector-section" open={m.components.length===1||undefined}><summary><span style={{color:hex(c.color)}}>●</span> {t("Компонент {n}",{n:i+1})}</summary>
    <div className="field-action"><button type="button" className="secondary" disabled={i===0} aria-label={t("Выше")} onClick={()=>move(i,-1)}><ChevronUp size={15}/></button><button type="button" className="secondary" disabled={i+1===m.components.length} aria-label={t("Ниже")} onClick={()=>move(i,1)}><ChevronDown size={15}/></button><button type="button" className="secondary" disabled={m.components.length===1} aria-label={t("Удалить компонент")} onClick={()=>patch({components:m.components.filter((_,j)=>j!==i)})}><Trash2 size={15}/></button></div>
    <ShapeSelect label={t("Форма")} value={c.shape} onChange={shape=>update(i,{shape})}/><Ink label={t("Маркер")} value={c.color} onChange={color=>update(i,{color})}/>
    <div className="field-grid"><Size label={t("Радиус, px")} value={c.radius} min={1} max={32} onChange={radius=>update(i,{radius})}/><Size label={t("Поворот, °")} value={c.angle} min={0} max={360} step={5} onChange={angle=>update(i,{angle})}/><Size label={t("Смещение X, px")} value={c.offset[0]} min={-32} max={32} onChange={x=>update(i,{offset:[x,c.offset[1]]})}/><Size label={t("Смещение Y, px")} value={c.offset[1]} min={-32} max={32} onChange={y=>update(i,{offset:[c.offset[0],y]})}/></div>
   </details>)}
   <button type="button" className="secondary wide" disabled={m.components.length>=8} onClick={()=>patch({components:[...m.components,component()]})}><Plus size={16}/> {t("Добавить компонент")}</button>
  </>}
 </details>;
}
