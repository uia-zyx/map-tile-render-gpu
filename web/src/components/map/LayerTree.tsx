import {StudioButton,StudioSearch,StudioMenuSurface} from "../layout/StudioGlassControls";
import {useTranslation} from "../../i18n";
import {useEffect,useRef,useState} from 'react';
import {createPortal} from 'react-dom';
import {ChevronDown,ChevronUp,RefreshCw,Search,Image,FolderOpen,FolderPlus,Plus,MoreHorizontal,GripVertical,SlidersHorizontal,Database} from 'lucide-react';
import type {CatalogNode,Layer,Rgba} from '../../domain/types';
import {kindLabel,layerAtZoom} from '../../domain';
import {PolygonFillSwatch} from '../styles/PolygonFillOptions';
import {mvtLayerEligible} from '../../domain/render/vectorPreviewDomain';
import type {NodeDrop} from '../../domain/project/projectEditDomain';
import {LayerDiagnosticsBadge} from './RenderDiagnostics';
import type {LayerIssue} from '../../domain/render/renderDiagnosticsDomain';
type TreeProps={drawingLayerIds?:ReadonlySet<string>;prefix?:string;diagnosticIssues?:ReadonlyMap<string,LayerIssue[]>;vectorBadges?:boolean;projectNodes?:CatalogNode[];layers:Layer[];selected:string|null;onSelect:(id:string)=>void;onChooseTemplate?:(id:string)=>void;canChooseTemplate?:(id:string)=>boolean;onPatch:(id:string,p:Partial<Layer>)=>void;onOrder:(id:string,delta:number)=>void;canOrder?:(id:string,delta:number)=>boolean;onRefresh:()=>void;onToggleMany:(ids:string[],visible:boolean)=>void;onAddGroup:(parent:string|null)=>void;onAddLayer:(parent:string|null)=>void;onEditNode:(id:string)=>void;onNodeAction:(id:string,action:'copy'|'delete')=>void;onDropNode:(source:string,target:string,position:NodeDrop)=>void;dragEnabled:boolean;onData:()=>void;editable:boolean;loading:boolean;error?:string;zoom:number};
const color=(c:Rgba)=>'rgba('+c.slice(0,3).map(n=>Math.round(n*255)).join(',')+','+c[3]+')';
function LayerPaintSwatch({layer,zoom,prefix}:{layer:Layer;zoom:number;prefix:string}){
 const {t}=useTranslation(),s=layer.override??layer.style,type=layer.geometry_type?.toLowerCase()??'';
 if(!s)return <span className="layer-symbol" title={t("Растр")}><Image size={13}/></span>;
 if(s.polygon_fills&&(!type||type.includes('polygon')))return <span className="layer-symbol" title={t("Образец оформления")}><PolygonFillSwatch fills={s.polygon_fills} width={19} height={16}/></span>;
 if(s.civil_symbols||s.expressions)return <span className="layer-symbol dynamic-paint" title={t("По классу")}><SlidersHorizontal size={13}/></span>;
 const asset=s.point_asset??s.pattern;
 if(asset&&/^[a-f0-9]{64}$/.test(asset.asset_id))return <span className="layer-symbol" title={t("Образец оформления")}><img alt="" src={prefix+'/patterns/'+asset.asset_id} style={{opacity:asset.opacity,transform:'rotate('+asset.angle+'deg)'}}/></span>;
 const point=type.includes('point'),line=type.includes('line'),passes=s.symbol_passes?.filter(p=>zoom>=p.min_zoom&&zoom<=p.max_zoom);
 return <span className="layer-symbol" title={t("Образец оформления")}><svg viewBox="0 0 24 24" width="21" height="21" aria-hidden="true">
 {passes?.length?passes.map((p,i)=>line?<path key={i} d="M3 19 L21 5" stroke={color(p.stroke)} strokeWidth={Math.min(10,p.width)} strokeDasharray={p.dash?.map(x=>Math.min(x,7)).join(' ')}/>:<rect key={i} x="3" y="4" width="18" height="16" fill={color(p.fill)} stroke={color(p.stroke)} strokeWidth={Math.min(3,p.width)}/>):s.symbol_passes?null:point?<circle cx="12" cy="12" r={Math.min(8,s.radius)} fill={color(s.point)} stroke={s.point_outline?color(s.point_outline.color):'none'} strokeWidth={s.point_outline?Math.min(3,s.point_outline.width):0}/>:line?<>{s.casing&&<path d="M3 19 L21 5" stroke={color(s.casing.color)} strokeWidth={Math.min(10,s.casing.width)} strokeLinecap="round"/>}<path d="M3 19 L21 5" stroke={color(s.stroke)} strokeWidth={Math.min(8,s.width)} strokeDasharray={s.dash?.map(x=>Math.min(x,7)).join(' ')} strokeLinecap="round"/></>:s.feature_fill&&Object.keys(s.feature_fill.categories).length?<>{Object.values(s.feature_fill.categories).slice(0,3).map((c,i)=><rect key={i} x={3+6*i} y="4" width="6" height="16" fill={color(c)}/>)}</>:<rect x="3" y="4" width="18" height="16" fill={color(s.fill)} stroke={color(s.stroke)} strokeWidth={Math.min(3,s.width)}/>}
 </svg></span>;
}
function ids(nodes:CatalogNode[]):string[]{return nodes.flatMap(n=>n.kind==='layer'?[n.layer_id]:ids(n.children))}
export function LayerTree(p:TreeProps){
 const {t,language,setLanguage}=useTranslation();
 const [query,setQuery]=useState(''),[collapsed,setCollapsed]=useState<Set<string>>(new Set()),[menu,setMenu]=useState<{id:string;kind:'group'|'layer';title:string;x:number;y:number}|null>(null),[drag,setDrag]=useState<string|null>(null),[drop,setDrop]=useState<{id:string;position:NodeDrop}|null>(null);
 const menuRef=useRef<HTMLDivElement>(null),menuAnchor=useRef<HTMLElement|null>(null);
 function closeMenu(restore=false){setMenu(null);if(restore)menuAnchor.current?.focus();}
 useEffect(()=>{if(!menu)return;menuRef.current?.querySelector<HTMLElement>('button:not(:disabled)')?.focus();const outside=(e:PointerEvent)=>{if(!menuRef.current?.contains(e.target as Node))closeMenu();};const key=(e:KeyboardEvent)=>{if(e.key==='Escape'){e.preventDefault();closeMenu(true);}};document.addEventListener('pointerdown',outside);document.addEventListener('keydown',key);return()=>{document.removeEventListener('pointerdown',outside);document.removeEventListener('keydown',key);};},[menu]);
 function openMenu(e:React.MouseEvent,id:string,kind:'group'|'layer',title:string){e.preventDefault();e.stopPropagation();menuAnchor.current=(e.currentTarget instanceof HTMLButtonElement?e.currentTarget:e.currentTarget.querySelector<HTMLElement>('button:not(:disabled)'))??null;const rect=e.currentTarget.getBoundingClientRect();setMenu({id,kind,title,x:Math.max(4,Math.min(e.clientX||rect.right,window.innerWidth-218)),y:Math.max(4,Math.min(e.clientY||rect.bottom,window.innerHeight-350))});}
 function targetPosition(e:React.DragEvent,group:boolean):NodeDrop{const r=e.currentTarget.getBoundingClientRect(),f=(e.clientY-r.top)/Math.max(1,r.height);return group&&f>.25&&f<.75?'inside':f<.5?'before':'after';}
 function dragTarget(e:React.DragEvent,id:string,group:boolean){if(!p.dragEnabled||!drag||drag===id)return;e.preventDefault();e.stopPropagation();e.dataTransfer.dropEffect='move';setDrop({id,position:targetPosition(e,group)});}
 function dropTarget(e:React.DragEvent,id:string,group:boolean){if(!drag)return;e.preventDefault();e.stopPropagation();const source=e.dataTransfer.getData('text/plain')||drag;if(p.dragEnabled&&source===drag&&source!==id)p.onDropNode(source,id,targetPosition(e,group));setDrag(null);setDrop(null);}
 function dragHandle(id:string,title:string){return p.editable&&<button type='button' data-tool-help="layer-order" className='tree-grip' draggable={p.dragEnabled} disabled={!p.dragEnabled} title={t("Перетащите для перемещения")} aria-label={t("Перетащить ")+title} onDragStart={e=>{if(!p.dragEnabled){e.preventDefault();return;}e.stopPropagation();e.dataTransfer.effectAllowed='move';e.dataTransfer.setData('text/plain',id);setDrag(id);setMenu(null);}} onDragEnd={()=>{setDrag(null);setDrop(null);}}><GripVertical size={15}/></button>;}
 const dropClass=(id:string)=>drop?.id===id?' tree-drop-'+drop.position:'';
 const needle=query.trim().toLocaleLowerCase(language), matches=(l:Layer)=>!needle||(l.title+' '+l.id).toLocaleLowerCase(language).includes(needle), visible=p.layers.filter(l=>l.visible).length;
 const known=new Map(p.layers.map((l,i)=>[l.id,{l,i}]));
 function leaf(id:string,filter?:unknown,force=false){
  const found=known.get(id);if(!found||!force&&!matches(found.l))return null;
  const {l}=found,atZoom=layerAtZoom(l,p.zoom);
  return <div key={id} data-node-id={id} className={'layer-row'+(p.selected===id?' selected':'')+(!atZoom?' outside-zoom':'')+dropClass(id)} onContextMenu={e=>openMenu(e,id,'layer',l.title)} onDragOver={e=>dragTarget(e,id,false)} onDrop={e=>dropTarget(e,id,false)}>
   <div className="layer-main">{dragHandle(id,l.title)}<input data-tool-help="layer-visible" type="checkbox" checked={l.visible} aria-label={t("Видимость: ")+l.title} onChange={e=>p.onPatch(id,{visible:e.target.checked})}/>
    <button className="layer-name" onClick={()=>p.onSelect(id)} title={l.title}><LayerPaintSwatch layer={l} zoom={p.zoom} prefix={p.prefix??''}/><span><strong>{l.title}</strong><small>{p.drawingLayerIds?.has(id)?t(l.localAdditions?'Локальные дополнения':'Редактируемый'):t(kindLabel[l.kind]||l.kind)}{filter?t(" · фильтр"):''}{!atZoom?t(" · вне масштаба"):''}</small></span></button>
    {p.diagnosticIssues?.has(id)&&<LayerDiagnosticsBadge issues={p.diagnosticIssues.get(id)!}/>}
    {p.vectorBadges&&l.visible&&l.opacity>0&&atZoom&&<span className="tag" title={mvtLayerEligible(l)?t("Вектор отрисовывается в браузере"):t("Отдельный серверный PNG")}>{mvtLayerEligible(l)?'MVT':'PNG'}</span>}
    <button className="tree-action" aria-haspopup="menu" aria-label={t("Настройки слоя ")+l.title} data-tool-help="layer-actions" title={t("Действия слоя")} onClick={e=>openMenu(e,id,'layer',l.title)}><MoreHorizontal size={16}/></button>
   </div>

  </div>
 }
 function group(n:Extract<CatalogNode,{kind:'group'}>,force=false){
  const members=ids(n.children).filter(id=>known.has(id)),on=members.some(id=>known.get(id)?.l.visible),matchGroup=force||!!needle&&n.title.toLocaleLowerCase(language).includes(needle);
  const expanded=!!needle||!collapsed.has(n.id);
  // Closed groups still compute membership/visibility above, but their child
  // elements are not mounted. Search always expands the matching subtree.
  const content=expanded?n.children.map(c=>c.kind==='layer'?leaf(c.layer_id,c.filter,matchGroup):group(c,matchGroup)).filter(Boolean):[];
  if(needle&&!matchGroup&&!content.length)return null;
  return <section className="editable-tree-group" key={n.id}>
   <div data-node-id={n.id} className={"tree-group-row"+dropClass(n.id)} onContextMenu={e=>openMenu(e,n.id,'group',n.title)} onDragOver={e=>dragTarget(e,n.id,true)} onDrop={e=>dropTarget(e,n.id,true)}>{dragHandle(n.id,n.title)}<button className="tree-group-name" aria-expanded={expanded} onClick={()=>setCollapsed(v=>{const next=new Set(v);if(next.has(n.id))next.delete(n.id);else next.add(n.id);return next;})}><ChevronDown size={14} className={!expanded?'collapsed-chevron':''}/>{n.query_source_id?<Database size={16} aria-label={t("Группа запроса")}/>:<FolderOpen size={16}/>}<strong>{n.title}</strong></button>
    {!!members.length&&<input data-tool-help="layer-visible" type="checkbox" checked={on} aria-label={t("Видимость группы ")+n.title} onChange={()=>p.onToggleMany(members,!on)}/>}
    {p.editable&&<><button className="tree-action" aria-label={t("Добавить слой в ")+n.title} data-tool-help="add-layer" title={t("Добавить слой")} onClick={()=>p.onAddLayer(n.id)}><Plus size={16}/></button><button className="tree-action" aria-label={t("Настройки группы ")+n.title} data-tool-help="layer-actions" title={t("Действия группы")} onClick={e=>openMenu(e,n.id,'group',n.title)}><MoreHorizontal size={16}/></button></>}
   </div>
   {expanded&&<div className="editable-tree-children">{content.length?content:<div className="tree-empty-group">{t("Пустая группа")}</div>}</div>}
  </section>;
 }
 return <aside className="layers-pane">
  <div className="pane-head"><div className="pane-title"><h2>{t("Слои")}</h2><StudioButton className="icon-btn" data-tool-help="reload-layers" title={t("Обновить слои")} aria-label={t("Обновить каталог")} onClick={p.onRefresh} disabled={p.loading}><RefreshCw size={17} className={p.loading?'spinning':''}/></StudioButton></div>
   {p.editable?<div className="tree-create"><StudioButton className="secondary" data-tool-help="add-group" onClick={()=>p.onAddGroup(null)}><FolderPlus size={16}/> {t("Группа")}</StudioButton><StudioButton className="primary" data-tool-help="add-layer" onClick={()=>p.onAddLayer(null)}><Plus size={16}/> {t("Слой")}</StudioButton></div>:<StudioButton className="secondary wide" onClick={p.onData}>{t("Создать или выбрать проект")}</StudioButton>}
   <StudioSearch label={t("Поиск слоёв")} icon={<Search size={16}/>} value={query} onChange={setQuery}/>
   {p.layers.length>0&&<StudioButton data-tool-help="layer-visible" className="text-button tree-visibility" onClick={()=>p.onToggleMany(p.layers.map(l=>l.id),visible<p.layers.length)}>{visible===p.layers.length?t("Скрыть все"):t("Показать все")}</StudioButton>}
  </div>
  {p.error&&<div className="notice warning">{t(p.error)}</div>}
  <div className="tree-scroll">
   {p.projectNodes?p.projectNodes.map(n=>n.kind==='layer'?leaf(n.layer_id,n.filter):group(n)):p.layers.map(l=>leaf(l.id,l.filter))}
   {!p.layers.length&&!p.projectNodes?.length&&<div className="empty-panel">{p.loading?t("Получаем слои…"):p.editable?t("Добавьте группу или слой."):t("Выберите проект на странице данных.")}</div>}
   {p.layers.length>0&&needle&&!p.layers.some(matches)&&!p.projectNodes?.some(n=>n.kind==='group'&&n.title.toLocaleLowerCase(language).includes(needle))&&<div className="empty-panel">{t("Ничего не найдено")}</div>}
  </div>
  {menu&&createPortal(<StudioMenuSurface ref={menuRef} className="tree-context-menu" role="menu" onKeyDown={e=>{if(e.key==="ArrowDown"||e.key==="ArrowUp"){e.preventDefault();const buttons=Array.from(menuRef.current?.querySelectorAll<HTMLButtonElement>("[role=menuitem]:not(:disabled)")??[]),i=buttons.indexOf(document.activeElement as HTMLButtonElement);buttons[(i+(e.key==="ArrowDown"?1:-1)+buttons.length)%buttons.length]?.focus();}}} aria-label={t("Действия: ")+menu.title} style={{left:menu.x,top:menu.y}}><strong>{menu.title}</strong>{menu.kind==='layer'&&known.has(menu.id)&&<>{([1,-1] as const).map(delta=><button key={delta} role="menuitem" aria-label={t(delta===1?"На слой выше":"На слой ниже")} disabled={p.canOrder?!p.canOrder(menu.id,delta):delta===1?known.get(menu.id)!.i===p.layers.length-1:known.get(menu.id)!.i===0} onClick={()=>{closeMenu(true);p.onOrder(menu.id,delta)}}>{delta===1?<ChevronUp size={15}/>:<ChevronDown size={15}/>} {t(delta===1?"Отрисовать выше":"Отрисовать ниже")}</button>)}</>}{!p.editable?<button role="menuitem" onClick={()=>{closeMenu();p.onData();}}>{t("Выбрать проект для редактирования")}</button>:<>{menu.kind==="group"&&<><button role="menuitem" onClick={()=>{closeMenu();p.onAddGroup(menu.id);}}>{t("Добавить подгруппу")}</button><button role="menuitem" onClick={()=>{closeMenu();p.onAddLayer(menu.id);}}>{t("Добавить слой")}</button></>}{menu.kind==='layer'&&p.onChooseTemplate&&p.canChooseTemplate?.(menu.id)&&<button role="menuitem" onClick={()=>{closeMenu();p.onChooseTemplate?.(menu.id);}}>{t("Выбрать шаблон")}</button>}<button role="menuitem" onClick={()=>{closeMenu();p.onEditNode(menu.id);}}>{t("Переименовать / свойства")}</button><button role="menuitem" onClick={()=>{closeMenu();p.onEditNode(menu.id);}}>{t("Переместить")}</button><button role="menuitem" onClick={()=>{closeMenu();p.onNodeAction(menu.id,"copy");}}>{t("Создать копию")}</button><button role="menuitem" className="danger-text" onClick={()=>{closeMenu();p.onNodeAction(menu.id,"delete");}}>{t("Удалить")} {menu.kind==="group"?t("группу"):t("слой")}</button></>}</StudioMenuSurface>,document.body)}
 </aside>
}
