import {useTranslation} from '../../i18n';
import {Layers2,Shapes,Grid3X3,Plus,ChevronUp,ChevronDown,Trash2} from 'lucide-react';
import type {CasingStyle,HatchStyle,Rgba,Style,SymbolStyle,SymbolComponent} from '../../domain/types';
import {clamp,hex,rgba} from '../../domain';
type Change=(patch:Partial<Style>)=>void;
function Ink({label,value,onChange}:{label:string;value:Rgba;onChange:(c:Rgba)=>void}){
 const {t,language}=useTranslation();return <div className="color-field"><label>{label}</label><input type="color" aria-label={label+(" "+t("цвет"))} value={hex(value)} onChange={e=>onChange(rgba(e.target.value,value[3]))}/><input type="range" min="0" max="1" step=".05" aria-label={label+(" "+t("альфа"))} value={value[3]} onChange={e=>onChange([...value.slice(0,3),Number(e.target.value)] as Rgba)}/><output>{Math.round(value[3]*100)}%</output></div>}
function Size({label,value,min,max,step=.5,onChange}:{label:string;value:number;min:number;max:number;step?:number;onChange:(v:number)=>void}){return <label className="field">{label}<input type="number" min={min} max={max} step={step} value={value} onChange={e=>{if(e.target.value!==''&&Number.isFinite(Number(e.target.value)))onChange(clamp(Number(e.target.value),min,max));}}/></label>}
export function CasingOptions({style,onChange}:{style:Style;onChange:Change}){
 const {t,language}=useTranslation();
 const c=style.casing;
 const update=(patch:Partial<CasingStyle>)=>{if(c)onChange({casing:{...c,...patch}});};
 return <div className="advanced-style"><div className="block-heading"><Layers2 size={15}/>{" "+t("Составная линия")}</div><label className="checkbox-row"><input data-tool-help="line" type="checkbox" checked={!!c} onChange={e=>onChange({casing:e.target.checked?{color:[.24,.22,.19,1],width:Math.min(64,style.width+2)}:null})}/>{" "+t("Внешняя обводка линии")}</label>
 {c&&<><Ink label={t("Обводка")} value={c.color} onChange={color=>update({color})}/><Size label={t("Полная внешняя ширина, px")} value={c.width} min={style.width} max={64} onChange={width=>update({width})}/><div className="line-preview" style={{background:'rgba('+c.color.slice(0,3).map(n=>Math.round(n*255)).join(',')+','+c.color[3]+')',height:Math.max(4,Math.min(28,c.width*2))}}><i style={{background:'rgba('+style.stroke.slice(0,3).map(n=>Math.round(n*255)).join(',')+','+style.stroke[3]+')',height:Math.max(1,Math.min(26,style.width*2))}}/></div><p className="small muted">{t("Внешняя ширина включает толщину внутренней линии. Размеры в пикселях рендера.")}</p></>}
 </div>;
}
const symbolShapes=['circle','square','triangle','diamond'] as const;
function ShapeSelect({value,onChange,label}:{value:SymbolStyle['shape'];onChange:(s:SymbolStyle['shape'])=>void;label:string}){
 const {t}=useTranslation();
 return <label className="field">{label}<select value={value} onChange={e=>onChange(e.target.value as SymbolStyle['shape'])}>{symbolShapes.map((shape,i)=><option key={shape} value={shape}>{[t("Круг"),t("Квадрат"),t("Треугольник"),t("Ромб")][i]}</option>)}</select></label>;
}
function StackPreview({components,anchor}:{components:SymbolComponent[];anchor:SymbolStyle['anchor']}){
 const {t}=useTranslation();
 return <svg viewBox="-110 -110 220 220" width="100%" height="124" role="img" aria-label={t("Предпросмотр составного знака")} style={{background:'#edf0f4',borderRadius:6}}>
 <path d="M-5 0H5 M0 -5V5" stroke="#718094" strokeWidth="1"/>
 {components.map((c,i)=>{
 const r=c.radius,fill=hex(c.color),y=c.offset[1]-(anchor==='bottom'?r:0);
 return <g key={i} transform={'translate('+c.offset[0]+' '+y+') rotate('+c.angle+')'} fill={fill} fillOpacity={c.color[3]}>{c.shape==='circle'?<circle r={r}/>:c.shape==='square'?<rect x={-r} y={-r} width={2*r} height={2*r}/>:<polygon points={c.shape==='triangle'?('0,'+(-r)+' '+r+','+r+' '+(-r)+','+r):('0,'+(-r)+' '+r+',0 0,'+r+' '+(-r)+',0')}/>}</g>;
 })}
 </svg>;
}
export function SymbolOptions({style,onChange}:{style:Style;onChange:Change}){
 const {t}=useTranslation(),s=style.symbol,components=s?.components??[];
 const update=(patch:Partial<SymbolStyle>)=>onChange({symbol:{...(s??{shape:'circle',anchor:'center'}),...patch}});
 const change=(i:number,patch:Partial<SymbolComponent>)=>update({components:components.map((c,j)=>i===j?{...c,...patch}:c)});
 const move=(i:number,delta:number)=>{const a=[...components];[a[i],a[i+delta]]=[a[i+delta],a[i]];update({components:a});};
 const add=()=>update({components:[...components,components.length?{shape:'circle',radius:Math.max(1,Math.min(32,components[0].radius/2)),color:[1,1,1,1],offset:[0,0],angle:0}:{shape:s?.shape??'circle',radius:clamp(style.radius,1,32),color:[...style.point],offset:[0,0],angle:0}]});
 return <div className="advanced-style"><div className="block-heading"><Shapes size={15}/>{' '+t("Форма условного знака")}</div><div className="field-grid">{!components.length&&<ShapeSelect label={t("Форма")} value={s?.shape??'circle'} onChange={shape=>update({shape})}/>}<label className="field">{t("Привязка")}<select value={s?.anchor??'center'} onChange={e=>update({anchor:e.target.value as SymbolStyle['anchor']})}><option value="center">{t("Центр")}</option><option value="bottom">{t("Низ знака")}</option></select></label></div>
 <details className="inspector-section" open={components.length>0||undefined}><summary data-tool-help="point-style">{t("Составной знак")}{components.length>0&&<span className="tag">{components.length}/8</span>}</summary>
 {components.length>0&&<StackPreview components={components} anchor={s?.anchor??'center'}/>}
 {components.map((c,i)=><details key={i} className="inspector-section" open={i===components.length-1||undefined}><summary><span style={{color:hex(c.color)}}>●</span> {t("Компонент {n}",{n:i+1})}</summary><div className="field-action"><button type="button" className="secondary" disabled={i===0} aria-label={t("Выше")} onClick={()=>move(i,-1)}><ChevronUp size={15}/></button><button type="button" className="secondary" disabled={i+1===components.length} aria-label={t("Ниже")} onClick={()=>move(i,1)}><ChevronDown size={15}/></button><button type="button" className="secondary" aria-label={t("Удалить компонент")} onClick={()=>update({components:components.filter((_,j)=>j!==i)})}><Trash2 size={15}/></button></div><ShapeSelect label={t("Форма")} value={c.shape} onChange={shape=>change(i,{shape})}/><Ink label={t("Маркер")} value={c.color} onChange={color=>change(i,{color})}/><div className="field-grid"><Size label={t("Радиус, px")} value={c.radius} min={1} max={32} onChange={radius=>change(i,{radius})}/><Size label={t("Поворот, °")} value={c.angle} min={0} max={360} step={5} onChange={angle=>change(i,{angle})}/><Size label={t("Смещение X, px")} value={c.offset[0]} min={-32} max={32} onChange={x=>change(i,{offset:[x,c.offset[1]]})}/><Size label={t("Смещение Y, px")} value={c.offset[1]} min={-32} max={32} onChange={y=>change(i,{offset:[c.offset[0],y]})}/></div></details>)}
 <button type="button" className="secondary wide" disabled={components.length>=8||!!style.expressions||!!style.point_outline||!!style.point_asset||!!style.civil_symbols} onClick={add}><Plus size={16}/> {t("Добавить компонент")}</button>
 </details></div>;
}
export function HatchOptions({style,onChange}:{style:Style;onChange:Change}){
 const {t,language}=useTranslation();
 const h=style.hatch;
 const update=(patch:Partial<HatchStyle>)=>{if(h)onChange({hatch:{...h,...patch}});};
 return <div className="advanced-style"><div className="block-heading"><Grid3X3 size={15}/>{" "+t("Повторяющаяся штриховка")}</div><label className="checkbox-row"><input data-tool-help="hatch" type="checkbox" checked={!!h} onChange={e=>onChange({hatch:e.target.checked?{color:[.30,.32,.28,.8],spacing:9,width:1,angle:45}:null})}/>{" "+t("Штриховка полигона")}</label>{h&&<><Ink label={t("Штриховка")} value={h.color} onChange={color=>update({color})}/><div className="field-grid"><Size label={t("Шаг, px")} value={h.spacing} min={2} max={64} step={1} onChange={spacing=>update({spacing,width:Math.min(h.width,spacing)})}/><Size label={t("Ширина, px")} value={h.width} min={.5} max={Math.min(8,h.spacing)} onChange={width=>update({width})}/></div><Size label={t("Угол, °")} min={0} max={180} step={5} value={h.angle} onChange={angle=>update({angle})}/><p className="small muted">{t("Периодически повторяемые линии, привязанные к глобальной сетке тайлов.")}</p></>}</div>;
}
