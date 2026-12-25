import {useTranslation} from '../i18n';
import {Layers3,ExternalLink} from 'lucide-react';
import {useState,useId} from 'react';
const patternUrl=(id:string)=>'/patterns/'+encodeURIComponent(id);
import type {Layer,Rgba} from '../types';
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
export function LegendPanel({layers,zoom,prefix}:{layers:Layer[];zoom:number;prefix:string}){
 const {t}=useTranslation();
 const visible=layers.filter(l=>l.visible&&l.opacity>0&&zoom>=l.min_zoom&&zoom<=l.max_zoom).reverse();
 return <section className="studio-legend" aria-label={t("Условные знаки")}>
  {!visible.length&&<p className="small muted">{t("На этом масштабе нет видимых слоёв.")}</p>}
  {visible.map(l=><div className="legend-row" key={l.id}><div className="legend-sample" style={{opacity:l.opacity}}><Sample layer={l} prefix={prefix}/></div><strong>{l.title}</strong></div>)}
  <p className="small muted">{t("Образцы стилей. Знаки по атрибутам и растры смотрите на карте.")}</p>
  <a href={prefix+'/legend'} target="_blank" rel="noreferrer" className="legend-link">{t("Легенда сервера")+" "}<ExternalLink size={13}/></a>
 </section>;
}
