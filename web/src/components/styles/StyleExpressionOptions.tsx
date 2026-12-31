import {useState} from 'react';
import './RuleTreeEditor.css';
import {ChevronDown,ChevronUp,GitBranch,Plus,Trash2} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {hex,rgba} from '../../domain';
import type {Layer,Rgba,Style} from '../../domain/types';
import {MaskAttributeField} from './MaskAttributeField';
import {colorProperty,defaultExpressionValue,expressionConflicts,expressionLimit,conditionLimit,expressionOpLabels,expressionOps,expressionProperties,expressionPropertyLabels,hasExpressions,normalizeStyleExpressions,validExpressionStyle,rulePredicateDepth,type RulePredicate,type PaintRule,type FieldFormat,type ExpressionCompare,type ExpressionCondition,type ExpressionInput,type ExpressionProperty,type ExpressionScalar,type ExpressionValue,type StyleExpression,type StyleExpressions} from '../../domain/style/styleExpressionDomain';

type Props={style:Style;layer:Layer;prefix?:string;point:boolean;line:boolean;polygon:boolean;onChange:(style:Partial<Style>)=>void};
const defaultInput:ExpressionInput={kind:'field',field:''};
const defaultCondition:ExpressionCondition={input:defaultInput,op:'eq',value:''};
const newPredicate=():RulePredicate=>({kind:'condition',condition:{input:{kind:'zoom'},op:'gte',value:0}});
const newRule=(value:ExpressionValue):PaintRule=>({min_zoom:0,max_zoom:22,predicate:newPredicate(),stop:true,value:structuredClone(value)});
function createExpression(op:StyleExpression['op'],value:ExpressionValue):StyleExpression{
 switch(op){
  case 'literal':return{op,value};
  case 'case':return{op,branches:[{mode:'all',conditions:[structuredClone(defaultCondition)],value}],fallback:value};
  case 'rules':return{op,rules:[newRule(value)],fallback:value};
  case 'match':return{op,input:{...defaultInput},branches:[{key:'',value}],fallback:value};
  case 'step':case 'interpolate':return{op,input:{kind:'zoom'},stops:[{at:0,value},{at:14,value}],fallback:value};
 }
}
function InputEditor({input,layer,prefix,label,onChange}:{input:ExpressionInput;layer:Layer;prefix?:string;label:string;onChange:(value:ExpressionInput)=>void}){
 const {t}=useTranslation();
 return <div className="expression-input">
  <label className="field">{t("Данные правила")}<select aria-label={label} value={input.kind} onChange={e=>onChange(e.target.value==='zoom'?{kind:'zoom'}:e.target.value==='parsed_field'?{kind:'parsed_field',field:input.kind==='zoom'?'':input.field,format:'number'}:{kind:'field',field:input.kind==='zoom'?'':input.field})}><option value="field">{t("Атрибут объекта")}</option><option value="parsed_field">{t("Преобразованный атрибут")}</option><option value="zoom">{t("Масштаб z")}</option></select></label>
  {input.kind!=='zoom'&&<MaskAttributeField source={layer} prefix={prefix} value={input.field} label={t("Поле выражения")} manualLabel={t("Поле выражения вручную")} maxLength={128} onChange={field=>onChange({...input,field})}/>}
  {input.kind==='parsed_field'&&<FieldFormatEditor format={input.format} path={input.json_path} onChange={(format,json_path)=>onChange({kind:'parsed_field',field:input.field,format,...(json_path?{json_path}:{})})}/>}
 </div>;
}
export function FieldFormatEditor({format,path,onChange}:{format:FieldFormat;path?:string;onChange:(format:FieldFormat,path?:string)=>void}){
 const {t}=useTranslation();
 return <><label className="field">{t("Преобразовать в")}<select value={format} onChange={e=>onChange(e.target.value as FieldFormat,path)}><option value="number">{t("Число")}</option><option value="string">{t("Текст")}</option><option value="boolean">{t("Да / нет")}</option></select></label><label className="field">{t("Путь внутри JSON (необязательно)")}<input value={path??''} placeholder="details.height" maxLength={128} onChange={e=>onChange(format,e.target.value||undefined)}/></label><small className="muted">{t("Ошибка преобразования → NULL")}</small></>;
}
function OutputEditor({property,value,label,onChange}:{property:ExpressionProperty;value:ExpressionValue;label:string;onChange:(value:ExpressionValue)=>void}){
 const {t}=useTranslation();
 if(colorProperty(property)){
  const c=Array.isArray(value)?value as Rgba:[0,0,0,1] as Rgba;
  return <div className="expression-output"><label className="field">{label}<input type="color" aria-label={label+" "+t("цвет")} value={hex(c)} onChange={e=>onChange(rgba(e.target.value,c[3]))}/></label><label className="field">{t("Альфа результата")}<input type="range" min="0" max="1" step=".05" aria-label={label+" "+t("альфа")} value={c[3]} onChange={e=>onChange([...c.slice(0,3),Number(e.target.value)] as Rgba)}/><output>{Math.round(c[3]*100)}%</output></label></div>;
 }
 const n=typeof value==='number'?value:0,max=property==='opacity'?1:64;
 return <label className="field">{label}<input type="number" aria-label={label} min={0} max={max} step={property==='opacity'?.05:.25} value={Number.isFinite(n)?n:''} onChange={e=>onChange(e.target.valueAsNumber)}/></label>;
}
function ScalarEditor({value,label,numberOnly=false,onChange}:{value:ExpressionScalar;label:string;numberOnly?:boolean;onChange:(value:ExpressionScalar)=>void}){
 const {t}=useTranslation(),kind=value===null?'null':typeof value;
 return <div className="expression-scalar">
 {!numberOnly&&<label className="field">{t("Тип значения")}<select aria-label={label+" · "+t("Тип значения")} value={kind} onChange={e=>onChange(e.target.value==='null'?null:e.target.value==='number'?0:e.target.value==='boolean'?false:'')}><option value="string">{t("Текст")}</option><option value="number">{t("Число")}</option><option value="boolean">{t("Да / нет")}</option><option value="null">NULL</option></select></label>}
 {numberOnly||kind==='number'?<label className="field">{label}<input type="number" aria-label={label} value={typeof value==='number'&&Number.isFinite(value)?value:''} onChange={e=>onChange(e.target.valueAsNumber)}/></label>:kind==='boolean'?<label className="field">{label}<select aria-label={label} value={String(value)} onChange={e=>onChange(e.target.value==='true')}><option value="true">{t("Да")}</option><option value="false">{t("Нет")}</option></select></label>:kind==='null'?<span className="tag">NULL</span>:<label className="field">{label}<input aria-label={label} maxLength={128} value={String(value??'')} onChange={e=>onChange(e.target.value)}/></label>}
 </div>;
}
const compareLabels:Record<ExpressionCompare,string>={eq:'Равно',ne:'Не равно',lt:'Меньше',lte:'Меньше или равно',gt:'Больше',gte:'Больше или равно',is_null:'Пусто (NULL)',is_not_null:'Не пусто (NULL)'};
export function ConditionEditor({condition,layer,prefix,index,onChange,onRemove}:{condition:ExpressionCondition;layer:Layer;prefix?:string;index:number|string;onChange:(c:ExpressionCondition)=>void;onRemove?:()=>void}){
 const {t}=useTranslation();const ordered=['lt','lte','gt','gte'].includes(condition.op),isNull=condition.op==='is_null'||condition.op==='is_not_null';
 return <div className="expression-condition">
 <InputEditor input={condition.input} layer={layer} prefix={prefix} label={t("Источник условия {index}",{index})} onChange={input=>onChange({...condition,input})}/>
 <label className="field">{t("Сравнение")}<select aria-label={t("Оператор условия {index}",{index})} value={condition.op} onChange={e=>{const op=e.target.value as ExpressionCompare;if(op==='is_null'||op==='is_not_null'){const {value:_,...rest}=condition;onChange({...rest,op});}else onChange({...condition,op,value:['lt','lte','gt','gte'].includes(op)?typeof condition.value==='number'?condition.value:0:('value' in condition?condition.value!: '')});}}>{Object.entries(compareLabels).map(([v,label])=><option key={v} value={v}>{t(label)}</option>)}</select></label>
 {!isNull&&<ScalarEditor label={t("Значение условия {index}",{index})} value={('value' in condition?condition.value!: '')} numberOnly={ordered} onChange={value=>onChange({...condition,value})}/>}
 {onRemove&&<button type="button" className="text-button" onClick={onRemove}><Trash2 size={14}/>{' '+t("Удалить условие")}</button>}
 </div>;
}
const predicateKinds={condition:'Условие',all:'AND · все',any:'OR · любое',not:'NOT · отрицание'} as const;
const predicateHeight=(p:RulePredicate):number=>p.kind==='condition'?1:p.kind==='not'?1+predicateHeight(p.child):1+Math.max(...p.children.map(predicateHeight));
function PredicateEditor({predicate,layer,prefix,path,depth,onChange,onRemove}:{predicate:RulePredicate;layer:Layer;prefix?:string;path:number[];depth:number;onChange:(p:RulePredicate)=>void;onRemove?:()=>void}){
 const {t}=useTranslation(),id=path.join('.');
 const setKind=(kind:RulePredicate['kind'])=>{
  if(kind===predicate.kind)return;
  if(kind==='condition'){onChange(predicate.kind==='not'&&predicate.child.kind==='condition'?predicate.child:newPredicate());return;}
  if(kind==='not'){onChange({kind,child:predicate});return;}
  onChange({kind,children:predicate.kind==='all'||predicate.kind==='any'?predicate.children:predicate.kind==='not'?[predicate.child]:[predicate]});
 };
 return <div className="rule-predicate" data-rule-path={id}>
  <div className="expression-row-head"><label className="field">{t("Логика {index}",{index:id})}<select aria-label={t("Логика {index}",{index:id})} value={predicate.kind} onChange={e=>setKind(e.target.value as RulePredicate['kind'])}>{Object.entries(predicateKinds).filter(([k])=>(depth<rulePredicateDepth||k==='condition')&&(k!=='not'||predicate.kind==='not'||depth+predicateHeight(predicate)<=rulePredicateDepth)).map(([k,label])=><option key={k} value={k}>{t(label)}</option>)}</select></label>{onRemove&&<button type="button" className="secondary" aria-label={t("Удалить условие")+" "+id} onClick={onRemove}><Trash2 size={13}/></button>}</div>
  {predicate.kind==='condition'?<ConditionEditor condition={predicate.condition} layer={layer} prefix={prefix} index={id} onChange={condition=>onChange({kind:'condition',condition})}/>:predicate.kind==='not'?<PredicateEditor predicate={predicate.child} layer={layer} prefix={prefix} path={[...path,1]} depth={depth+1} onChange={child=>onChange({kind:'not',child})}/>:<>
   {predicate.children.map((child,i)=><PredicateEditor key={i} predicate={child} layer={layer} prefix={prefix} path={[...path,i+1]} depth={depth+1} onChange={p=>onChange({...predicate,children:predicate.children.map((v,k)=>k===i?p:v)})} onRemove={predicate.children.length>1?()=>onChange({...predicate,children:predicate.children.filter((_,k)=>k!==i)}):undefined}/>)}
   <button type="button" className="text-button" disabled={predicate.children.length>=conditionLimit} onClick={()=>onChange({...predicate,children:[...predicate.children,newPredicate()]})}><Plus size={14}/>{' '+t("Добавить условие")}</button>
  </>}
 </div>;
}
function move<T>(rows:T[],from:number,to:number){const next=[...rows];[next[from],next[to]]=[next[to],next[from]];return next;}
export function StyleExpressionOptions({style,layer,prefix,point,line,polygon,onChange}:Props){
 const {t}=useTranslation(),[selected,setSelected]=useState<ExpressionProperty>('opacity');
 const expressions=style.expressions??{},active=hasExpressions(style),keys=expressionProperties.filter(p=>p==='opacity'||p==='fill'&&polygon||['stroke','width'].includes(p)&&(line||polygon)||['point','radius'].includes(p)&&point||!!expressions[p]),property=keys.includes(selected)?selected:keys[0];
 const current=expressions[property] as StyleExpression|undefined,conflicts=expressionConflicts(style),valid=validExpressionStyle(style);
 const set=(expression:StyleExpression|null)=>{const next={...expressions} as Record<ExpressionProperty,StyleExpression|undefined>;if(expression)next[property]=expression;else delete next[property];onChange({expressions:Object.keys(next).length?next as StyleExpressions:null});};
 const output=(value:ExpressionValue,label:string,change:(v:ExpressionValue)=>void)=><OutputEditor property={property} value={value} label={label} onChange={change}/>;
 return <details className="inspector-section expression-editor"><summary data-tool-help="expressions"><GitBranch size={16}/>{' '+t("Правила оформления")}{active&&<span className="tag">{Object.keys(expressions).length}</span>}</summary>
 <p className="small muted">{t("Меняйте цвет, толщину, размер и прозрачность по данным или масштабу. Выражения исполняются сервером.")}</p>
 <label className="field">{t("Свойство правила")}<select aria-label={t("Свойство правила")} value={property} onChange={e=>setSelected(e.target.value as ExpressionProperty)}>{keys.map(p=><option key={p} value={p}>{t(expressionPropertyLabels[p])}{expressions[p]?' ✓':''}</option>)}</select></label>
 {conflicts.length>0&&<div className="notice warning">{t("Сначала отключите несовместимые настройки:")} {conflicts.map(c=>t(c)).join(', ')}.</div>}
 {style.feature_fill&&!active&&conflicts.length===1&&<button type="button" className="secondary wide" onClick={()=>{const f=style.feature_fill!;const branches=Object.entries(f.categories);if(branches.length>expressionLimit||!branches.length)return;onChange({feature_fill:null,expressions:{fill:{op:'match',input:{kind:'field',field:f.field},branches:branches.map(([key,value])=>({key,value})),fallback:style.fill}}});setSelected('fill');}} disabled={!Object.keys(style.feature_fill.categories).length||Object.keys(style.feature_fill.categories).length>expressionLimit}>{t("Перевести категориальную заливку в правило")}</button>}
 {!current?<button type="button" className="secondary wide" disabled={conflicts.length>0} onClick={()=>set(createExpression('literal',defaultExpressionValue(style,property)))}><Plus size={15}/>{' '+t("Добавить выражение")}</button>:<>
 <div className="field-action"><label className="field">{t("Способ вычисления")}<select aria-label={t("Способ вычисления")} value={current.op} onChange={e=>set(createExpression(e.target.value as StyleExpression['op'],current.op==='literal'?current.value:current.fallback))}>{expressionOps.map(op=><option key={op} value={op}>{t(expressionOpLabels[op])}</option>)}</select></label><button type="button" className="secondary" aria-label={t("Удалить выражение")} onClick={()=>set(null)}><Trash2 size={15}/></button></div>
 {current.op==='literal'?output(current.value,t("Результат выражения"),value=>set({...current,value})):
 <>
 {current.op!=='case'&&current.op!=='rules'&&<InputEditor input={current.input} layer={layer} prefix={prefix} label={t("Источник выражения")} onChange={input=>set({...current,input})}/>}
 {current.op==='case'&&<>
 {current.branches.map((b,i)=><div className="expression-rule" key={i}>
  <div className="expression-row-head"><strong>{t("Условие {index}",{index:i+1})}</strong><button type="button" className="secondary" aria-label={t("Поднять правило")} disabled={!i} onClick={()=>set({...current,branches:move(current.branches,i,i-1)})}><ChevronUp size={13}/></button><button type="button" className="secondary" aria-label={t("Опустить правило")} disabled={i===current.branches.length-1} onClick={()=>set({...current,branches:move(current.branches,i,i+1)})}><ChevronDown size={13}/></button><button type="button" className="secondary" aria-label={t("Удалить правило {index}",{index:i+1})} disabled={current.branches.length===1} onClick={()=>set({...current,branches:current.branches.filter((_,k)=>k!==i)})}><Trash2 size={13}/></button></div>
  {b.conditions.length>1&&<label className="field">{t("Логика группы")}<select value={b.mode} onChange={e=>set({...current,branches:current.branches.map((row,k)=>k===i?{...row,mode:e.target.value as 'all'|'any'}:row)})}><option value="all">{t("Все условия (И)")}</option><option value="any">{t("Любое условие (ИЛИ)")}</option></select></label>}
  {b.conditions.map((condition,j)=><ConditionEditor key={j} condition={condition} layer={layer} prefix={prefix} index={j+1} onChange={c=>set({...current,branches:current.branches.map((row,k)=>k===i?{...row,conditions:row.conditions.map((v,q)=>q===j?c:v)}:row)})} onRemove={b.conditions.length>1?()=>set({...current,branches:current.branches.map((row,k)=>k===i?{...row,conditions:row.conditions.filter((_,q)=>q!==j)}:row)}):undefined}/>)}
  <button type="button" className="text-button" disabled={b.conditions.length>=conditionLimit} onClick={()=>set({...current,branches:current.branches.map((row,k)=>k===i?{...row,conditions:[...row.conditions,structuredClone(defaultCondition)]}:row)})}><Plus size={14}/>{' '+t("Добавить условие")}</button>
  {output(b.value,t("Результат {index}",{index:i+1}),value=>set({...current,branches:current.branches.map((row,k)=>k===i?{...row,value}:row)}))}
 </div>)}
 <button type="button" className="secondary wide" disabled={current.branches.length>=expressionLimit} onClick={()=>set({...current,branches:[...current.branches,{mode:'all',conditions:[structuredClone(defaultCondition)],value:structuredClone(current.fallback)}]})}><Plus size={15}/>{' '+t("Добавить ветвь условия")}</button>
 </>}
 {current.op==='rules'&&<>
  {current.rules.map((r,i)=>{
   const update=(patch:Partial<PaintRule>)=>set({...current,rules:current.rules.map((v,k)=>k===i?{...v,...patch}:v)});
   return <div className="expression-rule" key={i}>
    <div className="expression-row-head"><strong>{t("Правило {index}",{index:i+1})}</strong><button type="button" className="secondary" aria-label={t("Поднять правило")} disabled={!i} onClick={()=>set({...current,rules:move(current.rules,i,i-1)})}><ChevronUp size={13}/></button><button type="button" className="secondary" aria-label={t("Опустить правило")} disabled={i===current.rules.length-1} onClick={()=>set({...current,rules:move(current.rules,i,i+1)})}><ChevronDown size={13}/></button><button type="button" className="secondary" aria-label={t("Удалить правило {index}",{index:i+1})} disabled={current.rules.length===1} onClick={()=>set({...current,rules:current.rules.filter((_,k)=>k!==i)})}><Trash2 size={13}/></button></div>
    <div className="expression-input"><label className="field">{t("Мин. z")}<input type="number" aria-label={t("Мин. z")+" "+(i+1)} min={0} max={22} value={Number.isFinite(r.min_zoom)?r.min_zoom:''} onChange={e=>update({min_zoom:e.target.valueAsNumber})}/></label><label className="field">{t("Макс. z")}<input type="number" aria-label={t("Макс. z")+" "+(i+1)} min={0} max={22} value={Number.isFinite(r.max_zoom)?r.max_zoom:''} onChange={e=>update({max_zoom:e.target.valueAsNumber})}/></label></div>
    <PredicateEditor predicate={r.predicate} layer={layer} prefix={prefix} path={[i+1]} depth={1} onChange={predicate=>update({predicate})}/>
    {output(r.value,t("Результат {index}",{index:i+1}),value=>update({value}))}
    <label className="field">{t("После совпадения")}<select aria-label={t("После совпадения")+" "+(i+1)} value={r.stop?'stop':'continue'} onChange={e=>update({stop:e.target.value==='stop'})}><option value="stop">{t("Остановить")}</option><option value="continue">{t("Продолжить")}</option></select></label>
   </div>;
  })}
  <button type="button" className="secondary wide" disabled={current.rules.length>=expressionLimit} onClick={()=>set({...current,rules:[...current.rules,newRule(current.fallback)]})}><Plus size={15}/>{' '+t("Добавить правило")}</button>
 </>}
 {current.op==='match'&&<>
 {current.branches.map((b,i)=><div className="expression-rule" key={i}><div className="expression-row-head"><strong>{t("Категория {index}",{index:i+1})}</strong><button type="button" className="secondary" aria-label={t("Удалить правило {index}",{index:i+1})} disabled={current.branches.length===1} onClick={()=>set({...current,branches:current.branches.filter((_,k)=>k!==i)})}><Trash2 size={14}/></button></div>
 <ScalarEditor label={t("Ключ категории {index}",{index:i+1})} value={b.key} onChange={key=>set({...current,branches:current.branches.map((row,k)=>k===i?{...row,key}:row)})}/>
 {output(b.value,t("Результат {index}",{index:i+1}),value=>set({...current,branches:current.branches.map((row,k)=>k===i?{...row,value}:row)}))}</div>)}
 <button type="button" className="secondary wide" disabled={current.branches.length>=expressionLimit} onClick={()=>set({...current,branches:[...current.branches,{key:'',value:structuredClone(current.fallback)}]})}><Plus size={15}/>{' '+t("Добавить категорию")}</button>
 </>}
 {(current.op==='step'||current.op==='interpolate')&&<>
 {current.stops.map((stop,i)=><div className="expression-rule" key={i}><div className="expression-row-head"><strong>{t("Порог {index}",{index:i+1})}</strong><button type="button" className="secondary" aria-label={t("Удалить правило {index}",{index:i+1})} disabled={current.stops.length<=(current.op==='interpolate'?2:1)} onClick={()=>set({...current,stops:current.stops.filter((_,k)=>k!==i)})}><Trash2 size={14}/></button></div>
 <label className="field">{t("Значение порога")}<input aria-label={t("Порог {index}",{index:i+1})} type="number" value={Number.isFinite(stop.at)?stop.at:''} onChange={e=>set({...current,stops:current.stops.map((v,k)=>k===i?{...v,at:e.target.valueAsNumber}:v)})}/></label>
 {output(stop.value,t("Результат {index}",{index:i+1}),value=>set({...current,stops:current.stops.map((row,k)=>k===i?{...row,value}:row)}))}</div>)}
 <button type="button" className="secondary wide" disabled={current.stops.length>=expressionLimit} onClick={()=>set({...current,stops:[...current.stops,{at:(current.stops.at(-1)?.at??0)+1,value:structuredClone(current.fallback)}]})}><Plus size={15}/>{' '+t("Добавить порог")}</button>
 </>}
 <div className="expression-rule expression-fallback">{output(current.fallback,current.op==='rules'?t("Иначе (ELSE)"):t("Резервное значение"),fallback=>set({...current,fallback}))}</div>
 </>}
 </>}
 {!valid&&<p className="warning-text small" role="alert">{t("Проверьте поля, значения, уникальность категорий и порядок порогов.")}</p>}
 {active&&normalizeStyleExpressions(expressions)&&<small className="muted">{t("До 16 ветвей/порогов на свойство, 128 строк на стиль. Резерв при несовпадении или отсутствии числа. Прозрачность — без подписей.")}</small>}
 </details>;
}
