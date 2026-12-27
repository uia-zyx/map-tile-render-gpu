import {useTranslation} from '../../i18n';
import {useEffect,useRef,useState} from 'react';
import {Layers,Plus,ChevronUp,ChevronDown,Trash2,X} from 'lucide-react';
import type {Layer,Style,Rgba,ProjectPalette} from '../../domain/types';
import {hex,rgba} from '../../domain';
import {ConditionEditor} from './StyleExpressionOptions';
import {firstSymbolPass,hasSymbolPasses,symbolPassConflicts,validSymbolPassStyle,PASS_LIMIT,type SymbolPass} from '../../domain/style/symbolPassDomain';

function PassColor({label,value,onChange,palettes}:{label:string;value:Rgba;onChange:(c:Rgba)=>void;palettes?:ProjectPalette[]}){
 const {t}=useTranslation();
 return <><div className="expression-output"><label className="field">{label}<input type="color" aria-label={label+' '+t('цвет')} value={hex(value)} onChange={e=>onChange(rgba(e.target.value,value[3]))}/></label>
 <label className="field">{t('Альфа результата')}<input type="range" min="0" max="1" step=".05" aria-label={label+' '+t('альфа')} value={value[3]} onChange={e=>onChange([value[0],value[1],value[2],Number(e.target.value)])}/></label><output>{Math.round(value[3]*100)}%</output></div>
 {!!palettes?.length&&<label className="field">{t('Цвет из палитры')}<select value="" onChange={e=>{const [i,j]=e.target.value.split(':').map(Number);const c=palettes[i]?.colors[j];if(c)onChange([...c]);}}><option value="">{t('Выбрать')}</option>{palettes.flatMap((p,i)=>p.colors.map((c,j)=><option key={i+':'+j} value={i+':'+j}>{p.title} · {hex(c)} · {Math.round(c[3]*100)}%</option>))}</select></label>}</>;
}
export function SymbolPassOptions({style,layer,prefix,polygon,eligible,onChange,palettes}:{style:Style;layer:Layer;prefix?:string;polygon:boolean;eligible:boolean;onChange:(s:Partial<Style>)=>void;palettes?:ProjectPalette[]}){
 const {t}=useTranslation(),[activeIndex,setActiveIndex]=useState(0),[open,setOpen]=useState(false),dialog=useRef<HTMLDialogElement>(null), passes=style.symbol_passes??[],active=hasSymbolPasses(style),conflicts=symbolPassConflicts(style);
 useEffect(()=>{const d=dialog.current;if(open&&d&&!d.open)d.showModal();return()=>{if(d?.open)d.close();};},[open,active]);
 const selected=Math.min(activeIndex,Math.max(0,passes.length-1)),p=passes[selected];
 const set=(v:SymbolPass[])=>onChange({symbol_passes:v.length?v:null});
 const patch=(part:Partial<SymbolPass>)=>set(passes.map((r,i)=>i===selected?{...r,...part}:r));
 const move=(delta:number)=>{const target=selected+delta;if(target<0||target>=passes.length)return;const next=[...passes];[next[selected],next[target]]=[next[target],next[selected]];set(next);setActiveIndex(target);};
 const number=(field:'width'|'min_zoom'|'max_zoom',min:number,max:number,step:number,label:string)=><label className="field">{label}<input type="number" aria-label={label} min={min} max={max} step={step} value={p[field]} onChange={e=>{const n=e.target.valueAsNumber;if(Number.isFinite(n))patch({[field]:Math.min(max,Math.max(min,step===1?Math.round(n):n))});}}/></label>;
 return <section className="inspector-section symbol-pass-editor">
 <button type="button" className="secondary wide" disabled={!active&&(!eligible||conflicts.length>0)} onClick={()=>{if(!active){onChange({symbol_passes:[firstSymbolPass(style,t('Основной проход'))]});setActiveIndex(0);}setOpen(true);}}><Layers size={16}/> {t('Проходы символов')}{active&&<span className="tag">{passes.length}</span>}</button>
 {!active&&conflicts.length>0&&<small className="muted">{t('Сначала отключите несовместимые настройки:')} {conflicts.map(c=>t(c)).join(', ')}.</small>}
 {open&&active&&<dialog ref={dialog} className="project-structure-modal symbol-pass-dialog" aria-label={t('Проходы символов')} onCancel={e=>{e.preventDefault();setOpen(false);}}>
 <header className="structure-header"><h2>{t('Проходы символов')}</h2><button className="icon-btn" aria-label={t('Закрыть')} onClick={()=>setOpen(false)}><X size={18}/></button></header>
 <div className="structure-content">
 {!eligible&&<p className="warning-text small">{t('Проходы доступны только для известных линейных и полигональных слоёв без точек.')}</p>}
 {conflicts.length>0&&<div className="notice warning">{t('Сначала отключите несовместимые настройки:')} {conflicts.map(c=>t(c)).join(', ')}.</div>}
 <p className="small muted">{t('От нижнего к верхнему. Каждый проход рисует все подходящие объекты; подписи слоя рисуются один раз.')}</p>
 <div className="symbol-pass-list" role="group" aria-label={t('Порядок проходов')}>{passes.map((r,i)=><button type="button" key={i} className={i===selected?'secondary symbol-pass-selected':'secondary'} aria-pressed={i===selected} onClick={()=>setActiveIndex(i)}><i style={{background:hex(polygon?r.fill:r.stroke),borderColor:hex(r.stroke)}}/><b>{i+1}</b><span>{r.title}</span><small>z{r.min_zoom}–{r.max_zoom}</small></button>)}</div>
 <div className="symbol-pass-actions"><button type="button" className="secondary" aria-label={t('Поднять правило')} disabled={selected===0} onClick={()=>move(-1)}><ChevronUp size={15}/></button><button type="button" className="secondary" aria-label={t('Опустить правило')} disabled={selected===passes.length-1} onClick={()=>move(1)}><ChevronDown size={15}/></button><button type="button" className="secondary" disabled={passes.length>=PASS_LIMIT} onClick={()=>{set([...passes,{...firstSymbolPass(style,t('Проход {index}',{index:passes.length+1})),fill:[0,0,0,0],width:1,stroke:[1,1,1,1]}]);setActiveIndex(passes.length);}}><Plus size={15}/> {t('Добавить проход')}</button><button type="button" className="secondary" aria-label={t('Удалить проход')} disabled={passes.length===1} onClick={()=>{set(passes.filter((_,i)=>i!==selected));setActiveIndex(Math.max(0,selected-1));}}><Trash2 size={15}/></button></div>
 <label className="field">{t('Название прохода')}<input aria-label={t('Название прохода')} value={p.title} maxLength={128} onChange={e=>patch({title:e.target.value})}/></label>
 {polygon&&<PassColor label={t('Заливка')} value={p.fill} onChange={fill=>patch({fill})} palettes={palettes}/>}<PassColor label={t('Контур')} value={p.stroke} onChange={stroke=>patch({stroke})} palettes={palettes}/>
 {number('width',0,64,.25,t('Толщина, px'))}
 <label className="checkbox-row"><input type="checkbox" checked={!!p.dash} onChange={e=>patch({dash:e.target.checked?[6,4]:null})}/>{t('Штриховая линия')}</label>
 {p.dash&&<div className="field-grid">{p.dash.map((v,i)=><label key={i} className="field">{t(i?'Пробел, px':'Штрих, px')}<input type="number" min=".5" max="256" step=".5" value={v} onChange={e=>{const n=e.target.valueAsNumber;if(Number.isFinite(n)){const dash=[...p.dash!] as [number,number];dash[i]=Math.max(.5,Math.min(256,n));patch({dash});}}}/></label>)}</div>}
 <div className="field-grid">{number('min_zoom',0,p.max_zoom,1,t('Мин. z'))}{number('max_zoom',p.min_zoom,22,1,t('Макс. z'))}</div>
 <details className="symbol-pass-conditions"><summary>{t('Условия')} <span className="tag">{p.conditions.length||t('Все объекты')}</span></summary>
 {!!p.conditions.length&&<label className="field">{t('Логика группы')}<select value={p.mode} onChange={e=>patch({mode:e.target.value as SymbolPass['mode']})}><option value="all">{t('Все условия (И)')}</option><option value="any">{t('Любое условие (ИЛИ)')}</option><option value="none">{t('Ни одно условие (НЕ)')}</option></select></label>}
 {p.conditions.map((c,i)=><ConditionEditor key={i} condition={c} layer={layer} prefix={prefix} index={i+1} onChange={v=>patch({conditions:p.conditions.map((q,j)=>i===j?v:q)})} onRemove={()=>{const conditions=p.conditions.filter((_,j)=>i!==j);patch({conditions,mode:conditions.length?p.mode:'all'});}}/>)}
 <button type="button" className="secondary wide" disabled={p.conditions.length>=8} onClick={()=>patch({conditions:[...p.conditions,{input:{kind:'zoom'},op:'gte',value:0}]})}><Plus size={14}/> {t('Добавить условие')}</button></details>
 <p className="small muted">{t('Не подходят условия — геометрия не рисуется. Точки, маски, узоры, агрегация и инспектор геометрии не поддерживаются в режиме проходов.')}</p>
 {!validSymbolPassStyle(style)&&<p role="alert" className="warning-text small">{t('Проверьте значения стиля')}</p>}
 </div><footer className="structure-footer"><button type="button" className="text-button" onClick={()=>{if(window.confirm(t('Вернуть обычное оформление и удалить все проходы?'))){onChange({symbol_passes:null});setOpen(false);}}}>{t('Вернуть обычное оформление')}</button><button type="button" className="primary" onClick={()=>setOpen(false)}>{t('Готово')}</button></footer>
 </dialog>}
 </section>;
}
