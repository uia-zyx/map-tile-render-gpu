import {useTranslation} from "../../i18n";
import {ChevronUp,ChevronDown,Plus,Trash2} from 'lucide-react';
import {FILTER_MAX_DEPTH,FILTER_MAX_NODES,filterable,isComparisonOp,isNullOp,newCondition,operatorLabels,filterStats,moveFilterChild,type FilterColumn,type FilterDraft,type ComparisonOp} from '../../domain/data/filterDomain';

type Props={columns:FilterColumn[];value:FilterDraft;onChange:(value:FilterDraft)=>void;labelSuffix?:string;disabled?:boolean};
export function FilterTreeBuilder({columns,value,onChange,labelSuffix='',disabled=false}:Props){
 const {t,language,setLanguage}=useTranslation();
 const fields=filterable(columns),stat=filterStats(value);
 const room=(nodes:number,depth:number)=>!disabled&&fields.length>0&&stat.count+nodes<=FILTER_MAX_NODES&&depth<=FILTER_MAX_DEPTH;
 function render(node:FilterDraft,change:(node:FilterDraft)=>void,path:number[],remove?:()=>void,move?:{up:()=>void;down:()=>void;canUp:boolean;canDown:boolean}){
  const depth=path.length+1,serial=path.map(i=>i+1).join('.'),suffix=serial?' '+serial:'';
  const label=(title:string)=>title+labelSuffix+suffix;
  const actions=(remove||move)&&<div className="filter-tree-actions">
    {move&&<><button type="button" className="secondary" disabled={disabled||!move.canUp} aria-label={t("Условие выше")+suffix} onClick={move.up}><ChevronUp size={15}/></button><button type="button" className="secondary" disabled={disabled||!move.canDown} aria-label={t("Условие ниже")+suffix} onClick={move.down}><ChevronDown size={15}/></button></>}
    {remove&&<button type="button" className="secondary" disabled={disabled} aria-label={t("Удалить условие")+suffix} onClick={remove}><Trash2 size={14}/></button>}
  </div>;
  if(node.kind==='group'){
   const update=(index:number,child:FilterDraft)=>change({...node,children:node.children.map((c,i)=>i===index?child:c)});
   return <fieldset className="filter-tree-group" key={path.join('.')} disabled={disabled}>
    <legend>{node.mode==="and"?t("И · все условия"):t("ИЛИ · любое условие")}</legend>
    <div className="filter-tree-head"><label className="field">{t("Логика")}<select aria-label={t("Логика группы")+suffix} value={node.mode} onChange={e=>change({...node,mode:e.target.value==='or'?'or':'and'})}><option value="and">{t("Все условия (И)")}</option><option value="or">{t("Любое условие (ИЛИ)")}</option></select></label>{actions}</div>
    {node.children.map((child,i)=><div className="filter-node-branch" key={i}>{i>0&&<div className="filter-node-connector"><span>{node.mode==="and"?t("И"):t("ИЛИ")}</span></div>}{render(child,next=>update(i,next),[...path,i],node.children.length>1?()=>change({...node,children:node.children.filter((_,k)=>k!==i)}):undefined,{up:()=>change(moveFilterChild(node,i,-1)),down:()=>change(moveFilterChild(node,i,1)),canUp:i>0,canDown:i<node.children.length-1})}</div>)}
    <div className="field-grid"><button type="button" className="secondary" aria-label={t("Добавить условие")+suffix} disabled={!room(1,depth+1)} onClick={()=>change({...node,children:[...node.children,newCondition(fields)]})}><Plus size={14}/> {t("Условие")}</button><button type="button" className="secondary" aria-label={t("Добавить группу условий")+suffix} disabled={!room(2,depth+2)} onClick={()=>change({...node,children:[...node.children,{kind:'group',mode:'and',children:[newCondition(fields)]}]})}><Plus size={14}/> {t("Группа")}</button></div>
   </fieldset>;
  }
  const field=fields.find(f=>f.name===node.column),ops=field?.operators.filter(isComparisonOp)??[];
  return <div className="filter-tree-condition" key={path.join('.')}>
    {actions}
    <label className="field filter-column">{t("Поле")}<select disabled={disabled} aria-label={label(t("Атрибут"))} value={node.column} onChange={e=>{const f=fields.find(c=>c.name===e.target.value);if(f)change({...node,column:f.name,op:f.operators.find(isComparisonOp)??'eq',input:''});}}>
      {!fields.some(f=>f.name===node.column)&&<option value={node.column}>{node.column?t("Недоступно: ")+node.column:t("Выберите атрибут")}</option>}
      {fields.map(f=><option key={f.name} value={f.name}>{f.name} · {({integer:t("целое"),number:t("число"),boolean:t("да/нет"),text:t("текст"),uuid:"ID"} as Record<string,string>)[f.kind]??f.kind}</option>)}
    </select></label>
    <label className="field filter-operator">{t("Оператор")}<select disabled={disabled||!field} aria-label={label(t("Оператор"))} value={node.op} onChange={e=>change({...node,op:e.target.value as ComparisonOp})}>
      {!ops.includes(node.op)&&<option value={node.op}>{t("Недоступно:")} {t(operatorLabels[node.op])}</option>}
      {ops.map(op=><option key={op} value={op}>{t(operatorLabels[op])}</option>)}
    </select></label>
    {!isNullOp(node.op)&&<label className="field filter-value">{t("Значение")}{field?.kind==='boolean'?<select disabled={disabled} aria-label={label(t("Значение"))} value={node.input} onChange={e=>change({...node,input:e.target.value})}><option value="">{t("Выберите")}</option><option value="true">{t("Да")}</option><option value="false">{t("Нет")}</option></select>:<input disabled={disabled} aria-label={label(t("Значение"))} value={node.input} inputMode={field?.kind==='integer'?'numeric':field?.kind==='number'?'decimal':'text'} maxLength={512} onChange={e=>change({...node,input:e.target.value})}/>}</label>}
    {!path.length&&<div className="field-grid"><button type="button" className="secondary" aria-label={t("Добавить условие")} disabled={!room(2,depth+1)} onClick={()=>change({kind:'group',mode:'and',children:[node,newCondition(fields)]})}><Plus size={14}/> {t("Условие")}</button><button type="button" className="secondary" aria-label={t("Добавить группу условий")} disabled={!room(3,depth+2)} onClick={()=>change({kind:'group',mode:'and',children:[node,{kind:'group',mode:'and',children:[newCondition(fields)]}]})}><Plus size={14}/> {t("Группа")}</button></div>}
  </div>;
 }
 return <div className="filter-tree">{render(value,onChange,[])}</div>;
}
