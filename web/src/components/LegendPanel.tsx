import {Layers3,ExternalLink} from 'lucide-react';
import type {Layer,Rgba} from '../types';
const rgba=(v:Rgba)=>'rgba('+v.slice(0,3).map(n=>Math.round(n*255)).join(',')+','+v[3]+')';
export function LegendPanel({layers,zoom,prefix}:{layers:Layer[];zoom:number;prefix:string}){
 const visible=layers.filter(l=>l.visible&&l.opacity>0&&zoom>=l.min_zoom&&zoom<=l.max_zoom).reverse();
 return <div className="export-pane">
  <div className="section-title"><Layers3 size={18}/> Легенда карты · z{zoom}</div>
  <p className="small muted">Видимые слои в порядке от верхнего к нижнему. Образцы отражают текущие настройки; сложные условные знаки и подписи показываются в самой карте.</p>
  {!visible.length&&<p className="small muted">Нет видимых слоёв на этом масштабе.</p>}
  {visible.map(l=>{const s=l.override??l.style;const type=l.geometry_type?.toLowerCase()??'';const line=type.includes('line')||!!s&&s.fill[3]===0&&s.stroke[3]>0;const pt=type.includes('point');return <div className="legend-row" key={l.id}>
   <div className="legend-sample" style={{opacity:l.opacity}}>{s?pt?<span style={{background:rgba(s.point),height:Math.max(3,Math.min(16,s.radius*2)),width:Math.max(3,Math.min(16,s.radius*2)),borderRadius:s.symbol?.shape==='square'?0:'50%'}}/>:line?<span style={{height:Math.max(1,Math.min(s.width,8)),width:'86%',background:rgba(s.stroke),border:s.casing?'1px solid '+rgba(s.casing.color):undefined}}/>:<span style={{width:'86%',height:'72%',background:rgba(s.fill),border:'1px solid '+rgba(s.stroke)}}/>:<span className={l.kind==='hillshade'?'legend-shade':'legend-relief'}/>}</div>
   <div><strong>{l.title}</strong><small>{l.id} · {Math.round(l.opacity*100)}%</small></div>
   <a aria-label={'TileJSON '+l.title} title="TileJSON слоя (стиль сервера)" href={prefix+'/tilejson/'+encodeURIComponent(l.id)} target="_blank" rel="noreferrer"><ExternalLink size={14}/></a>
  </div>;})}
  <a href={prefix+'/legend'} target="_blank" rel="noreferrer" className="secondary wide legend-link">Легенда JSON · стиль сервера <ExternalLink size={14}/></a>
 </div>;
}
