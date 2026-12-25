import {useEffect,useRef,useState} from 'react';
import {createPortal} from 'react-dom';
import {ChevronDown,ChevronUp,RefreshCw,Search,Image,Square,MapPin,FolderOpen,FolderPlus,Plus,MoreHorizontal,GripVertical} from 'lucide-react';
import type {CatalogNode,Layer} from '../types';
import {hex,kindLabel,layerAtZoom} from '../domain';
import {mvtLayerEligible} from '../vectorPreviewDomain';
import type {NodeDrop} from '../projectEditDomain';
type TreeProps={vectorBadges?:boolean;projectNodes?:CatalogNode[];layers:Layer[];selected:string|null;onSelect:(id:string)=>void;onPatch:(id:string,p:Partial<Layer>)=>void;onOrder:(id:string,delta:number)=>void;canOrder?:(id:string,delta:number)=>boolean;onRefresh:()=>void;onToggleMany:(ids:string[],visible:boolean)=>void;onAddGroup:(parent:string|null)=>void;onAddLayer:(parent:string|null)=>void;onEditNode:(id:string)=>void;onNodeAction:(id:string,action:'copy'|'delete')=>void;onDropNode:(source:string,target:string,position:NodeDrop)=>void;dragEnabled:boolean;onData:()=>void;editable:boolean;loading:boolean;error?:string;zoom:number};
function ids(nodes:CatalogNode[]):string[]{return nodes.flatMap(n=>n.kind==='layer'?[n.layer_id]:ids(n.children))}
export function LayerTree(p:TreeProps){
 const [query,setQuery]=useState(''),[collapsed,setCollapsed]=useState<Set<string>>(new Set()),[menu,setMenu]=useState<{id:string;kind:'group'|'layer';title:string;x:number;y:number}|null>(null),[drag,setDrag]=useState<string|null>(null),[drop,setDrop]=useState<{id:string;position:NodeDrop}|null>(null);
 const menuRef=useRef<HTMLDivElement>(null),menuAnchor=useRef<HTMLElement|null>(null);
 function closeMenu(restore=false){setMenu(null);if(restore)menuAnchor.current?.focus();}
 useEffect(()=>{if(!menu)return;menuRef.current?.querySelector<HTMLElement>('button')?.focus();const outside=(e:PointerEvent)=>{if(!menuRef.current?.contains(e.target as Node))closeMenu();};const key=(e:KeyboardEvent)=>{if(e.key==='Escape'){e.preventDefault();closeMenu(true);}};document.addEventListener('pointerdown',outside);document.addEventListener('keydown',key);return()=>{document.removeEventListener('pointerdown',outside);document.removeEventListener('keydown',key);};},[menu]);
 function openMenu(e:React.MouseEvent,id:string,kind:'group'|'layer',title:string){e.preventDefault();e.stopPropagation();menuAnchor.current=(e.currentTarget instanceof HTMLButtonElement?e.currentTarget:e.currentTarget.querySelector<HTMLElement>('button'))??null;const rect=e.currentTarget.getBoundingClientRect();setMenu({id,kind,title,x:Math.max(4,Math.min(e.clientX||rect.right,window.innerWidth-218)),y:Math.max(4,Math.min(e.clientY||rect.bottom,window.innerHeight-250))});}
 function targetPosition(e:React.DragEvent,group:boolean):NodeDrop{const r=e.currentTarget.getBoundingClientRect(),f=(e.clientY-r.top)/Math.max(1,r.height);return group&&f>.25&&f<.75?'inside':f<.5?'before':'after';}
 function dragTarget(e:React.DragEvent,id:string,group:boolean){if(!p.dragEnabled||!drag||drag===id)return;e.preventDefault();e.stopPropagation();e.dataTransfer.dropEffect='move';setDrop({id,position:targetPosition(e,group)});}
 function dropTarget(e:React.DragEvent,id:string,group:boolean){if(!drag)return;e.preventDefault();e.stopPropagation();const source=e.dataTransfer.getData('text/plain')||drag;if(p.dragEnabled&&source===drag&&source!==id)p.onDropNode(source,id,targetPosition(e,group));setDrag(null);setDrop(null);}
 function dragHandle(id:string,title:string){return p.editable&&<button type='button' className='tree-grip' draggable={p.dragEnabled} disabled={!p.dragEnabled} title='Перетащите для перемещения' aria-label={'Перетащить '+title} onDragStart={e=>{if(!p.dragEnabled){e.preventDefault();return;}e.stopPropagation();e.dataTransfer.effectAllowed='move';e.dataTransfer.setData('text/plain',id);setDrag(id);setMenu(null);}} onDragEnd={()=>{setDrag(null);setDrop(null);}}><GripVertical size={15}/></button>;}
 const dropClass=(id:string)=>drop?.id===id?' tree-drop-'+drop.position:'';
 const needle=query.trim().toLocaleLowerCase('ru'), matches=(l:Layer)=>!needle||(l.title+' '+l.id).toLocaleLowerCase('ru').includes(needle), visible=p.layers.filter(l=>l.visible).length;
 const known=new Map(p.layers.map((l,i)=>[l.id,{l,i}]));
 function leaf(id:string,filter?:unknown,force=false){
  const found=known.get(id);if(!found||!force&&!matches(found.l))return null;
  const {l,i}=found,style=l.override||l.style,atZoom=layerAtZoom(l,p.zoom);
  return <div key={id} data-node-id={id} className={'layer-row'+(p.selected===id?' selected':'')+(!atZoom?' outside-zoom':'')+dropClass(id)} onContextMenu={e=>openMenu(e,id,'layer',l.title)} onDragOver={e=>dragTarget(e,id,false)} onDrop={e=>dropTarget(e,id,false)}>
   <div className="layer-main">{dragHandle(id,l.title)}<input type="checkbox" checked={l.visible} aria-label={'Видимость: '+l.title} onChange={e=>p.onPatch(id,{visible:e.target.checked})}/>
    <button className="layer-name" onClick={()=>p.onSelect(id)} title={l.title}><span className="layer-symbol" style={style?{background:hex(style.fill[3]>.05?style.fill:style.stroke[3]>.05?style.stroke:style.point),borderColor:hex(style.stroke)}:{}}>{!style?<Image size={13}/>:l.geometry_type?.toLowerCase().includes('point')?<MapPin size={12}/>:<Square size={13}/>}</span><span><strong>{l.title}</strong><small>{kindLabel[l.kind]||l.kind}{filter?' · фильтр':''}{!atZoom?' · вне масштаба':''}</small></span></button>
    {p.vectorBadges&&l.visible&&l.opacity>0&&atZoom&&<span className="tag" title={mvtLayerEligible(l)?'Вектор отрисовывается в браузере':'Отдельный серверный PNG'}>{mvtLayerEligible(l)?'MVT':'PNG'}</span>}
    {p.editable&&<button className="tree-action" aria-label={'Настройки слоя '+l.title} title="Действия слоя" onClick={e=>openMenu(e,id,'layer',l.title)}><MoreHorizontal size={16}/></button>}
   </div>
   {p.selected===id&&<div className="layer-tools tree-order-actions"><button aria-label="На слой выше" disabled={p.canOrder?!p.canOrder(id,1):i===p.layers.length-1} title="Отрисовать выше" onClick={()=>p.onOrder(id,1)}><ChevronUp size={15}/> Выше</button><button aria-label="На слой ниже" disabled={p.canOrder?!p.canOrder(id,-1):i===0} title="Отрисовать ниже" onClick={()=>p.onOrder(id,-1)}><ChevronDown size={15}/> Ниже</button></div>}
  </div>
 }
 function group(n:Extract<CatalogNode,{kind:'group'}>,force=false){
  const members=ids(n.children).filter(id=>known.has(id)),on=members.some(id=>known.get(id)?.l.visible),matchGroup=force||!!needle&&n.title.toLocaleLowerCase('ru').includes(needle);
  const content=n.children.map(c=>c.kind==='layer'?leaf(c.layer_id,c.filter,matchGroup):group(c,matchGroup)).filter(Boolean);
  if(needle&&!matchGroup&&!content.length)return null;
  const expanded=!!needle||!collapsed.has(n.id);
  return <section className="editable-tree-group" key={n.id}>
   <div data-node-id={n.id} className={"tree-group-row"+dropClass(n.id)} onContextMenu={e=>openMenu(e,n.id,'group',n.title)} onDragOver={e=>dragTarget(e,n.id,true)} onDrop={e=>dropTarget(e,n.id,true)}>{dragHandle(n.id,n.title)}<button className="tree-group-name" aria-expanded={expanded} onClick={()=>setCollapsed(v=>{const next=new Set(v);if(next.has(n.id))next.delete(n.id);else next.add(n.id);return next;})}><ChevronDown size={14} className={!expanded?'collapsed-chevron':''}/><FolderOpen size={16}/><strong>{n.title}</strong></button>
    {!!members.length&&<input type="checkbox" checked={on} aria-label={'Видимость группы '+n.title} onChange={()=>p.onToggleMany(members,!on)}/>}
    {p.editable&&<><button className="tree-action" aria-label={'Добавить слой в '+n.title} title="Добавить слой" onClick={()=>p.onAddLayer(n.id)}><Plus size={16}/></button><button className="tree-action" aria-label={'Настройки группы '+n.title} title="Действия группы" onClick={e=>openMenu(e,n.id,'group',n.title)}><MoreHorizontal size={16}/></button></>}
   </div>
   {expanded&&<div className="editable-tree-children">{content.length?content:<div className="tree-empty-group">Пустая группа</div>}</div>}
  </section>;
 }
 return <aside className="layers-pane">
  <div className="pane-head"><div className="pane-title"><h2>Слои</h2><button className="icon-btn" title="Обновить слои" aria-label="Обновить каталог" onClick={p.onRefresh} disabled={p.loading}><RefreshCw size={17} className={p.loading?'spinning':''}/></button></div>
   {p.editable?<div className="tree-create"><button className="secondary" onClick={()=>p.onAddGroup(null)}><FolderPlus size={16}/> Группа</button><button className="primary" onClick={()=>p.onAddLayer(null)}><Plus size={16}/> Слой</button></div>:<button className="secondary wide" onClick={p.onData}>Создать или выбрать проект</button>}
   <div className="search"><Search size={16}/><input aria-label="Поиск слоёв" placeholder="Поиск слоёв" value={query} onChange={e=>setQuery(e.target.value)}/></div>
   {p.layers.length>0&&<button className="text-button tree-visibility" onClick={()=>p.onToggleMany(p.layers.map(l=>l.id),visible<p.layers.length)}>{visible===p.layers.length?'Скрыть все':'Показать все'}</button>}
  </div>
  {p.error&&<div className="notice warning">{p.error}</div>}
  <div className="tree-scroll">
   {p.projectNodes?p.projectNodes.map(n=>n.kind==='layer'?leaf(n.layer_id,n.filter):group(n)):p.layers.map(l=>leaf(l.id,l.filter))}
   {!p.layers.length&&!p.projectNodes?.length&&<div className="empty-panel">{p.loading?'Получаем слои…':p.editable?'Добавьте группу или слой.':'Выберите проект на странице данных.'}</div>}
   {p.layers.length>0&&needle&&!p.layers.some(matches)&&!p.projectNodes?.some(n=>n.kind==='group'&&n.title.toLocaleLowerCase('ru').includes(needle))&&<div className="empty-panel">Ничего не найдено</div>}
  </div>
  {menu&&createPortal(<div ref={menuRef} className="tree-context-menu" role="menu" onKeyDown={e=>{if(e.key==="ArrowDown"||e.key==="ArrowUp"){e.preventDefault();const buttons=Array.from(menuRef.current?.querySelectorAll<HTMLButtonElement>("[role=menuitem]")??[]),i=buttons.indexOf(document.activeElement as HTMLButtonElement);buttons[(i+(e.key==="ArrowDown"?1:-1)+buttons.length)%buttons.length]?.focus();}}} aria-label={"Действия: "+menu.title} style={{left:menu.x,top:menu.y}}><strong>{menu.title}</strong>{!p.editable?<button role="menuitem" onClick={()=>{closeMenu();p.onData();}}>Выбрать проект для редактирования</button>:<>{menu.kind==="group"&&<><button role="menuitem" onClick={()=>{closeMenu();p.onAddGroup(menu.id);}}>Добавить подгруппу</button><button role="menuitem" onClick={()=>{closeMenu();p.onAddLayer(menu.id);}}>Добавить слой</button></>}<button role="menuitem" onClick={()=>{closeMenu();p.onEditNode(menu.id);}}>Переименовать / свойства</button><button role="menuitem" onClick={()=>{closeMenu();p.onEditNode(menu.id);}}>Переместить</button><button role="menuitem" onClick={()=>{closeMenu();p.onNodeAction(menu.id,"copy");}}>Создать копию</button><button role="menuitem" className="danger-text" onClick={()=>{closeMenu();p.onNodeAction(menu.id,"delete");}}>Удалить {menu.kind==="group"?"группу":"слой"}</button></>}</div>,document.body)}
 </aside>
}
