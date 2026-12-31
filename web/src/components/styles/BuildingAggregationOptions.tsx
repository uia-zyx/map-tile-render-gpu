import {useTranslation} from '../../i18n';
import {clamp,defaultBuildingAggregation,nominalScale,buildingAggregationState,buildingClosingGap} from '../../domain';
import type {BuildingAggregation,Style,Layer} from '../../domain/types';
function Num({name,value,min,max,step,change}:{name:string;value:number;min:number;max:number;step:number;change:(n:number)=>void}){return <label className="field">{name}<input type="number" min={min} max={max} step={step} value={value} onChange={e=>{const s=e.target.value;if(s!==''&&Number.isFinite(Number(s)))change(clamp(Number(s),min,max));}}/></label>}
export function BuildingAggregationOptions({style,onChange,zoom,layer}:{style:Style;onChange:(s:Partial<Style>)=>void;zoom:number;layer:Layer}){
 const {t,language}=useTranslation();
 const a=style.building_aggregation;
 const state=buildingAggregationState(style,zoom,layer);
 const reasons={none:(t("нет отдельного контура")),hidden:(t("слой скрыт или прозрачен")),'layer-zoom':(t("вне диапазона видимости слоя")),'generalize-off':(t("генерализация выключена")),'transparent-fill':(t("заливка прозрачна")),'complex-style':(t("узор, штрих или составная обводка")),'rule-zoom':(t("вне диапазона контура")),denominator:(t("не достигнут порог 1:N")),eligible:t("включён на z{zoom}",{zoom})};
 const update=(patch:Partial<BuildingAggregation>)=>onChange({building_aggregation:{...(a??defaultBuildingAggregation),...patch}});
 return <div className="advanced-style"><label className="checkbox-row"><input data-tool-help="aggregation" type="checkbox" checked={!!a} onChange={e=>onChange({building_aggregation:e.target.checked?structuredClone(defaultBuildingAggregation):null})}/>{" "+t("Общий контур полигонов")}</label>
 <small className="muted">{t("Только объекты с признаком здания.")}</small>
 {a&&<>
 <p data-testid="building-aggregation-status" className={state==='eligible'?'small muted':'small warning-text'}>{t("По настройкам редактора: {reason}.",{reason:reasons[state]})} {state!=='eligible'?t("Текущий z{zoom}.",{zoom}):null}</p>
 {style.feature_fill&&<><label className="checkbox-row"><input type="checkbox" checked={a.separate_feature_fill===true} onChange={e=>update({separate_feature_fill:e.target.checked})}/>{" "+t("Объединять только одинаковые классы заливки")}</label><p className="small muted">{t("До 8 классов и нейтральная заливка. Между разными классами сохраняются исходные контуры.")}</p></>}
 <p className="small muted">{t("Контур имеет приоритет над простой группировкой.")}</p>
 <div className="field-grid"><Num name={t("От приближения (z)")} value={a.min_zoom} min={0} max={a.max_zoom} step={1} change={min_zoom=>update({min_zoom:Math.round(min_zoom)})}/><Num name={t("До приближения (z)")} value={a.max_zoom} min={a.min_zoom} max={22} step={1} change={max_zoom=>update({max_zoom:Math.round(max_zoom)})}/></div>
 <div className="field-grid"><label className="field">{t("Ячейка контура, px")}<select value={a.cell_px} onChange={e=>update({cell_px:Number(e.target.value)})}><option value={.5}>{(.5).toLocaleString(language)}</option><option value={1}>1</option><option value={2}>2</option></select></label><Num name={t("Закрыть промежутки, px")} value={a.gap_px} min={0} max={4} step={.5} change={gap_px=>update({gap_px})}/></div><p data-testid="building-gap-effective" className="small muted">{t("Шаг: {step} px · фактический зазор: {gap} px.",{step:2*a.cell_px,gap:buildingClosingGap(a)})}</p>
 <div className="field-grid"><Num name={t("Макс. размер объекта, px")} value={a.max_footprint_px} min={2} max={16} step={1} change={max_footprint_px=>update({max_footprint_px})}/><Num name={t("Барьер дороги, px")} value={a.barrier_width_px} min={0} max={8} step={.5} change={barrier_width_px=>update({barrier_width_px})}/></div>
 <label className="checkbox-row"><input type="checkbox" checked={a.min_scale_denominator!=null} onChange={e=>update({min_scale_denominator:e.target.checked?100000:null})}/>{" "+t("Дополнительный порог масштаба 1:N")}</label>
 {a.min_scale_denominator!=null&&<><Num name={t("Минимальный знаменатель N")} value={a.min_scale_denominator} min={100} max={500000000} step={1000} change={min_scale_denominator=>update({min_scale_denominator})}/><Num name={t("Опорная широта, °")} value={a.reference_latitude} min={-85} max={85} step={.1} change={reference_latitude=>update({reference_latitude})}/><p className="small muted">{t("На z{zoom}: 1:{scale}, условный пиксель OGC 0,28 мм.",{zoom:a.max_zoom,scale:Math.round(nominalScale(a.max_zoom,a.reference_latitude)).toLocaleString(language)})}</p></>}
 <details className="inspector-section"><summary>{t("Ограничения")}</summary><p className="small muted">{t("Близкие полигоны объединяются по ячейкам; отверстия и одиночные объекты сохраняются.")}</p><p className="small muted">{t("Зазор влияет на поиск соседних объектов. Дороги и вода ограничивают заполнение только в том же слое.")}</p><p className="small muted">{t("Узор, штрих и составная обводка отключают общий контур.")}</p></details>
 </>}
 </div>;
}
