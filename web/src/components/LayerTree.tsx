import {useMemo,useState} from 'react';
import {Database,Layers3,ChevronDown,ChevronUp,RefreshCw,Search,Image,Square,MapPin,FolderOpen} from 'lucide-react';
import type {Catalog, CatalogNode,Layer} from '../types';
import {hex,kindLabel,layerAtZoom} from '../domain';
import {mvtLayerEligible} from '../vectorPreviewDomain';
type TreeProps={vectorBadges?:boolean;projectNodes?:CatalogNode[];layers:Layer[];catalog:Catalog|null;selected:string|null;onSelect:(id:string)=>void;onPatch:(id:string,p:Partial<Layer>)=>void;onOrder:(id:string,delta:number)=>void;canOrder?:(id:string,delta:number)=>boolean;onRefresh:()=>void;onToggleMany:(ids:string[],visible:boolean)=>void;loading:boolean;error?:string;zoom:number};
function ids(nodes:CatalogNode[]):string[]{return nodes.flatMap(n=>n.kind==='layer'?[n.layer_id]:ids(n.children))}
export function LayerTree(p:TreeProps){
 const [query,setQuery]=useState('');
 const needle=query.trim().toLocaleLowerCase('ru'), matches=(l:Layer)=>!needle||(l.title+' '+l.id+' '+l.kind).toLocaleLowerCase('ru').includes(needle), visible=p.layers.filter(l=>l.visible).length;
 const known=new Map(p.layers.map((l,i)=>[l.id,{l,i}]));
 const placed=new Set<string>();
 const fallback=useMemo(()=>{const groups=new Map<string,Layer[]>();for(const l of p.layers){const v=groups.get(l.kind)||[];v.push(l);groups.set(l.kind,v);}return groups;},[p.layers]);
 function leaf(id:string,filter?:unknown){
  const found=known.get(id);if(!found||placed.has(id)||!matches(found.l))return null;
  placed.add(id);const {l,i}=found,style=l.override||l.style,visible=l.visible,atZoom=layerAtZoom(l,p.zoom);
  return <div key={id} className={'layer-row'+(p.selected===id?' selected':'')+(!atZoom?' outside-zoom':'')}>
   <div className="layer-main"><input type="checkbox" checked={visible} aria-label={'Видимость: '+l.title} onChange={e=>p.onPatch(id,{visible:e.target.checked})}/>
    <button className="layer-name" onClick={()=>p.onSelect(id)} title={l.id}><span className="layer-symbol" style={style?{background:hex(style.fill[3]>.05?style.fill:style.stroke[3]>.05?style.stroke:style.point),borderColor:hex(style.stroke)}:{}}>{!style?<Image size={13}/>:l.geometry_type?.toLowerCase().includes('point')?<MapPin size={12}/>:<Square size={13}/>}</span><span><strong>{l.title}</strong><small>{l.id}{l.feature_count!==undefined?' · '+l.feature_count.toLocaleString('ru-RU')+' объектов':''}{filter?' · фильтр':''}{!atZoom?' · вне масштаба':''}</small></span></button>{p.vectorBadges&&visible&&l.opacity>0&&atZoom&&<span className="tag" title={mvtLayerEligible(l)?'Вектор отрисовывается в браузере':'Отдельный серверный PNG'}>{mvtLayerEligible(l)?'MVT':'PNG'}</span>}<span className="order-number" title="Порядок отрисовки">{i+1}</span>
   </div>
   {p.selected===id&&<div className="layer-tools"><label className="opacity">Непрозрачность <input type="range" min="0" max="1" step=".05" value={l.opacity} aria-label={'Непрозрачность: '+l.title} onChange={e=>p.onPatch(id,{opacity:Number(e.target.value)})}/><output>{Math.round(l.opacity*100)}%</output></label><button aria-label="На слой выше" disabled={p.canOrder?!p.canOrder(id,1):i===p.layers.length-1} title={p.canOrder?"Отрисовать выше в пределах родительской группы":"Отрисовать поверх"} onClick={()=>p.onOrder(id,1)}><ChevronUp size={15}/></button><button aria-label="На слой ниже" disabled={p.canOrder?!p.canOrder(id,-1):i===0} title={p.canOrder?"Отрисовать ниже в пределах родительской группы":"Отрисовать ниже"} onClick={()=>p.onOrder(id,-1)}><ChevronDown size={15}/></button></div>}
  </div>
 }
 function group(title:string,children:CatalogNode[],key:string,filtered=false){
  const members=ids(children).filter(id=>known.has(id)),on=members.some(id=>known.get(id)?.l.visible),content=children.map(n=>n.kind==='layer'?leaf(n.layer_id,n.filter):group(n.title,n.children,key+'/'+n.id,!!n.filter)).filter(Boolean);
  if(!content.length)return null;
  return <details className="tree-group" open key={key}><summary><FolderOpen size={15}/><span>{title}</span>{filtered&&<span className="tag">фильтр</span>}<button aria-label={on?'Скрыть группу '+title:'Показать группу '+title} title={on?'Скрыть группу':'Показать группу'} onClick={e=>{e.preventDefault();e.stopPropagation();p.onToggleMany(members,!on);}}>{on?'Скрыть':'Показать'}</button></summary><div className="tree-children">{content}</div></details>
 }
 return <aside className="layers-pane">
  <div className="pane-head"><div className="eyebrow"><Layers3 size={15}/> КАТАЛОГ</div><div className="pane-title"><h2>Слои</h2><button className="icon-btn" title="Обновить каталог" aria-label="Обновить каталог" onClick={p.onRefresh} disabled={p.loading}><RefreshCw size={17} className={p.loading?'spinning':''}/></button></div><div className="search"><Search size={16}/><input aria-label="Поиск слоёв" placeholder="Поиск по названию" value={query} onChange={e=>setQuery(e.target.value)}/></div></div>
  {p.error&&<div className="notice warning">{p.error}</div>}
  <div className="tree-scroll">
   {p.projectNodes&&group("Слои проекта",p.projectNodes,"project")}
   {p.catalog?.sources.map(source=>{const children=source.tables.map(tab=>{const tree=p.catalog!.trees.find(t=>t.source_id===source.id&&t.table_id===tab.id);if(!tree)return null;return group(tab.schema+'.'+tab.table,tree.nodes,source.id+'/'+tab.id);}).filter(Boolean);if(!children.length)return null;return <details className="tree-source" open key={source.id}><summary><Database size={16}/><strong>{source.title}</strong></summary>{children}</details>})}
   {[...fallback].map(([kind,ls])=>{const children=ls.filter(l=>!placed.has(l.id)).map(l=>({kind:'layer',layer_id:l.id,filter:l.filter} as CatalogNode));const content=group('Фильтр не указан',children,'fallback/'+kind);return content?<details className="tree-source" open key={kind}><summary><Database size={16}/><strong>{kindLabel[kind]||kind}</strong><span className="tag">{children.length}</span></summary>{content}</details>:null;})}
   {!p.layers.length&&<div className="empty-panel">{p.loading?'Получаем список слоёв…':'Нет доступных слоёв. Проверьте конфигурацию сервера.'}</div>}
   {p.layers.length>0&&needle&&!p.layers.some(matches)&&<div className="empty-panel">Ничего не найдено</div>}
  </div><div className="layer-footer"><span id="layerCount">Видимые {visible} из {p.layers.length}</span><button className="text-button" onClick={()=>p.onToggleMany(p.layers.map(l=>l.id),visible<p.layers.length)}>{visible===p.layers.length?'Скрыть все':'Показать все'}</button></div>
 </aside>
}
