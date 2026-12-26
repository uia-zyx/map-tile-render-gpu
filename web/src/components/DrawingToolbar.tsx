import {useState} from 'react';
import {Plus,PenLine,Lock,X,Check} from 'lucide-react';
import {useTranslation} from '../i18n';
import type {DrawingGeometry,DrawingSource} from '../types';
type Props={enabled:boolean;busy:boolean;selected:boolean;source?:DrawingSource;drawing:boolean;pending:boolean;onCreate:(title:string,type:DrawingGeometry)=>void;onDraw:()=>void;onCancel:()=>void;onRetry:()=>void;name:string;note:string;onName:(v:string)=>void;onNote:(v:string)=>void};
export function DrawingToolbar(p:Props){
 const {t}=useTranslation(),[open,setOpen]=useState(false),[title,setTitle]=useState(''),[type,setType]=useState<DrawingGeometry>('point');
 return <div className="drawing-toolbar" aria-label={t('Инструменты рисования')}>
  <div className="drawing-tools">
   <button className="secondary" type="button" disabled={!p.enabled||p.busy||p.drawing||p.pending} onClick={()=>setOpen(!open)} aria-expanded={open} aria-label={t('Новый рисуемый слой')}><Plus size={16}/>{t('Новый слой')}</button>
   {p.source?<button className={p.drawing?'primary':'secondary'} type="button" disabled={!p.enabled||p.busy||p.pending} onClick={p.drawing?p.onCancel:p.onDraw} aria-pressed={p.drawing} aria-label={p.drawing?t('Отменить рисование'):t('Рисовать объект')}>{p.drawing?<X size={16}/>:<PenLine size={16}/>} {p.drawing?t('Отмена'):t('Рисовать')}</button>:p.selected?<span className="drawing-mode"><Lock size={14}/>{t('Только чтение')}</span>:null}
   {p.source&&<span className="drawing-mode">GeoPackage</span>}
   {p.pending&&<button type="button" className="secondary" disabled={p.busy||!p.enabled} onClick={p.onRetry}><Check size={15}/>{t('Повторить сохранение')}</button>}
  </div>
  {open&&<form className="drawing-flyout" onSubmit={e=>{e.preventDefault();const clean=title.trim();if(clean){p.onCreate(clean,type);setOpen(false);setTitle('');}}}>
   <label>{t('Название слоя')}<input aria-label={t('Название рисуемого слоя')} value={title} onChange={e=>setTitle(e.target.value)} maxLength={100} required/></label>
   <label>{t('Геометрия')}<select aria-label={t('Геометрия рисуемого слоя')} value={type} onChange={e=>setType(e.target.value as DrawingGeometry)}><option value="point">{t('Точка')}</option><option value="line">{t('Линия')}</option><option value="polygon">{t('Полигон')}</option></select></label>
   <button className="primary" type="submit" disabled={!p.enabled||p.busy||!title.trim()}>{t('Создать')}</button>
  </form>}
  {p.source&&p.drawing&&<div className="drawing-flyout"><label>{t('Название объекта')}<input value={p.name} onChange={e=>p.onName(e.target.value)} maxLength={100}/></label><label>{t('Примечание')}<input value={p.note} onChange={e=>p.onNote(e.target.value)} maxLength={300}/></label><small>{t('Щелчок — вершина, двойной щелчок — завершить линию или полигон. Esc — отмена.')}</small></div>}
 </div>
}
