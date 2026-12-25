import {useTranslation} from '../i18n';
import {Layers2,Shapes,Grid3X3} from 'lucide-react';
import type {CasingStyle,HatchStyle,Rgba,Style,SymbolStyle} from '../types';
import {clamp,hex,rgba} from '../domain';
type Change=(patch:Partial<Style>)=>void;
function Ink({label,value,onChange}:{label:string;value:Rgba;onChange:(c:Rgba)=>void}){
 const {t,language}=useTranslation();return <div className="color-field"><label>{label}</label><input type="color" aria-label={label+(" "+t("цвет"))} value={hex(value)} onChange={e=>onChange(rgba(e.target.value,value[3]))}/><input type="range" min="0" max="1" step=".05" aria-label={label+(" "+t("альфа"))} value={value[3]} onChange={e=>onChange([...value.slice(0,3),Number(e.target.value)] as Rgba)}/><output>{Math.round(value[3]*100)}%</output></div>}
function Size({label,value,min,max,step=.5,onChange}:{label:string;value:number;min:number;max:number;step?:number;onChange:(v:number)=>void}){return <label className="field">{label}<input type="number" min={min} max={max} step={step} value={value} onChange={e=>{if(e.target.value!==''&&Number.isFinite(Number(e.target.value)))onChange(clamp(Number(e.target.value),min,max));}}/></label>}
export function CasingOptions({style,onChange}:{style:Style;onChange:Change}){
 const {t,language}=useTranslation();
 const c=style.casing;
 const update=(patch:Partial<CasingStyle>)=>{if(c)onChange({casing:{...c,...patch}});};
 return <div className="advanced-style"><div className="block-heading"><Layers2 size={15}/>{" "+t("Составная линия")}</div><label className="checkbox-row"><input type="checkbox" checked={!!c} onChange={e=>onChange({casing:e.target.checked?{color:[.24,.22,.19,1],width:Math.min(64,style.width+2)}:null})}/>{" "+t("Внешняя обводка линии")}</label>
 {c&&<><Ink label={t("Обводка")} value={c.color} onChange={color=>update({color})}/><Size label={t("Полная внешняя ширина, px")} value={c.width} min={style.width} max={64} onChange={width=>update({width})}/><div className="line-preview" style={{background:'rgba('+c.color.slice(0,3).map(n=>Math.round(n*255)).join(',')+','+c.color[3]+')',height:Math.max(4,Math.min(28,c.width*2))}}><i style={{background:'rgba('+style.stroke.slice(0,3).map(n=>Math.round(n*255)).join(',')+','+style.stroke[3]+')',height:Math.max(1,Math.min(26,style.width*2))}}/></div><p className="small muted">{t("Внешняя ширина включает толщину внутренней линии. Размеры в пикселях рендера.")}</p></>}
 </div>;
}
export function SymbolOptions({style,onChange}:{style:Style;onChange:Change}){
 const {t,language}=useTranslation();
 const s=style.symbol;
 const update=(patch:Partial<SymbolStyle>)=>onChange({symbol:{...(s??{shape:'circle',anchor:'center'}),...patch}});
 return <div className="advanced-style"><div className="block-heading"><Shapes size={15}/>{" "+t("Форма условного знака")}</div><div className="field-grid"><label className="field">{t("Форма")}<select value={s?.shape??'circle'} onChange={e=>update({shape:e.target.value as SymbolStyle['shape']})}><option value="circle">{t("Круг")}</option><option value="square">{t("Квадрат")}</option><option value="triangle">{t("Треугольник")}</option><option value="diamond">{t("Ромб")}</option></select></label><label className="field">{t("Привязка")}<select value={s?.anchor??'center'} onChange={e=>update({anchor:e.target.value as SymbolStyle['anchor']})}><option value="center">{t("Центр")}</option><option value="bottom">{t("Низ знака")}</option></select></label></div><p className="small muted">{t("Использует цвет маркера и радиус точки. Это простые геометрические формы, не полный каталог стандартных знаков.")}</p></div>;
}
export function HatchOptions({style,onChange}:{style:Style;onChange:Change}){
 const {t,language}=useTranslation();
 const h=style.hatch;
 const update=(patch:Partial<HatchStyle>)=>{if(h)onChange({hatch:{...h,...patch}});};
 return <div className="advanced-style"><div className="block-heading"><Grid3X3 size={15}/>{" "+t("Повторяющаяся штриховка")}</div><label className="checkbox-row"><input type="checkbox" checked={!!h} onChange={e=>onChange({hatch:e.target.checked?{color:[.30,.32,.28,.8],spacing:9,width:1,angle:45}:null})}/>{" "+t("Штриховка полигона")}</label>{h&&<><Ink label={t("Штриховка")} value={h.color} onChange={color=>update({color})}/><div className="field-grid"><Size label={t("Шаг, px")} value={h.spacing} min={2} max={64} step={1} onChange={spacing=>update({spacing,width:Math.min(h.width,spacing)})}/><Size label={t("Ширина, px")} value={h.width} min={.5} max={Math.min(8,h.spacing)} onChange={width=>update({width})}/></div><Size label={t("Угол, °")} min={0} max={180} step={5} value={h.angle} onChange={angle=>update({angle})}/><p className="small muted">{t("Периодически повторяемые линии, привязанные к глобальной сетке тайлов.")}</p></>}</div>;
}
