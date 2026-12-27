import type {Rgba,Style} from '../types';
/** The native renderer is authoritative. This typed model mirrors only its
 * bounded, non-executable expression subset; it is not MapLibre JSON syntax. */
export type ExpressionScalar=string|number|boolean|null;
export type FieldFormat='number'|'string'|'boolean';
export type ExpressionInput={kind:'field';field:string}|{kind:'parsed_field';field:string;format:FieldFormat;json_path?:string}|{kind:'zoom'};
export type FeatureFilter={mode:'all'|'any';conditions:ExpressionCondition[]};
export type ExpressionCompare='eq'|'ne'|'lt'|'lte'|'gt'|'gte'|'is_null'|'is_not_null';
export type ExpressionCondition={input:ExpressionInput;op:ExpressionCompare;value?:ExpressionScalar};
export type ExpressionValue=number|Rgba;
export type RulePredicate=
 |{kind:'condition';condition:ExpressionCondition}
 |{kind:'all'|'any';children:RulePredicate[]}
 |{kind:'not';child:RulePredicate};
export type PaintRule<T extends ExpressionValue=ExpressionValue>={min_zoom:number;max_zoom:number;predicate:RulePredicate;stop:boolean;value:T};
export const rulePredicateDepth=4,rulePredicateNodes=32;
export type StyleExpression<T extends ExpressionValue=ExpressionValue>=
 |{op:'literal';value:T}
 |{op:'case';branches:{mode:'all'|'any';conditions:ExpressionCondition[];value:T}[];fallback:T}
 |{op:'rules';rules:PaintRule<T>[];fallback:T}
 |{op:'match';input:ExpressionInput;branches:{key:ExpressionScalar;value:T}[];fallback:T}
 |{op:'step'|'interpolate';input:ExpressionInput;stops:{at:number;value:T}[];fallback:T};
export type StyleExpressions={fill?:StyleExpression<Rgba>;stroke?:StyleExpression<Rgba>;point?:StyleExpression<Rgba>;width?:StyleExpression<number>;radius?:StyleExpression<number>;opacity?:StyleExpression<number>};
export type ExpressionProperty=keyof StyleExpressions;
export const expressionProperties:ExpressionProperty[]=['fill','stroke','point','width','radius','opacity'];
export const expressionLimit=16,conditionLimit=8,totalExpressionLimit=128;
export const expressionPropertyLabels:Record<ExpressionProperty,string>={fill:'Заливка',stroke:'Контур',point:'Маркер',width:'Толщина, px',radius:'Радиус, px',opacity:'Непрозрачность объекта'};
export const expressionOps:StyleExpression['op'][]=['literal','case','rules','match','step','interpolate'];
export const expressionOpLabels:Record<StyleExpression['op'],string>={literal:'Постоянное значение',case:'По условиям (case)',rules:'Дерево правил (IF / ELSE)',match:'По значениям (match)',step:'Ступенчатая шкала (step)',interpolate:'Плавная шкала (interpolate)'};
const own=(o:object,k:string)=>Object.prototype.hasOwnProperty.call(o,k);
const record=(o:unknown,keys:string[]):o is Record<string,unknown>=>!!o&&typeof o==='object'&&!Array.isArray(o)&&Object.keys(o).every(k=>keys.includes(k));
const text=(v:unknown,empty=false):v is string=>typeof v==='string'&&(empty||v.trim().length>0)&&new TextEncoder().encode(v).length<=128&&!/[\u0000-\u001f\u007f-\u009f]/.test(v);
const number=(v:unknown):v is number=>typeof v==='number'&&Number.isFinite(v)&&Math.abs(v)<=1e12;
const color=(v:unknown):v is Rgba=>Array.isArray(v)&&v.length===4&&v.every(n=>number(n)&&n>=0&&n<=1);
export const colorProperty=(p:ExpressionProperty):boolean=>p==='fill'||p==='stroke'||p==='point';
export const expressionScalar=(v:unknown):v is ExpressionScalar=>v===null||typeof v==='boolean'||number(v)||text(v,true);
export const fieldFormat=(v:unknown):v is FieldFormat=>['number','string','boolean'].includes(v as string);
export const fieldPath=(v:unknown):v is string=>text(v)&&v.split('.').length<=4&&v.split('.').every(p=>p.trim().length>0&&new TextEncoder().encode(p).length<=64&&/^[\p{L}\p{N}_: -]+$/u.test(p));
export const expressionInput=(v:unknown):v is ExpressionInput=>record(v,['kind','field','format','json_path'])&&(
 v.kind==='zoom'&&Object.keys(v).length===1||
 v.kind==='field'&&record(v,['kind','field'])&&fieldPath(v.field)||
 v.kind==='parsed_field'&&fieldPath(v.field)&&fieldFormat(v.format)&&(!own(v,'json_path')||fieldPath(v.json_path)));
