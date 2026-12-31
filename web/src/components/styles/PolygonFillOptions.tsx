import {useTranslation} from '../../i18n';
import {Plus,Trash2,ArrowUp,ArrowDown} from 'lucide-react';
import type {Style,Rgba} from '../../domain/types';
import {clamp,hex,rgba} from '../../domain';
import {newPolygonFill,polygonFillBackground,polygonFillConflicts,POLYGON_FILL_LIMIT,type PolygonFill} from '../../domain/style/polygonFillDomain';

const kinds=['solid','linear','hatch'] as const;
const names={solid:'Сплошная заливка',linear:'Линейный градиент',hatch:'Штриховка'};
export function PolygonFillSwatch({fills,width=40,height=22}:{fills:PolygonFill[];width?:number;height?:number}){
 return <span aria-hidden="true" style={{position:'relative',display:'inline-block',width,height,border:'1px solid currentColor',borderRadius:3,overflow:'hidden'}}>{fills.map((p,i)=><i key={i} style={{position:'absolute',inset:0,background:polygonFillBackground(p)}}/>)}</span>;
}
function Ink({label,value,update}:{label:string;value:Rgba;update:(v:Rgba)=>void}){
 const {t}=useTranslation();return <div className="color-field"><label>{label}</label><input type="color" aria-label={label+' '+t('цвет')} value={hex(value)} onChange={e=>update(rgba(e.target.value,value[3]))}/><input type="range" min={0} max={1} step={.05} aria-label={label+' '+t('альфа')} value={value[3]} onChange={e=>update([...value.slice(0,3),Number(e.target.value)] as Rgba)}/><output>{Math.round(value[3]*100)}%</output></div>;
}
function NumberInput({label,value,min,max,step=1,update}:{label:string;value:number;min:number;max:number;step?:number;update:(n:number)=>void}){
 return <label className="field">{label}<input type="number" value={value} min={min} max={max} step={step} onChange={e=>{if(e.target.value!==''&&Number.isFinite(Number(e.target.value)))update(clamp(Number(e.target.value),min,max));}}/></label>;
}
export function PolygonFillOptions({style,onChange}:{style:Style;onChange:(p:Partial<Style>)=>void}){
 const {t}=useTranslation(),fills=style.polygon_fills??[],blocked=polygonFillConflicts(style);
 const set=(f:PolygonFill[])=>onChange({polygon_fills:f.length?f:null});
 const add=()=>set([...fills,newPolygonFill(fills.length?'linear':'solid',style.fill)]);
 const update=(i:number,p:PolygonFill)=>set(fills.map((v,j)=>i===j?p:v));
 const move=(i:number,d:number)=>{const a=[...fills];[a[i],a[i+d]]=[a[i+d],a[i]];set(a);};
 return <details className="advanced-style polygon-fill-editor">
  <summary data-tool-help="fill">{t('Компоненты заливки')}{!!fills.length&&<span className="tag">{fills.length}</span>}</summary>
  {blocked&&!fills.length&&<p className="small muted">{t('Отключите несовместимые правила заливки или агрегации.')}</p>}
  {!!fills.length&&<PolygonFillSwatch fills={fills} width={90} height={26}/>}
  {fills.map((p,i)=><details key={i} className="advanced-style polygon-fill-component" open={i===fills.length-1||undefined}>
   <summary><PolygonFillSwatch fills={[p]} width={26} height={15}/> {i+1}. {t(names[p.kind])}</summary>
   <div className="field-action"><label className="field">{t('Тип компонента заливки')}<select value={p.kind} onChange={e=>update(i,newPolygonFill(e.target.value as PolygonFill['kind'],style.fill))}>{kinds.map(k=><option key={k} value={k}>{t(names[k])}</option>)}</select></label>
   <button type="button" className="icon-btn" disabled={i===0} title={t('Компонент ниже')} aria-label={t('Компонент ниже')+' '+(i+1)} onClick={()=>move(i,-1)}><ArrowUp size={14}/></button>
   <button type="button" className="icon-btn" disabled={i===fills.length-1} title={t('Компонент выше')} aria-label={t('Компонент выше')+' '+(i+1)} onClick={()=>move(i,1)}><ArrowDown size={14}/></button>
   <button type="button" className="icon-btn" title={t('Удалить компонент заливки')} aria-label={t('Удалить компонент заливки')+' '+(i+1)} onClick={()=>set(fills.filter((_,j)=>i!==j))}><Trash2 size={14}/></button></div>
   {p.kind==='linear'?<>
    <Ink label={t('Начальный цвет градиента')} value={p.start} update={start=>update(i,{...p,start})}/><Ink label={t('Конечный цвет градиента')} value={p.end} update={end=>update(i,{...p,end})}/>
    <div className="field-grid"><NumberInput label={t('Угол, °')} value={p.angle} min={0} max={360} update={angle=>update(i,{...p,angle})}/><NumberInput label={t('Длина перехода, px')} value={p.length_px} min={128} max={4096} step={16} update={length_px=>update(i,{...p,length_px})}/></div>
    <p className="small muted">{t('Отражённый градиент привязан к карте, а не к отдельному тайлу.')}</p>
   </>:<><Ink label={t('Цвет компонента')} value={p.color} update={color=>update(i,{...p,color})}/>{p.kind==='hatch'&&<div className="field-grid"><NumberInput label={t('Шаг, px')} value={p.spacing} min={2} max={64} update={spacing=>update(i,{...p,spacing,width:Math.min(spacing,p.width)})}/><NumberInput label={t('Ширина, px')} value={p.width} min={.5} max={Math.min(8,p.spacing)} step={.5} update={width=>update(i,{...p,width})}/><NumberInput label={t('Угол, °')} value={p.angle} min={0} max={180} update={angle=>update(i,{...p,angle})}/></div>}</>}
  </details>)}
  <button type="button" className="secondary wide" disabled={fills.length>=POLYGON_FILL_LIMIT||blocked} onClick={add}><Plus size={15}/> {t('Добавить компонент заливки')}</button>
 </details>;
}
