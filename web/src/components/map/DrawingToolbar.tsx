import {StudioButton} from "../layout/StudioGlassControls";
import {useEffect,useRef,useState} from 'react';
import {Plus,PenLine,Lock,X,RefreshCw,SlidersHorizontal,Shapes,Circle,RectangleHorizontal,Diamond,Hexagon,Spline} from 'lucide-react';
import {useTranslation} from '../../i18n';
import type {DrawingGeometry,DrawingSource} from '../../domain/types';
import {shapeTools,type DrawingTool,type ShapeTool} from '../../domain/map/drawingShapes';
type Props={canEnable?:boolean;onEnable?:()=>void;enabled:boolean;busy:boolean;selected:boolean;source?:DrawingSource;drawing:boolean;pending:boolean;onCreate:(title:string,type:DrawingGeometry)=>void;onDraw:(tool?:DrawingTool)=>void;onCancel:()=>void;onRetry:()=>void;name:string;note:string;onName:(v:string)=>void;onNote:(v:string)=>void};
const shapeInfo:Record<ShapeTool,{label:string;hint:string;Icon:typeof Circle}>={
 circle:{label:'Круг',hint:'Круг: центр и точка на окружности (EPSG:3857)',Icon:Circle},
 ellipse:{label:'Эллипс',hint:'Эллипс: центр и угол габаритов (EPSG:3857)',Icon:Circle},
 rectangle:{label:'Прямоугольник',hint:'Прямоугольник: два противоположных угла',Icon:RectangleHorizontal},
 rotated_rectangle:{label:'Повернутый прямоугольник',hint:'Повернутый прямоугольник: начальный угол, конец стороны, ширина',Icon:Diamond},
 hexagon:{label:'Правильный шестиугольник',hint:'Правильный шестиугольник: центр и вершина (EPSG:3857)',Icon:Hexagon},
 arc:{label:'Дуга через три точки',hint:'Дуга: начало, промежуточная точка, конец (EPSG:3857)',Icon:Spline},
};
export function DrawingToolbar(p:Props){
 const {t}=useTranslation(),[open,setOpen]=useState(false),[attributes,setAttributes]=useState(false),[shapes,setShapes]=useState(false),[title,setTitle]=useState(''),[type,setType]=useState<DrawingGeometry>('point');
 const createButton=useRef<HTMLButtonElement>(null),attributeButton=useRef<HTMLButtonElement>(null),shapeButton=useRef<HTMLButtonElement>(null),firstShape=useRef<HTMLButtonElement>(null),titleInput=useRef<HTMLInputElement>(null);
 useEffect(()=>{setAttributes(false);setShapes(false);},[p.source?.id]);
 useEffect(()=>{if(open)titleInput.current?.focus();},[open]);
 useEffect(()=>{if(shapes)firstShape.current?.focus();},[shapes]);
 const tools=p.source?shapeTools(p.source.geometry):[];
 const close=()=>{if(open){setOpen(false);createButton.current?.focus();}else if(attributes){setAttributes(false);attributeButton.current?.focus();}else if(shapes){setShapes(false);shapeButton.current?.focus();}};
 const drawLabel=p.drawing?t('Отменить рисование'):t('Рисовать объект');
 return <div className="drawing-toolbar" aria-label={t('Инструменты рисования')} onKeyDown={e=>{if(e.key==='Escape'&&(open||attributes||shapes)){e.preventDefault();e.stopPropagation();close();}}}>
  <div className="drawing-tools" role="group" aria-label={t('Управление слоем')}>
   <div className="drawing-group">
    <button ref={createButton} type="button" disabled={!p.enabled||p.busy||p.drawing||p.pending} onClick={()=>{setAttributes(false);setShapes(false);setOpen(!open);}} aria-expanded={open} aria-controls={open?'drawing-create-panel':undefined} data-tool-help="draw-layer" aria-label={t('Новый рисуемый слой')} title={t('Новый рисуемый слой')}><Plus size={19} aria-hidden="true"/></button>
   </div>
   {p.source?<div className="drawing-group" role="group" aria-label={t('Инструменты рисования')}>
    <button type="button" disabled={p.drawing?false:!p.enabled||p.busy||p.pending} onClick={()=>{setShapes(false);p.drawing?p.onCancel():p.onDraw('free');}} aria-pressed={p.drawing} data-tool-help="draw" aria-label={drawLabel} title={drawLabel}>{p.drawing?<X size={19} aria-hidden="true"/>:<PenLine size={19} aria-hidden="true"/>}</button>
    {tools.length>0&&<button ref={shapeButton} type="button" disabled={!p.enabled||p.busy||p.pending||p.drawing} onClick={()=>{setOpen(false);setAttributes(false);setShapes(!shapes);}} aria-expanded={shapes} aria-controls={shapes?'drawing-shape-panel':undefined} data-tool-help="shapes" aria-label={t('Формы и кривые')} title={t('Формы и кривые')}><Shapes size={19} aria-hidden="true"/></button>}
    <button ref={attributeButton} type="button" disabled={p.busy||p.pending} onClick={()=>{setOpen(false);setShapes(false);setAttributes(!attributes);}} aria-expanded={attributes} aria-controls={attributes?'drawing-attributes-panel':undefined} data-tool-help="attributes" aria-label={t('Атрибуты объекта')} title={t('Атрибуты объекта')}><SlidersHorizontal size={19} aria-hidden="true"/></button>
    {p.pending&&<button type="button" disabled={p.busy||!p.enabled} onClick={p.onRetry} aria-label={t('Повторить сохранение')} title={t('Повторить сохранение')}><RefreshCw size={18} aria-hidden="true"/></button>}
   </div>:p.canEnable?<div className="drawing-group"><button type="button" disabled={!p.enabled||p.busy||p.pending} onClick={()=>{setOpen(false);setAttributes(false);setShapes(false);p.onEnable?.();}} data-tool-help="draw" aria-label={t("Добавить объекты")} title={t("Добавить объекты")}><PenLine size={19} aria-hidden="true"/></button></div>:p.selected?<div className="drawing-group drawing-readonly" role="img" aria-label={t('Только чтение')} title={t('Только чтение')}><Lock size={17} aria-hidden="true"/></div>:null}
  </div>
  {p.source&&shapes&&tools.length>0&&<div id="drawing-shape-panel" className="drawing-group drawing-shape-flyout" role="group" aria-label={t('Формы и кривые')}>{tools.map((tool,index)=>{const {Icon,label,hint}=shapeInfo[tool];return <button key={tool} ref={index===0?firstShape:undefined} type="button" data-tool-help={tool} data-drawing-tool={tool} aria-label={t(label)} title={t(hint)} onClick={()=>{setShapes(false);shapeButton.current?.focus();p.onDraw(tool);}}><Icon size={20} aria-hidden="true" className={tool==='ellipse'?'drawing-ellipse-icon':undefined}/></button>;})}</div>}
  {open&&<form id="drawing-create-panel" className="drawing-flyout" onSubmit={e=>{e.preventDefault();const clean=title.trim();if(clean){p.onCreate(clean,type);setOpen(false);setTitle('');}}}>
   <label>{t('Название слоя')}<input ref={titleInput} aria-label={t('Название рисуемого слоя')} value={title} onChange={e=>setTitle(e.target.value)} maxLength={100} required/></label>
   <label>{t('Геометрия')}<select aria-label={t('Геометрия рисуемого слоя')} value={type} onChange={e=>setType(e.target.value as DrawingGeometry)}><option value="point">{t('Точка')}</option><option value="line">{t('Линия')}</option><option value="polygon">{t('Полигон')}</option></select></label>
   <StudioButton className="primary" type="submit" disabled={!p.enabled||p.busy||!title.trim()}>{t('Создать')}</StudioButton>
  </form>}
  {p.source&&attributes&&<div id="drawing-attributes-panel" className="drawing-flyout"><label>{t('Название объекта')}<input value={p.name} onChange={e=>p.onName(e.target.value)} maxLength={100}/></label><label>{t('Примечание')}<input value={p.note} onChange={e=>p.onNote(e.target.value)} maxLength={300}/></label></div>}
 </div>
}