export function normalizeFeatureFilter(v:unknown):FeatureFilter|null{
 return record(v,['mode','conditions'])&&['all','any'].includes(v.mode as string)&&Array.isArray(v.conditions)&&v.conditions.length>=1&&v.conditions.length<=conditionLimit&&v.conditions.every(expressionCondition)?structuredClone(v) as FeatureFilter:null;
}

const compares:ExpressionCompare[]=['eq','ne','lt','lte','gt','gte','is_null','is_not_null'];
export function expressionCondition(v:unknown):v is ExpressionCondition{
 if(!record(v,['input','op','value'])||!expressionInput(v.input)||!compares.includes(v.op as ExpressionCompare))return false;
 if(v.op==='is_null'||v.op==='is_not_null')return !own(v,'value');
 if(['lt','lte','gt','gte'].includes(v.op as string))return number(v.value)||(typeof v.value==='string'&&numeric(v.value)!==undefined&&Math.abs(numeric(v.value)!)<=1e12);
 return own(v,'value')&&expressionScalar(v.value);
}
export function rulePredicateCount(v:unknown,depth=1):number|null{
 if(depth>rulePredicateDepth||!record(v,['kind','condition','children','child']))return null;
 if(v.kind==='condition')return record(v,['kind','condition'])&&expressionCondition(v.condition)?1:null;
 if(v.kind==='not'){if(!record(v,['kind','child']))return null;const n=rulePredicateCount(v.child,depth+1);return n!==null&&n<rulePredicateNodes?n+1:null;}
 if((v.kind!=='all'&&v.kind!=='any')||!record(v,['kind','children'])||!Array.isArray(v.children)||v.children.length<1||v.children.length>conditionLimit)return null;
 let count=1;for(const child of v.children){const n=rulePredicateCount(child,depth+1);if(n===null||(count+=n)>rulePredicateNodes)return null;}return count;
}
const ruleZoom=(v:unknown):v is number=>number(v)&&Number.isInteger(v)&&v>=0&&v<=22;
export function normalizeStyleExpressions(v:unknown):StyleExpressions|null{
 if(!record(v,expressionProperties)||Object.keys(v).length===0)return null;
 const output:Partial<Record<ExpressionProperty,StyleExpression>>={};let total=0;
 for(const p of expressionProperties){
  if(!own(v,p))continue;
  const e=v[p],valid=(value:unknown):value is ExpressionValue=>colorProperty(p)?color(value):number(value)&&value>=0&&value<=(p==='opacity'?1:64);
  if(!record(e,['op','value','input','branches','rules','stops','fallback']))return null;
  if(e.op==='literal'){
   if(!record(e,['op','value'])||!valid(e.value))return null;
  }else if(e.op==='case'){
   if(!record(e,['op','branches','fallback'])||!valid(e.fallback)||!Array.isArray(e.branches)||e.branches.length<1||e.branches.length>expressionLimit||!e.branches.every(b=>record(b,['mode','conditions','value'])&&['all','any'].includes(b.mode as string)&&Array.isArray(b.conditions)&&b.conditions.length>=1&&b.conditions.length<=conditionLimit&&b.conditions.every(expressionCondition)&&valid(b.value)))return null;
  }else if(e.op==='rules'){
   if(!record(e,['op','rules','fallback'])||!valid(e.fallback)||!Array.isArray(e.rules)||e.rules.length<1||e.rules.length>expressionLimit||!e.rules.every(r=>record(r,['min_zoom','max_zoom','predicate','stop','value'])&&ruleZoom(r.min_zoom)&&ruleZoom(r.max_zoom)&&r.min_zoom<=r.max_zoom&&typeof r.stop==='boolean'&&rulePredicateCount(r.predicate)!==null&&valid(r.value)))return null;
  }else if(e.op==='match'){
   if(!record(e,['op','input','branches','fallback'])||!expressionInput(e.input)||!valid(e.fallback)||!Array.isArray(e.branches)||e.branches.length<1||e.branches.length>expressionLimit||!e.branches.every(b=>record(b,['key','value'])&&expressionScalar(b.key)&&valid(b.value))||new Set(e.branches.map(b=>JSON.stringify(b.key))).size!==e.branches.length)return null;
  }else if(e.op==='step'||e.op==='interpolate'){
   if(!record(e,['op','input','stops','fallback'])||!expressionInput(e.input)||!valid(e.fallback)||!Array.isArray(e.stops)||e.stops.length<(e.op==='interpolate'?2:1)||e.stops.length>expressionLimit||!e.stops.every((stop,i,all)=>record(stop,['at','value'])&&number(stop.at)&&valid(stop.value)&&(i===0||stop.at>all[i-1].at)))return null;
  }else return null;
  const expression=structuredClone(e) as StyleExpression;total+=expression.op==='literal'?1:expression.op==='case'?expression.branches.reduce((n,b)=>n+1+b.conditions.length,0):expression.op==='rules'?expression.rules.reduce((n,r)=>n+1+rulePredicateCount(r.predicate)!,0):expression.op==='match'?expression.branches.length:expression.stops.length;if(total>totalExpressionLimit)return null;output[p]=expression;
 }
 return output as StyleExpressions;
}
/** Incompatible advanced features are deliberately not silently discarded. */
export function expressionConflicts(s:Style):string[]{
 const fields:[unknown,string][]=[[s.polygon_fills,'Компоненты заливки'],[s.symbol_passes,'Проходы символов'],[s.symbol?.components?.length,'Составной знак'],[s.feature_fill,'Категориальная заливка'],[s.pattern,'Узор'],[s.spatial_mask,'Пространственная маска'],[s.hatch,'Штриховка полигона'],[s.casing,'Обводка линии'],[s.line_options,'Расширенные настройки линий'],[s.road_attributes||s.road_options,'Стиль по дорожным атрибутам'],[s.building_aggregation||s.generalization?.aggregate_buildings,'Группировка полигонов'],[s.point_asset,'Изображение знака'],[s.civil_symbols,'Автоматический символ по классу']];
 return fields.filter(([value])=>!!value).map(([,label])=>label);
}
export function hasExpressions(s:Style):boolean{return !!s.expressions&&Object.keys(s.expressions).length>0;}
export function validExpressionStyle(s:Style):boolean{return !s.expressions||normalizeStyleExpressions(s.expressions)!==null&&(!hasExpressions(s)||expressionConflicts(s).length===0);}
export function defaultExpressionValue(s:Style,p:ExpressionProperty):ExpressionValue{return p==='opacity'?1:structuredClone(s[p]);}
function property(props:Record<string,unknown>,field:string):unknown{
 if(own(props,field))return props[field];
 let current:unknown=props;
 for(const part of field.split('.')){if(!current||typeof current!=='object'||Array.isArray(current)||!own(current,part))return undefined;current=(current as Record<string,unknown>)[part];}
 return current;
}
function inputValue(input:ExpressionInput,props:Record<string,unknown>,zoom:number):unknown{
 if(input.kind==='zoom')return zoom;
 let v=property(props,input.field);
 if(input.kind==='field')return v;
 if(input.json_path){
  if(typeof v==='string'&&new TextEncoder().encode(v).length<=4096){try{v=JSON.parse(v);}catch{return null;}}
  if(!v||typeof v!=='object'||Array.isArray(v))return null;
  v=property(v as Record<string,unknown>,input.json_path);
 }
 if(input.format==='number')return numeric(v)??null;
 if(input.format==='string'){
  if(typeof v==='string'&&new TextEncoder().encode(v).length<=4096&&!/[\u0000-\u001f\u007f-\u009f]/.test(v))return v;
  if(typeof v==='number'&&Number.isFinite(v)||typeof v==='boolean')return String(v);
  return null;
 }
 if(typeof v==='boolean')return v;
 if(v===0||v===1)return v===1;
 if(typeof v==='string'&&new TextEncoder().encode(v).length<=16&&!/[\u0000-\u001f\u007f-\u009f]/.test(v)){
  const s=v.trim().toLowerCase();if(['true','yes','1'].includes(s))return true;if(['false','no','0'].includes(s))return false;
 }
 return null;
}

