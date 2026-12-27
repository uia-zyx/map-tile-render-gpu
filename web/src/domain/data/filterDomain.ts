import {translate} from "../../i18n";
/** Visual typed filters mirror catalog::FilterExpr. No SQL fragments or raw
 * operators can enter requests. Stored unknown trees are never replaced silently. */
export type FilterColumn={name:string;kind:'integer'|'number'|'boolean'|'text'|'uuid'|'geometry'|'unsupported';operators:string[];pg_type?:string;nullable?:boolean};
export type ComparisonOp='eq'|'ne'|'lt'|'lte'|'gt'|'gte'|'is_null'|'is_not_null';
export type FilterScalar=string|number|boolean;
export type TypedFilter={op:'and'|'or';children:TypedFilter[]}|{op:ComparisonOp;column:string;value?:FilterScalar};
export type FilterDraft={kind:'group';mode:'and'|'or';children:FilterDraft[]}|{kind:'condition';column:string;op:ComparisonOp;input:string};
export const FILTER_MAX_DEPTH=8,FILTER_MAX_NODES=64;
export const operatorLabels:Record<ComparisonOp,string>={eq:'Равно',ne:'Не равно',lt:'Меньше',lte:'Меньше или равно',gt:'Больше',gte:'Больше или равно',is_null:'Пусто (NULL)',is_not_null:'Не пусто (NULL)'};
const own=(o:object,k:string)=>Object.prototype.hasOwnProperty.call(o,k);
export function isComparisonOp(v:unknown):v is ComparisonOp{return typeof v==='string'&&own(operatorLabels,v);}
export const isNullOp=(op:ComparisonOp)=>op==='is_null'||op==='is_not_null';
const scalar=(v:unknown):v is FilterScalar=>typeof v==='string'||typeof v==='boolean'||typeof v==='number'&&Number.isFinite(v);
const identifier=(s:string)=>/^[a-zA-Z_][a-zA-Z0-9_]{0,62}$/.test(s);
export const filterable=(columns:FilterColumn[])=>columns.filter(c=>!['geometry','unsupported'].includes(c.kind)&&identifier(c.name)&&Array.isArray(c.operators)&&c.operators.some(isComparisonOp));
export const previewable=(columns:FilterColumn[])=>filterable(columns).filter(c=>!['geometry','unsupported'].includes(c.kind));
export function newCondition(columns:FilterColumn[]):FilterDraft{
 const first=filterable(columns)[0];
 return {kind:'condition',column:first?.name??'',op:first?.operators.find(isComparisonOp)??'eq',input:''};
}
export function filterStats(draft:FilterDraft):{count:number;depth:number}{
 if(draft.kind==='condition')return {count:1,depth:1};
 return draft.children.reduce((s,c)=>{const a=filterStats(c);return {count:s.count+a.count,depth:Math.max(s.depth,1+a.depth)};},{count:1,depth:1});
}
/** Restore the actual saved tree; invalid/unknown shapes require explicit user
 * action, rather than replacing them with a default leaf. */
export function restoreFilter(raw:unknown):FilterDraft{
 let count=0;
 function read(v:unknown,depth:number):FilterDraft{
  if(!v||typeof v!=='object'||Array.isArray(v)||depth>FILTER_MAX_DEPTH||++count>FILTER_MAX_NODES)throw Error('Сохранённое условие невозможно открыть в редакторе.');
  const o=v as Record<string,unknown>,op=o.op;
  if(op==='and'||op==='or'){
   if(!Array.isArray(o.children)||!o.children.length||Object.keys(o).some(k=>k!=='op'&&k!=='children'))throw Error('Неизвестная структура группы условий.');
   return {kind:'group',mode:op,children:o.children.map(c=>read(c,depth+1))};
  }
  if(!isComparisonOp(op)||typeof o.column!=='string'||!identifier(o.column)||Object.keys(o).some(k=>!['op','column','value'].includes(k)))throw Error('Неизвестное сохранённое условие.');
  if(isNullOp(op)){
   if(own(o,'value'))throw Error('Неизвестное сохранённое условие NULL.');
   return {kind:'condition',column:o.column,op,input:''};
  }
  if(!scalar(o.value)||typeof o.value==='number'&&Number.isInteger(o.value)&&!Number.isSafeInteger(o.value))throw Error('Сохранённое значение нельзя безопасно редактировать.');
  return {kind:'condition',column:o.column,op,input:String(o.value)};
 }
 return read(raw,1);
}
export function buildFilter(draft:FilterDraft,columns:FilterColumn[]):TypedFilter{
 const stat=filterStats(draft);
 if(stat.count>FILTER_MAX_NODES||stat.depth>FILTER_MAX_DEPTH)throw Error('Лимит: 64 условия и группы, 8 уровней.');
 function build(d:FilterDraft):TypedFilter{
  if(d.kind==='group'){
   if(!d.children.length)throw Error('Добавьте условие в группу.');
   return {op:d.mode,children:d.children.map(build)};
  }
  const column=filterable(columns).find(c=>c.name===d.column);
  if(!column)throw Error('Выберите доступный атрибут.');
  if(!column.operators.includes(d.op)||!isComparisonOp(d.op))throw Error('Оператор не подходит для выбранного атрибута.');
  if(isNullOp(d.op))return {op:d.op,column:d.column};
  let value:FilterScalar=d.input;
  if(column.kind==='integer'||column.kind==='number'){
   const raw=d.input.trim();
   if(!/^[+-]?(?:[0-9]+(?:[.][0-9]*)?|[.][0-9]+)(?:[eE][+-]?[0-9]+)?$/.test(raw)||!Number.isFinite(Number(raw))||column.kind==='integer'&&!Number.isSafeInteger(Number(raw)))throw Error(column.kind==='integer'?'Введите корректное целое число.':'Введите корректное число.');
   value=Number(raw);
  }else if(column.kind==='boolean'){
   if(d.input!=='true'&&d.input!=='false')throw Error('Выберите «Да» или «Нет».');
   value=d.input==='true';
  }else if(column.kind==='uuid'){
   if(!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(d.input))throw Error('Введите UUID в стандартном формате.');
  }else if(column.kind!=='text')throw Error('Тип атрибута не поддерживает условия.');
  if(typeof value==='string'&&(new TextEncoder().encode(value).length>512||value.includes('\0')))throw Error('Значение должно быть не длиннее 512 байт, без NUL.');
  return {op:d.op,column:d.column,value};
 }
 return build(draft);
}
export function filterError(draft:FilterDraft,columns:FilterColumn[]):string{
 try{buildFilter(draft,columns);return '';}catch(e){return e instanceof Error?e.message:'Проверьте условия.';}
}
/** Move a direct child in its group, never flatten nested boolean expressions. */
export function moveFilterChild(group:Extract<FilterDraft,{kind:'group'}>,index:number,delta:number):FilterDraft{
 const to=index+delta;
 if(![-1,1].includes(delta)||index<0||index>=group.children.length||to<0||to>=group.children.length)return group;
 const children=[...group.children];[children[index],children[to]]=[children[to],children[index]];
 return {...group,children};
}
export function filterSummary(raw:unknown):string{
 try{const d=restoreFilter(raw);function format(n:FilterDraft):string{
  if(n.kind==='group')return '('+n.children.map(format).join(n.mode==='and'?translate(' И '):translate(' ИЛИ '))+')';
  return n.column+' '+translate(operatorLabels[n.op])+(isNullOp(n.op)?'':' «'+n.input+'»');
 }return format(d);}catch{return translate('Сохранённое сложное условие (сохранено без изменений).');}
}
