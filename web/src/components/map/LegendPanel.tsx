import {useTranslation} from '../../i18n';
import {Layers3,ExternalLink} from 'lucide-react';
import {useState,useId} from 'react';
const patternUrl=(id:string)=>'/patterns/'+encodeURIComponent(id);
import type {Layer,Rgba} from '../../domain/types';
import {layerAtZoom} from '../../domain';
import {PolygonFillSwatch} from '../styles/PolygonFillOptions';
import {hasSymbolPasses} from '../../domain/style/symbolPassDomain';
import {expressionPropertyLabels,expressionOpLabels,expressionUsesOnlyZoom,evaluateExpression,hasExpressions,type ExpressionValue,type ExpressionInput,type ExpressionCondition,type ExpressionProperty,type StyleExpression,type RulePredicate} from '../../domain/style/styleExpressionDomain';
const rgba=(v:Rgba)=>'rgba('+v.slice(0,3).map(n=>Math.round(n*255)).join(',')+','+v[3]+')';
function AssetSample({prefix,id,alt,opacity=1,angle=0}:{prefix:string;id:string;alt:string;opacity?:number;angle?:number}){
 const [failed,setFailed]=useState(false);
 if(failed||!/^[a-f0-9]{64}$/.test(id))return <span className="legend-no-sample">{alt}</span>;
 return <img src={prefix+patternUrl(id)} width={24} height={24} alt={alt} style={{opacity,transform:angle?'rotate('+angle+'deg)':undefined}} onError={()=>setFailed(true)}/>;
}
function Sample({layer,prefix}:{layer:Layer;prefix:string}){
 const {t}=useTranslation();
 const patternId=useId(),s=layer.override??layer.style,type=layer.geometry_type?.toLowerCase()??'';
 if(!s)return <span className="legend-no-sample">{layer.kind==='hillshade'?t("Рельеф"):t("Растр")}</span>;
 if(s.polygon_fills&&(!type||type.includes('polygon')))return <PolygonFillSwatch fills={s.polygon_fills}/>;
 if(s.point_asset)return <AssetSample key={s.point_asset.asset_id} prefix={prefix} id={s.point_asset.asset_id} alt={t("Знак")} opacity={s.point_asset.opacity} angle={s.point_asset.angle}/>;
 if(s.civil_symbols)return <span className="legend-no-sample">{t("По классу")}</span>;
 if(s.pattern)return <AssetSample key={s.pattern.asset_id} prefix={prefix} id={s.pattern.asset_id} alt={t("Узор")} opacity={s.pattern.opacity} angle={s.pattern.angle}/>;
 if(s.feature_fill&&Object.keys(s.feature_fill.categories).length>0){
  const entries=Object.entries(s.feature_fill.categories);
  return <div className="legend-class-colors">{entries.slice(0,4).map(([name,color])=><i key={name} title={name} style={{background:rgba(color)}}/>)}{entries.length>4&&<small>+{entries.length-4}</small>}</div>;
 }
 const point=type.includes('point'),line=type.includes('line')||s.fill[3]===0&&s.stroke[3]>0;
 const stroke=rgba(s.stroke),fill=rgba(s.fill),mark=rgba(s.point);
 const width=Math.max(0,Math.min(s.width,8)),radius=Math.max(0,Math.min(s.radius,9));
 const outline=s.point_outline?rgba(s.point_outline.color):'none',outlineWidth=s.point_outline?Math.min(s.point_outline.width,4):0;
 if(point&&radius===0||line&&width===0&&!s.casing||!point&&!line&&!s.hatch&&s.fill[3]===0&&s.stroke[3]===0)return <span className="legend-no-sample">{t("Без знака")}</span>;
 return <svg viewBox="0 0 56 34" width="56" height="34" aria-label={t("Образец оформления")}>
 {point?<g fill={mark} stroke={outline} strokeWidth={outlineWidth}>{s.symbol?.shape==='square'?<rect x={28-radius} y={17-radius} width={radius*2} height={radius*2}/>:s.symbol?.shape==='triangle'?<path d={`M28 ${17-radius} L${28+radius} ${17+radius} L${28-radius} ${17+radius} Z`}/>:s.symbol?.shape==='diamond'?<path d={`M28 ${17-radius} L${28+radius} 17 L28 ${17+radius} L${28-radius} 17 Z`}/>:<circle cx="28" cy="17" r={radius}/>}</g>:line?<g fill="none" strokeLinecap="round">{s.casing&&<path d="M5 24 L50 10" stroke={rgba(s.casing.color)} strokeWidth={Math.min(11,s.casing.width)}/>}<path d="M5 24 L50 10" stroke={stroke} strokeWidth={width} strokeDasharray={s.dash?.map(n=>Math.min(n,14)).join(' ')}/></g>:<g><rect x="7" y="6" width="42" height="22" rx="1" fill={fill} stroke={stroke} strokeWidth={Math.min(width,3)} strokeDasharray={s.dash?.map(n=>Math.min(n,14)).join(' ')}/>{s.hatch&&<><defs><pattern id={patternId} patternUnits="userSpaceOnUse" width={Math.max(2,Math.min(s.hatch.spacing,24))} height={Math.max(2,Math.min(s.hatch.spacing,24))} patternTransform={'rotate('+s.hatch.angle+')'}><path d="M0 0 V24" stroke={rgba(s.hatch.color)} strokeWidth={Math.min(s.hatch.width,4)}/></pattern></defs><rect x="7" y="6" width="42" height="22" rx="1" fill={'url(#'+patternId+')'}/></>}</g>}
 </svg>;
}
const scalarLabel=(value:unknown)=>typeof value==='string'?JSON.stringify(value):value===null?'NULL':String(value);
function RuleSymbol({property,value}:{property:ExpressionProperty;value:ExpressionValue}){
 if(Array.isArray(value))return <i className="legend-rule-color" style={{background:rgba(value)}}/>;
 return <span className="legend-rule-number">{property==='opacity'?Math.round(value*100)+'%':Number(value.toFixed(2))+' px'}</span>;
}
function RuleLegend({layer,zoom}:{layer:Layer;zoom:number}){
 const {t}=useTranslation(),style=layer.override??layer.style;
 const input=(i:ExpressionInput)=>i.kind==='zoom'?'z':i.field;
 const condition=(c:ExpressionCondition)=>input(c.input)+' '+({eq:'=',ne:'≠',lt:'<',lte:'≤',gt:'>',gte:'≥',is_null:'NULL',is_not_null:'NOT NULL'}[c.op])+('value' in c?' '+scalarLabel(c.value):'');
 const predicate=(p:RulePredicate):string=>p.kind==='condition'?condition(p.condition):p.kind==='not'?'NOT ('+predicate(p.child)+')':'('+p.children.map(predicate).join(p.kind==='all'?' AND ':' OR ')+')';
 if(!style?.expressions)return null;
 return <div className="legend-rules">{Object.entries(style.expressions).map(([key,expr])=>{
  const p=key as ExpressionProperty,e=expr as StyleExpression;
  const rows:{label:string;value:ExpressionValue}[]=e.op==='literal'?[{label:t("Постоянное значение"),value:e.value}]:e.op==='case'?e.branches.map(b=>({label:b.conditions.map(condition).join(' '+(b.mode==='all'?t("И"):t("ИЛИ"))+' '),value:b.value})):e.op==='rules'?e.rules.filter(r=>zoom>=r.min_zoom&&zoom<=r.max_zoom).map(r=>({label:predicate(r.predicate)+' · z'+r.min_zoom+'–'+r.max_zoom+' · '+t(r.stop?'Остановить':'Продолжить'),value:r.value})):e.op==='match'?e.branches.map(b=>({label:input(e.input)+' = '+scalarLabel(b.key),value:b.value})):e.stops.map(stop=>({label:input(e.input)+(e.op==='step'?' ≥ ':' = ')+stop.at,value:stop.value}));
  if(e.op!=='literal')rows.push({label:t(e.op==='rules'?"Иначе (ELSE)":"Резервное значение"),value:e.fallback});
  return <section key={p}><strong>{t(expressionPropertyLabels[p])} · {t(expressionOpLabels[e.op])}</strong>
   {e.op!=='literal'&&expressionUsesOnlyZoom(e)&&<div className="legend-rule-entry"><RuleSymbol property={p} value={evaluateExpression(e,{},zoom)}/><b>z{zoom}</b></div>}
   {rows.map((row,i)=><div className="legend-rule-entry" key={i}><RuleSymbol property={p} value={row.value}/><span>{row.label}</span></div>)}
  </section>;
 })}</div>;
}
function PassLegend({layer,zoom}:{layer:Layer;zoom:number}){
 const {t}=useTranslation(),s=layer.override??layer.style,type=layer.geometry_type?.toLowerCase()??'';
 return <div className="legend-rules">{s?.symbol_passes?.filter(p=>zoom>=p.min_zoom&&zoom<=p.max_zoom).map((p,i)=><div className="legend-rule-entry" key={i}><svg viewBox="0 0 42 20" width="42" height="20" aria-label={t("Образец оформления")}>{type.includes('line')?<path d="M3 15 L39 5" stroke={rgba(p.stroke)} strokeWidth={Math.min(10,p.width)} strokeDasharray={p.dash?.map(n=>Math.min(n,14)).join(' ')}/>:<rect x="3" y="3" width="36" height="14" fill={rgba(p.fill)} stroke={rgba(p.stroke)} strokeWidth={Math.min(4,p.width)} strokeDasharray={p.dash?.map(n=>Math.min(n,14)).join(' ')}/>}</svg><span>{p.title} · z{p.min_zoom}–{p.max_zoom}{p.conditions.length>0?' · '+t("Условия")+': '+p.conditions.length:''}</span></div>)}</div>;
}
export function LegendPanel({layers,zoom,prefix}:{layers:Layer[];zoom:number;prefix:string}){
 const {t}=useTranslation();
 const visible=layers.filter(l=>l.visible&&l.opacity>0&&layerAtZoom(l,zoom)).reverse();
 return <section className="studio-legend" aria-label={t("Условные знаки")}>
  {!visible.length&&<p className="small muted">{t("На этом масштабе нет видимых слоёв.")}</p>}
  {visible.map(l=>{const style=l.override??l.style;return <div className="legend-row" key={l.id}>{style&&hasSymbolPasses(style)?<div className="legend-rule-layer"><strong>{l.title}</strong><PassLegend layer={l} zoom={zoom}/></div>:style&&hasExpressions(style)?<div className="legend-rule-layer"><strong>{l.title}</strong><RuleLegend layer={l} zoom={zoom}/></div>:<><div className="legend-sample" style={{opacity:l.opacity}}><Sample layer={l} prefix={prefix}/></div><strong>{l.title}</strong></>}</div>})}
  <p className="small muted">{t("Образцы стилей. Знаки по атрибутам и растры смотрите на карте.")}</p>
  <a href={prefix+'/legend'} target="_blank" rel="noreferrer" className="legend-link">{t("Легенда сервера")+" "}<ExternalLink size={13}/></a>
 </section>;
}