function numeric(v:unknown):number|undefined {if(typeof v==='number')return Number.isFinite(v)?v:undefined;if(typeof v==='string'&&new TextEncoder().encode(v).length<=64&&!/[\u0000-\u001f\u007f-\u009f]/.test(v)&&v.trim()&&/^[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$/.test(v.trim())){const n=Number(v);return Number.isFinite(n)?n:undefined;}return undefined;}
function matches(c:ExpressionCondition,props:Record<string,unknown>,zoom:number){
 const value=inputValue(c.input,props,zoom);
 if(c.op==='is_null')return value===null||value===undefined;
 if(c.op==='is_not_null')return value!==null&&value!==undefined;
 if(value===undefined||value!==null&&typeof value==='object')return false;
 if(c.op==='eq'||c.op==='ne')return (value===c.value)===(c.op==='eq');
 const n=numeric(value),k=numeric(c.value);if(n===undefined||k===undefined)return false;
 return c.op==='lt'?n<k:c.op==='lte'?n<=k:c.op==='gt'?n>k:n>=k;
}
function predicateMatches(p:RulePredicate,props:Record<string,unknown>,zoom:number):boolean{
 switch(p.kind){
  case 'condition':return matches(p.condition,props,zoom);
  case 'all':return p.children.every(v=>predicateMatches(v,props,zoom));
  case 'any':return p.children.some(v=>predicateMatches(v,props,zoom));
  case 'not':return !predicateMatches(p.child,props,zoom);
 }
}
export function predicateUsesOnlyZoom(p:RulePredicate):boolean{
 if(p.kind==='condition')return p.condition.input.kind==='zoom';
 if(p.kind==='not')return predicateUsesOnlyZoom(p.child);
 return p.children.every(predicateUsesOnlyZoom);
}
function mix<T extends ExpressionValue>(a:T,b:T,t:number):T{return (typeof a==='number'&&typeof b==='number'?a+(b-a)*t:(a as Rgba).map((x,i)=>x+((b as Rgba)[i]-x)*t)) as T;}
/** For UI legend examples only; actual map pixels always come from native. */
export function evaluateExpression<T extends ExpressionValue>(e:StyleExpression<T>,props:Record<string,unknown>,zoom:number):T{
 if(e.op==='literal')return e.value;
 if(e.op==='case'){for(const b of e.branches)if(b.mode==='all'?b.conditions.every(c=>matches(c,props,zoom)):b.conditions.some(c=>matches(c,props,zoom)))return b.value;return e.fallback;}
 if(e.op==='rules'){let result=e.fallback;for(const r of e.rules)if(zoom>=r.min_zoom&&zoom<=r.max_zoom&&predicateMatches(r.predicate,props,zoom)){result=r.value;if(r.stop)break;}return result;}
 const value=inputValue(e.input,props,zoom);
 if(e.op==='match')return e.branches.find(b=>value===b.key)?.value??e.fallback;
 const n=numeric(value);if(n===undefined)return e.fallback;
 if(e.op==='step'){let result=e.fallback;for(const stop of e.stops){if(n<stop.at)break;result=stop.value;}return result;}
 const first=e.stops[0],last=e.stops[e.stops.length-1];if(n<=first.at)return first.value;if(n>=last.at)return last.value;
 for(let i=1;i<e.stops.length;i++){const a=e.stops[i-1],b=e.stops[i];if(n<=b.at)return mix(a.value,b.value,(n-a.at)/(b.at-a.at));}return e.fallback;
}
export function expressionUsesOnlyZoom(e:StyleExpression):boolean{return e.op==='literal'||(e.op==='case'?e.branches.every(b=>b.conditions.every(c=>c.input.kind==='zoom')):e.op==='rules'?e.rules.every(r=>predicateUsesOnlyZoom(r.predicate)):e.input.kind==='zoom');}
