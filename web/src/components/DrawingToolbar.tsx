import {useEffect,useRef,useState} from 'react';
import {Plus,PenLine,Lock,X,RefreshCw,SlidersHorizontal} from 'lucide-react';
import {useTranslation} from '../i18n';
import type {DrawingGeometry,DrawingSource} from '../types';
type Props={canEnable?:boolean;onEnable?:()=>void;enabled:boolean;busy:boolean;selected:boolean;source?:DrawingSource;drawing:boolean;pending:boolean;onCreate:(title:string,type:DrawingGeometry)=>void;onDraw:()=>void;onCancel:()=>void;onRetry:()=>void;name:string;note:string;onName:(v:string)=>void;onNote:(v:string)=>void};
export function DrawingToolbar(p:Props){
 const {t}=useTranslation(),[open,setOpen]=useState(false),[attributes,setAttributes]=useState(false),[title,setTitle]=useState(''),[type,setType]=useState<DrawingGeometry>('point');
 const createButton=useRef<HTMLButtonElement>(null),attributeButton=useRef<HTMLButtonElement>(null),titleInput=useRef<HTMLInputElement>(null);
 useEffect(()=>{setAttributes(false);},[p.source?.id]);
 useEffect(()=>{if(open)titleInput.current?.focus();},[open]);
 const close=()=>{if(open){setOpen(false);createButton.current?.focus();}else if(attributes){setAttributes(false);attributeButton.current?.focus();}};
 const drawLabel=p.drawing?t('Отменить рисование'):t('Рисовать объект');
 return <div className="drawing-toolbar" aria-label={t('Инструменты рисования')} onKeyDown={e=>{if(e.key==='Escape'&&(open||attributes)){e.preventDefault();e.stopPropagation();close();}}}>
  <div className="drawing-tools" role="group" aria-label={t('Управление слоем')}>
   <div className="drawing-group">
    <button ref={createButton} type="button" disabled={!p.enabled||p.busy||p.drawing||p.pending} onClick={()=>{setAttributes(false);setOpen(!open);}} aria-expanded={open} aria-controls={open?'drawing-create-panel':undefined} aria-label={t('Новый рисуемый слой')} title={t('Новый рисуемый слой')}><Plus size={19} aria-hidden="true"/></button>
   </div>
   {p.source?<div className="drawing-group" role="group" aria-label={t('Инструменты рисования')}>
    <button type="button" disabled={p.drawing?false:!p.enabled||p.busy||p.pending} onClick={p.drawing?p.onCancel:p.onDraw} aria-pressed={p.drawing} aria-label={drawLabel} title={drawLabel}>{p.drawing?<X size={19} aria-hidden="true"/>:<PenLine size={19} aria-hidden="true"/>}</button>
    <button ref={attributeButton} type="button" disabled={p.busy||p.pending} onClick={()=>{setOpen(false);setAttributes(!attributes);}} aria-expanded={attributes} aria-controls={attributes?'drawing-attributes-panel':undefined} aria-label={t('Атрибуты объекта')} title={t('Атрибуты объекта')}><SlidersHorizontal size={19} aria-hidden="true"/></button>
    {p.pending&&<button type="button" disabled={p.busy||!p.enabled} onClick={p.onRetry} aria-label={t('Повторить сохранение')} title={t('Повторить сохранение')}><RefreshCw size={18} aria-hidden="true"/></button>}
   </div>:p.canEnable?<div className="drawing-group"><button type="button" disabled={!p.enabled||p.busy||p.pending} onClick={p.onEnable} aria-label={t("Добавить объекты")} title={t("Добавить объекты")}><PenLine size={19} aria-hidden="true"/></button></div>:p.selected?<div className="drawing-group drawing-readonly" role="img" aria-label={t('Только чтение')} title={t('Только чтение')}><Lock size={17} aria-hidden="true"/></div>:null}
  </div>
  {open&&<form id="drawing-create-panel" className="drawing-flyout" onSubmit={e=>{e.preventDefault();const clean=title.trim();if(clean){p.onCreate(clean,type);setOpen(false);setTitle('');}}}>
   <label>{t('Название слоя')}<input ref={titleInput} aria-label={t('Название рисуемого слоя')} value={title} onChange={e=>setTitle(e.target.value)} maxLength={100} required/></label>
   <label>{t('Геометрия')}<select aria-label={t('Геометрия рисуемого слоя')} value={type} onChange={e=>setType(e.target.value as DrawingGeometry)}><option value="point">{t('Точка')}</option><option value="line">{t('Линия')}</option><option value="polygon">{t('Полигон')}</option></select></label>
   <button className="primary" type="submit" disabled={!p.enabled||p.busy||!title.trim()}>{t('Создать')}</button>
  </form>}
  {p.source&&attributes&&<div id="drawing-attributes-panel" className="drawing-flyout"><label>{t('Название объекта')}<input value={p.name} onChange={e=>p.onName(e.target.value)} maxLength={100}/></label><label>{t('Примечание')}<input value={p.note} onChange={e=>p.onNote(e.target.value)} maxLength={300}/></label></div>}
 </div>
}
