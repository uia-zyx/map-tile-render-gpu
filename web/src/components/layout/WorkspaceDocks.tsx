import {useEffect,useRef,useState,type RefObject} from 'react';
import {useTranslation} from '../../i18n';
import {PanelLeftOpen,PanelRightOpen} from 'lucide-react';
import {readDockLayout,effectiveDockWidths,resizeDock,DOCK_DEFAULT,DOCK_LIMITS,DESKTOP_MIN,zoomTrack,type DockSide} from '../../domain/ui/workspaceLayout';
const KEY='map-tile-gpu.workspace-layout.v1';
export function useWorkspaceDocks(){
 const [layout,setLayout]=useState(()=>{try{return readDockLayout(localStorage.getItem(KEY));}catch{return {...DOCK_DEFAULT};}}),[width,setWidth]=useState(()=>window.innerWidth);
 useEffect(()=>{const onResize=()=>setWidth(window.innerWidth);window.addEventListener('resize',onResize);return()=>window.removeEventListener('resize',onResize);},[]);
 useEffect(()=>{try{localStorage.setItem(KEY,JSON.stringify(layout));}catch{}},[layout]);
 const effective=effectiveDockWidths(layout,width);
 return {layout,effective,mobile:width<DESKTOP_MIN,ensure:(side:DockSide)=>setLayout(l=>({...l,[side+'Open']:true})),toggle:(side:DockSide)=>setLayout(l=>({...l,[side+'Open']:!l[side==='left'?'leftOpen':'rightOpen']})),resize:(side:DockSide,n:number)=>setLayout(l=>resizeDock(l,width,side,n))};
}
export function DockToggle({side,open,onClick}:{side:DockSide;open:boolean;onClick:()=>void}){
 const {t}=useTranslation(),label=side==='left'?t('Панель слоёв'):t('Панель оформления');
 return <button type="button" className="icon-btn dock-toggle" aria-label={label} title={label} aria-controls={'studio-dock-'+side} aria-expanded={open} aria-pressed={open} onClick={onClick}>{side==='left'?<PanelLeftOpen size={18}/>:<PanelRightOpen size={18}/>}</button>;
}
export function DockSeparator({side,width,onResize}:{side:DockSide;width:number;onResize:(n:number)=>void}){
 const {t}=useTranslation(),drag=useRef<{x:number;width:number;id:number}|null>(null),[dragging,setDragging]=useState(false),direction=side==='left'?1:-1;
 const label=side==='left'?t('Ширина панели слоёв'):t('Ширина панели оформления');
 function stop(){drag.current=null;setDragging(false);}
 return <div className={'dock-separator dock-separator-'+side+(dragging?' resizing':'')} role="separator" aria-label={label} aria-orientation="vertical" aria-controls={'studio-dock-'+side} aria-valuemin={DOCK_LIMITS[side].min} aria-valuemax={DOCK_LIMITS[side].max} aria-valuenow={width} tabIndex={0} title={label}
 onPointerDown={e=>{if(e.button!==0)return;e.preventDefault();e.currentTarget.focus();e.currentTarget.setPointerCapture(e.pointerId);drag.current={x:e.clientX,width,id:e.pointerId};setDragging(true);}} onPointerMove={e=>{const d=drag.current;if(d&&e.pointerId===d.id)onResize(d.width+(e.clientX-d.x)*direction);}} onPointerUp={stop} onPointerCancel={stop} onLostPointerCapture={stop} onDoubleClick={()=>onResize(DOCK_DEFAULT[side])}
 onKeyDown={e=>{if(['ArrowLeft','ArrowRight','Home','End'].includes(e.key)){e.preventDefault();const step=e.shiftKey?32:8;onResize(e.key==='Home'?DOCK_LIMITS[side].min:e.key==='End'?DOCK_LIMITS[side].max:width+(e.key==='ArrowRight'?step:-step)*direction);}}}><span aria-hidden="true"/></div>;
}
/** Mobile drawers use the same mounted controls as desktop. Trap focus only
 * while the backdrop is modal; leave native dialogs and the tree menu alone. */
export function useDrawerFocus(open:'layers'|'inspector'|null,mobile:boolean,left:RefObject<HTMLDivElement|null>,right:RefObject<HTMLDivElement|null>,close:()=>void){
 const closeRef=useRef(close);closeRef.current=close;
 const previous=useRef<HTMLElement|null>(null);
 useEffect(()=>{if(!mobile||!open)return;const pane=(open==='layers'?left:right).current;if(!pane)return;
  const target=document.activeElement;if(!previous.current&&target instanceof HTMLElement&&!pane.contains(target)&&target!==document.body)previous.current=target;
  const raf=requestAnimationFrame(()=>{if(!pane.contains(document.activeElement))pane.querySelector<HTMLElement>('.drawer-heading button')?.focus();});
  const handle=(e:KeyboardEvent)=>{if(e.defaultPrevented||document.querySelector('dialog[open],.tree-context-menu'))return;
   if(e.key==='Escape'){e.preventDefault();closeRef.current();return;}if(e.key!=='Tab')return;
   const items=[...pane.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled),a[href],summary,[tabindex="0"]')].filter(el=>el.getClientRects().length>0&&getComputedStyle(el).visibility!=='hidden');
   if(!items.length){e.preventDefault();pane.focus();return;}const i=items.indexOf(document.activeElement as HTMLElement);
   if(e.shiftKey&&i<=0){e.preventDefault();items.at(-1)?.focus();}else if(!e.shiftKey&&(i===-1||i===items.length-1)){e.preventDefault();items[0].focus();}
  };document.addEventListener('keydown',handle);return()=>{cancelAnimationFrame(raf);document.removeEventListener('keydown',handle);};
 },[open,mobile,left,right]);
 useEffect(()=>{if(open||!mobile)return;const el=previous.current;previous.current=null;if(el?.isConnected&&el.getClientRects().length>0&&getComputedStyle(el).visibility!=='hidden')requestAnimationFrame(()=>el.focus());else if(el)requestAnimationFrame(()=>document.querySelector<HTMLElement>('.mobile-toggle')?.focus());},[open,mobile]);
}
export function ZoomRange({min,max,current}:{min:number;max:number;current:number}){
 const {t}=useTranslation(),r=zoomTrack(min,max,current);
 if(min>max)return <small className="muted">{t("Нет общего диапазона")}</small>;
 return <div className="zoom-range" title={t('Приближение: z{min}–{max} · текущее z{current}',{min,max,current})} aria-label={t('Приближение: z{min}–{max} · текущее z{current}',{min,max,current})}>
 <span>z{min}–{max}</span><div className="zoom-range-track" aria-hidden="true"><i style={{left:r.start+'%',width:r.width+'%'}}/><b className={!r.visible?'outside':''} style={{left:r.marker+'%'}}/></div><span>z{current}</span></div>;
}
