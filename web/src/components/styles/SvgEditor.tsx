import {useTranslation} from '../../i18n';
import {useRef,useState} from 'react';
import type {PointerEvent,KeyboardEvent} from 'react';
import {MousePointer2,Square,Circle,Pencil,Minus,Undo2,Redo2,Copy,Trash2,ArrowUp,ArrowDown,Download,Upload,Grid3X3,RotateCw,FlipHorizontal2,FlipVertical2,Plus} from 'lucide-react';
import type {Shape,ShapeStyle,Tool,Point,History,Document} from '../../domain/style/svgEditorDomain';
import {EDGE,INITIAL_STYLE,MAX_HISTORY,MAX_SHAPES,MAX_PATH_POINTS,MAX_TOTAL_POINTS,MAX_SVG_BYTES,bounds,center,clamp,hasVertices,vertexPosition,moveVertex,insertVertex,removeVertex,countPoints,makeShape,normalizeShape,normalizedAngle,rotatePoint,translateShape,resizeShape,rotateShape,reorder,commitHistory,undoHistory,redoHistory,shapeAttributes,shapesSvg,parseEditableSvg,parseFlatIconSvg} from '../../domain/style/svgEditorDomain';
import {svgShapes,presetShape,mirrorShape,type SvgPreset} from '../../domain/style/svgShapeLibrary';
const toolLabels:Record<Tool,string>={select:'Выбрать / переместить',rect:'Прямоугольник',circle:'Круг',ellipse:'Эллипс',line:'Линия',path:'Свободный контур'};
type Drag={type:'draw';tool:Exclude<Tool,'select'>;id:number;start:Point;points:Point[];style:ShapeStyle}|{type:'move'|'resize'|'rotate';base:Shape;start:Point}|{type:'vertex';base:Shape;start:Point;index:number};
function ShapeView({shape,hit=false}:{shape:Shape;hit?:boolean}){
 const attrs=shapeAttributes(shape);
 if(hit){attrs.stroke='transparent';attrs.strokeWidth=Math.max(6,shape.width);attrs.fill=shape.kind==='rect'||shape.kind==='ellipse'||shape.fill?'transparent':'none';}
 const extra=hit?{pointerEvents:'all' as const}:undefined;
 switch(shape.kind){case 'rect':return <rect {...attrs} style={extra}/>;case 'ellipse':return <ellipse {...attrs} style={extra}/>;case 'line':return <line {...attrs} style={extra}/>;default:return <path {...attrs} style={extra}/>;}
}
function Numeric({name,value,min=0,max=64,step=.5,onChange,disabled=false}:{name:string;value:number;min?:number;max?:number;step?:number;onChange:(n:number)=>void;disabled?:boolean}){
 return <label className="field">{name}<input type="number" step={step} min={min} max={max} disabled={disabled} value={Math.round(value*100)/100} onChange={e=>{if(e.target.value!==''&&Number.isFinite(Number(e.target.value)))onChange(clamp(Number(e.target.value),min,max));}}/></label>;
}
export function SvgEditor({history,onHistory,disabled}:{history:History;onHistory:(h:History)=>void;disabled:boolean}){
 const {t,language}=useTranslation();
 const shapes=history.present,[tool,setTool]=useState<Tool>('circle'),[selected,setSelected]=useState<number|null>(null),[defaults,setDefaults]=useState<ShapeStyle>(INITIAL_STYLE),[grid,setGrid]=useState(true),[snap,setSnap]=useState(false),[zoom,setZoom]=useState(1),[message,setMessage]=useState('');
 const [preset,setPreset]=useState<SvgPreset>('triangle'),[vertexMode,setVertexMode]=useState(false),[vertexIndex,setVertexIndex]=useState(0);
 const [draft,setDraft]=useState<Shape|null>(null),drag=useRef<Drag|null>(null),working=useRef<Shape|null>(null),nextId=useRef(2),fileRef=useRef<HTMLInputElement>(null);
 const active=shapes.find(s=>s.id===selected),b=active?bounds(active):null,style=active&&tool==='select'?active:defaults;
 const editingVertices=tool==='select'&&vertexMode&&!!active&&hasVertices(active);
 const chosenIndex=active?clamp(vertexIndex,0,active.points.length-1):0;
 const shownVertexShape=draft&&draft.id===active?.id?draft:active;
 const chosenPoint=editingVertices&&shownVertexShape?vertexPosition(shownVertexShape,chosenIndex):null;
 const resetVertices=()=>{setVertexMode(false);setVertexIndex(0);};
 const allocate=()=>{const max=Math.max(0,...shapes.map(s=>s.id),nextId.current-1);nextId.current=max+2;return max+1;};
 const commit=(next:Document)=>{const h=commitHistory(history,next);if(h!==history){onHistory(h);setMessage('');}};
 const edit=(change:Partial<Shape>)=>{if(!active)return;const next=normalizeShape({...active,...change});if(next)commit(shapes.map(s=>s.id===active.id?next:s));};
 const editStyle=(change:Partial<ShapeStyle>)=>{if(tool==='select'&&active){edit(change);return;}const next={...defaults,...change};if(next.stroke||next.fill)setDefaults(next);};
 const replace=(shape:Shape)=>commit(shapes.map(s=>s.id===shape.id?shape:s));
 const switchTool=(t:Tool)=>{setTool(t);setMessage('');resetVertices();if(t!=='select')setSelected(null);};
 function changeVertex(p:Point){if(!editingVertices||!active)return;const next=moveVertex(active,chosenIndex,p);
  if(next)replace(next);else setMessage('Точка за пределами допустимой фигуры.');}
 function addVertex(){if(!editingVertices||!active||countPoints(shapes)>=MAX_TOTAL_POINTS)return;
  const next=insertVertex(active,chosenIndex);if(next){replace(next.shape);setVertexIndex(next.index);}else setMessage('Нельзя добавить точку на этом отрезке.');}
 function deleteVertex(){if(!editingVertices||!active)return;const next=removeVertex(active,chosenIndex);
  if(next){replace(next);setVertexIndex(Math.min(chosenIndex,next.points.length-1));}else setMessage('Нельзя удалить точку: фигура должна оставаться корректной.');}
 function insertPreset(){if(shapes.length>=MAX_SHAPES)return;const shape=presetShape(preset,allocate(),defaults);if(!shape||countPoints(shapes)+shape.points.length>MAX_TOTAL_POINTS){setMessage('Достигнут предел фигур или точек.');return;}commit([...shapes,shape]);setSelected(shape.id);setTool('select');resetVertices();}
 const undo=()=>{const h=undoHistory(history);if(h!==history)onHistory(h);};
 const redo=()=>{const h=redoHistory(history);if(h!==history)onHistory(h);};
 const remove=()=>{if(active){commit(shapes.filter(s=>s.id!==active.id));setSelected(null);resetVertices();}};
 function duplicate(){if(!active)return;if(shapes.length>=MAX_SHAPES||countPoints(shapes)+active.points.length>MAX_TOTAL_POINTS){setMessage('Достигнут предел фигур или точек.');return;}
  const copy={...translateShape(active,3,3),id:allocate()};commit([...shapes,copy]);setSelected(copy.id);setTool('select');resetVertices();
 }
 function pointer(e:PointerEvent<SVGSVGElement>):Point{
  const ctm=e.currentTarget.getScreenCTM();
  let x=0,y=0;
  if(ctm){const p=new DOMPoint(e.clientX,e.clientY).matrixTransform(ctm.inverse());x=p.x;y=p.y;}
  else{const r=e.currentTarget.getBoundingClientRect();x=(e.clientX-r.left)/r.width*EDGE;y=(e.clientY-r.top)/r.height*EDGE;}
  const q=(v:number)=>snap?clamp(Math.round(v/4)*4,0,EDGE):Math.round(clamp(v,0,EDGE)*100)/100;
  return [q(x),q(y)];
 }
 function setWorking(shape:Shape|null){working.current=shape;setDraft(shape);}
 function start(e:PointerEvent<SVGSVGElement>){
  if(disabled||e.button!==0||drag.current)return;
  const point=pointer(e);
  if(tool!=='select'){
   if(shapes.length>=MAX_SHAPES||countPoints(shapes)>=MAX_TOTAL_POINTS-1){setMessage('Достигнут предел фигур или точек.');return;}
   const style={...defaults};if(tool==='path'&&style.stroke===null)style.stroke=style.fill??'#000000';
   const id=allocate();drag.current={type:'draw',tool,id,start:point,points:[point],style};setWorking(null);
  }else{
   const target=e.target as Element,handle=target.closest('[data-handle]')?.getAttribute('data-handle');
   const vertexGrip=target.closest('[data-vertex-index]')?.getAttribute('data-vertex-index');
   if(vertexGrip!=null&&editingVertices&&active){
    const index=Number(vertexGrip);if(!Number.isInteger(index)||index<0||index>=active.points.length)return;
    setVertexIndex(index);drag.current={type:'vertex',base:active,start:point,index};setWorking(active);
   }else{
    const id=Number(target.closest('[data-shape-id]')?.getAttribute('data-shape-id'));
    const shape=handle&&active?active:shapes.find(s=>s.id===id);
    if(!shape){setSelected(null);resetVertices();return;}
    // Point editing must not accidentally translate the whole selected path.
    if(editingVertices&&shape.id===active?.id){e.currentTarget.focus();return;}
    if(shape.id!==selected)resetVertices();
    setSelected(shape.id);drag.current={type:handle==='resize'?'resize':handle==='rotate'?'rotate':'move',base:shape,start:point};setWorking(shape);
   }
  }
  e.currentTarget.focus();e.currentTarget.setPointerCapture(e.pointerId);
 }
 function move(e:PointerEvent<SVGSVGElement>){
  const d=drag.current;if(!d)return;const point=pointer(e);
  if(d.type==='draw'){
   if(d.tool==='path'){
    const last=d.points.at(-1)!;if(Math.hypot(point[0]-last[0],point[1]-last[1])<.7)return;
    if(d.points.length>=Math.min(MAX_PATH_POINTS,MAX_TOTAL_POINTS-countPoints(shapes)))return;
    d.points=[...d.points,point];setWorking(makeShape(d.tool,d.id,d.points,d.style));
   }else setWorking(makeShape(d.tool,d.id,[d.start,point],d.style));
  }else if(d.type==='vertex'){
   const original=vertexPosition(d.base,d.index),q=(v:number)=>snap?clamp(Math.round(v/4)*4,0,EDGE):clamp(v,0,EDGE);
   const next=moveVertex(d.base,d.index,[q(original[0]+point[0]-d.start[0]),q(original[1]+point[1]-d.start[1])]);
   if(next)setWorking(next);
  }else if(d.type==='move')setWorking(translateShape(d.base,point[0]-d.start[0],point[1]-d.start[1]));
  else if(d.type==='resize'){const c=center(d.base),local=rotatePoint(point,c,-d.base.angle);setWorking(resizeShape(d.base,2*Math.abs(local[0]-c[0]),2*Math.abs(local[1]-c[1])));}
  else{const c=center(d.base),bearing=(p:Point)=>Math.atan2(p[1]-c[1],p[0]-c[0])*180/Math.PI;const angle=normalizedAngle(d.base.angle+bearing(point)-bearing(d.start));setWorking(rotateShape(d.base,snap?Math.round(angle/15)*15:angle));}
 }
 function end(){
  const d=drag.current,s=working.current;drag.current=null;setWorking(null);if(!d||!s)return;
  if(d.type==='draw'){commit([...shapes,s]);setSelected(s.id);/* keep the drawing tool for a series of shapes */}else replace(s);
 }
 function cancel(){drag.current=null;setWorking(null);}
 function keyboard(e:KeyboardEvent<SVGSVGElement>){
  if(disabled||drag.current)return;if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='z'){e.preventDefault();e.shiftKey?redo():undo();return;}
  if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='y'){e.preventDefault();redo();return;}
  if(!active)return;
  if(editingVertices&&e.key==='Escape'){e.preventDefault();e.stopPropagation();resetVertices();return;}
  if(e.key==='Delete'||e.key==='Backspace'){e.preventDefault();editingVertices?deleteVertex():remove();return;}
  const n=e.shiftKey?4:1,dirs:Record<string,Point>={ArrowLeft:[-n,0],ArrowRight:[n,0],ArrowUp:[0,-n],ArrowDown:[0,n]};
  if(dirs[e.key]){e.preventDefault();const [dx,dy]=dirs[e.key];
   if(editingVertices){const p=vertexPosition(active,chosenIndex);changeVertex([p[0]+dx,p[1]+dy]);}
   else replace(translateShape(active,dx,dy));
  }
 }
 async function importFile(file:File|null){
  if(!file)return;try{if(file.size>MAX_SVG_BYTES)throw Error('SVG превышает 64 КиБ.');
   const xml=await file.text();let doc:Document,normalized=false;try{doc=parseEditableSvg(xml);}catch{doc=parseFlatIconSvg(xml);normalized=true;}commit(doc);nextId.current=Math.max(nextId.current,doc.length+1);setSelected(null);setTool('select');resetVertices();setMessage(normalized?'SVG приведён к холсту; кривые преобразованы в точки. Можно отменить импорт.':'Редактируемый SVG открыт. Можно отменить импорт.');
  }catch(e){setMessage(e instanceof Error?e.message:'Не удалось открыть SVG.');}finally{if(fileRef.current)fileRef.current.value='';}
 }
 function exportFile(){try{const blob=new Blob([shapesSvg(shapes)],{type:'image/svg+xml'}),url=URL.createObjectURL(blob),a=document.createElement('a');a.href=url;a.download='map-symbol.svg';a.click();setTimeout(()=>URL.revokeObjectURL(url),1000);}catch(e){setMessage(e instanceof Error?e.message:'Не удалось сохранить SVG.');}}
 const previewShapes=drag.current?.type==='draw'?(draft?[...shapes,draft]:shapes):draft?shapes.map(s=>s.id===draft.id?draft:s):shapes;
 const selection=tool==='select'&&(draft&&drag.current?.type!=='draw'?draft:active);
 const selectionBounds=selection?bounds(selection):null;
 const toggleFill=(checked:boolean)=>{editStyle({fill:checked?style.fill??'#427044':null});};
 const toggleStroke=(checked:boolean)=>{editStyle({stroke:checked?style.stroke??'#243d36':null});};
 return <div className="svg-editor">
  <p className="small muted">{t("Выберите инструмент и рисуйте. Для изменения выберите фигуру на холсте или в списке. До {limit} фигур.",{limit:MAX_SHAPES})}</p>
  <div className="svg-editor-toolbar">
   <label className="field">{t("Фигура")}<select value={tool} disabled={disabled} onChange={e=>switchTool(e.target.value as Tool)}>{Object.entries(toolLabels).map(([v,n])=><option key={v} value={v}>{t(n)}</option>)}</select></label>
   <div className="svg-tools" aria-label={t("Инструменты рисования")}>
    {([['select',MousePointer2],['rect',Square],['circle',Circle],['ellipse',Circle],['line',Minus],['path',Pencil]] as const).map(([v,Icon])=><button type="button" className="secondary" disabled={disabled} aria-pressed={tool===v} onClick={()=>switchTool(v)} aria-label={t(toolLabels[v])} title={t(toolLabels[v])} key={v}><Icon size={16}/></button>)}
   </div>
   <div className="svg-tools svg-history"><button type="button" className="secondary" disabled={disabled||!history.past.length} onClick={undo}><Undo2 size={15}/>{" "+t("Отменить действие")}</button><button type="button" className="secondary" disabled={disabled||!history.future.length} onClick={redo}><Redo2 size={15}/>{" "+t("Повторить")}</button></div>
  </div>
  <div className="svg-preset-row"><label className="field">{t('Готовая фигура')}<select value={preset} onChange={e=>setPreset(e.target.value as SvgPreset)} disabled={disabled}>{Object.entries(svgShapes).map(([v,n])=><option key={v} value={v}>{t(n)}</option>)}</select></label><svg viewBox="0 0 64 64" width="36" height="36" aria-hidden="true">{(()=>{const s=presetShape(preset,1,defaults);return s&&<ShapeView shape={s}/>})()}</svg><button type="button" className="secondary" disabled={disabled||shapes.length>=MAX_SHAPES} onClick={insertPreset}><Plus size={16}/> {t('Добавить фигуру')}</button></div>
  <div className="svg-editor-layout">
   <section className="svg-workspace">
    <div className="svg-view-controls">
     <label className="checkbox-row"><input type="checkbox" checked={grid} onChange={e=>setGrid(e.target.checked)}/><Grid3X3 size={15}/>{" "+t("Сетка")}</label>
     <label className="checkbox-row"><input type="checkbox" checked={snap} onChange={e=>setSnap(e.target.checked)}/>{" "+t("Привязка к сетке")}</label>
     <label className="field">{t("Масштаб просмотра")}<select value={zoom} onChange={e=>setZoom(Number(e.target.value))}><option value={1}>100%</option><option value={1.5}>150%</option><option value={2}>200%</option></select></label>
    </div>
    <div className="svg-scroll-viewport">
     <svg className="pattern-canvas svg-edit-canvas" style={{width:240*zoom,height:240*zoom,cursor:tool==='select'?(editingVertices?'default':'move'):'crosshair'}} tabIndex={0} aria-label={t("Холст узора")} viewBox="0 0 64 64" onPointerDown={start} onPointerMove={move} onPointerUp={end} onPointerCancel={cancel} onKeyDown={keyboard}>
      {grid&&<g pointerEvents="none" stroke="#90a4ae" strokeWidth=".2" opacity=".65">{Array.from({length:15},(_,i)=>(i+1)*4).map(n=><path key={n} d={`M${n} 0V64 M0 ${n}H64`} />)}</g>}
      {previewShapes.map(s=><g key={s.id} data-shape-id={s.id}><ShapeView shape={s}/>{tool==='select'&&<ShapeView shape={s} hit/>}</g>)}
      {selection&&selectionBounds&&<g transform={`rotate(${selection.angle} ${selectionBounds.cx} ${selectionBounds.cy})`}>
       {editingVertices?selection.points.map((p,i)=>({p,i})).sort((a,b)=>Number(a.i===chosenIndex)-Number(b.i===chosenIndex)).map(({p,i})=><g key={i} data-vertex-index={i} aria-hidden="true" style={{cursor:'move'}}>
        <circle cx={p[0]} cy={p[1]} r="2.8" fill="transparent"/>
        <circle cx={p[0]} cy={p[1]} r={i===chosenIndex?1.5:1.05} fill={i===chosenIndex?'#14839a':'#fff'} stroke="#14839a" strokeWidth=".55" pointerEvents="none"><title>{t("Вершина {index}",{index:i+1})}</title></circle>
       </g>):<><rect x={selectionBounds.x0-.5} y={selectionBounds.y0-.5} width={Math.max(1,selectionBounds.w+1)} height={Math.max(1,selectionBounds.h+1)} fill="none" stroke="#14839a" strokeWidth=".5" strokeDasharray="1.5 1" pointerEvents="none"/>
       <rect data-handle="resize" x={selectionBounds.x1-1.6} y={selectionBounds.y1-1.6} width={3.2} height={3.2} fill="#fff" stroke="#14839a" strokeWidth=".6" style={{cursor:'nwse-resize'}}><title>{t("Изменить размер от центра")}</title></rect>
       <circle data-handle="resize" cx={selectionBounds.x1} cy={selectionBounds.y1} r="3" fill="transparent" style={{cursor:'nwse-resize'}}/>
       <line x1={selectionBounds.cx} y1={selectionBounds.y0} x2={selectionBounds.cx} y2={selectionBounds.y0>=8?selectionBounds.y0-5:selectionBounds.y1+5} stroke="#14839a" strokeWidth=".6" pointerEvents="none"/>
       <circle data-handle="rotate" cx={selectionBounds.cx} cy={selectionBounds.y0>=8?selectionBounds.y0-5:selectionBounds.y1+5} r="1.8" fill="#14839a" style={{cursor:'grab'}}><title>{t("Повернуть фигуру")}</title></circle>
       <circle data-handle="rotate" cx={selectionBounds.cx} cy={selectionBounds.y0>=8?selectionBounds.y0-5:selectionBounds.y1+5} r="3.5" fill="transparent" style={{cursor:'grab'}}/>
       </>}
      </g>}
     </svg>
    </div>
    <div className="svg-preview-row"><svg viewBox="0 0 64 64" width="64" height="64" aria-label={t("Предпросмотр SVG")}>{previewShapes.map(s=><ShapeView key={s.id} shape={s}/>)}</svg><div><strong>{t("Предпросмотр")}</strong><small>{t("{used} / {limit} фигур · {points} / {pointLimit} точек",{used:shapes.length,limit:MAX_SHAPES,points:countPoints(shapes),pointLimit:MAX_TOTAL_POINTS})}</small></div></div>
   </section>
   <aside className="svg-inspector">
    <section className="style-block"><div className="block-heading">{tool==='select'&&active?(t("Свойства фигуры")):(t("Стиль новой фигуры"))}</div>
     <div className="svg-paint-row"><label className="checkbox-row"><input type="checkbox" checked={!!style.stroke} disabled={disabled||!style.fill||tool==='line'||tool==='select'&&active?.kind==='line'} onChange={e=>toggleStroke(e.target.checked)}/>{" "+t("Контур")}</label><input type="color" aria-label={t("Цвет контура SVG")} disabled={disabled||!style.stroke} value={style.stroke??'#243d36'} onChange={e=>editStyle({stroke:e.target.value})}/></div>
     <Numeric name={t("Толщина")} value={style.width} min={.5} max={12} step={.5} disabled={disabled||!style.stroke} onChange={width=>editStyle({width})}/>
     <div className="svg-paint-row"><label className="checkbox-row"><input type="checkbox" checked={!!style.fill} disabled={disabled||!style.stroke||tool==='line'||tool==='select'&&active?.kind==='line'} onChange={e=>toggleFill(e.target.checked)}/>{" "+t("Заливка")}</label><input type="color" aria-label={t("Цвет заливки SVG")} disabled={disabled||!style.fill} value={style.fill??'#427044'} onChange={e=>editStyle({fill:e.target.value})}/></div>
     {tool==='select'&&active&&b&&<><div className="field-grid"><Numeric name={t("Центр X")} value={b.cx} disabled={disabled} onChange={x=>replace(translateShape(active,x-b.cx,0))}/><Numeric name={t("Центр Y")} value={b.cy} disabled={disabled} onChange={y=>replace(translateShape(active,0,y-b.cy))}/><Numeric name={t("Ширина")} value={b.w} min={0} disabled={disabled||b.w===0} onChange={w=>replace(resizeShape(active,w,b.h))}/><Numeric name={t("Высота")} value={b.h} min={0} disabled={disabled||b.h===0} onChange={h=>replace(resizeShape(active,b.w,h))}/></div><div className="svg-angle"><Numeric name={t("Поворот, °")} value={active.angle} max={359.99} step={1} disabled={disabled} onChange={angle=>edit({angle})}/><button type="button" className="secondary" disabled={disabled} aria-label={t("Повернуть на 90 градусов")} onClick={()=>replace(rotateShape(active,active.angle+90))}><RotateCw size={16}/></button></div></>}
    </section>
    {tool==='select'&&active&&hasVertices(active)&&<section className="style-block"><div className="block-heading">{t("Точки линии / контура")}</div>
     <button type="button" className="secondary wide" disabled={disabled} aria-pressed={editingVertices} onClick={()=>{setVertexMode(!editingVertices);setVertexIndex(0);setMessage('');}}>{t("Вершины")}</button>
     {editingVertices&&chosenPoint&&<>
      <label className="field">{t("Вершина")}<select aria-label={t("Вершина SVG")} value={chosenIndex} disabled={disabled} onChange={e=>setVertexIndex(Number(e.target.value))}>{active.points.map((_,i)=><option key={i} value={i}>{t("{index} из {count}",{index:i+1,count:active.points.length})}</option>)}</select></label>
      <div className="field-grid"><Numeric name={t("X вершины")} value={chosenPoint[0]} min={-EDGE} max={2*EDGE} step={.1} disabled={disabled} onChange={x=>changeVertex([x,chosenPoint[1]])}/><Numeric name={t("Y вершины")} value={chosenPoint[1]} min={-EDGE} max={2*EDGE} step={.1} disabled={disabled} onChange={y=>changeVertex([chosenPoint[0],y])}/></div>
      {active.kind==='path'&&<div className="svg-tools"><button type="button" className="secondary" disabled={disabled||active.points.length>=MAX_PATH_POINTS||countPoints(shapes)>=MAX_TOTAL_POINTS} onClick={addVertex}>{t("Добавить точку")}</button><button type="button" className="secondary" disabled={disabled||active.points.length<=(active.fill?3:2)} onClick={deleteVertex}>{t("Удалить точку")}</button></div>}
      <p className="small muted">{t("Точки: перетаскивание, X/Y или стрелки (Shift — крупный шаг). Контур: разделить отрезок или удалить точку.")}</p>
     </>}
    </section>}
    <section className="style-block"><div className="block-heading">{t("Фигуры и порядок")}</div>
     <div className="svg-layer-list" aria-label={t("Список фигур")}>{[...shapes].reverse().map(s=><button type="button" className="secondary" key={s.id} aria-pressed={selected===s.id&&tool==='select'} disabled={disabled} onClick={()=>{setSelected(s.id);setTool('select');resetVertices();}}><svg viewBox="0 0 64 64" width="24" height="24" aria-hidden="true"><ShapeView shape={s}/></svg><span>{t(toolLabels[s.kind])} {shapes.indexOf(s)+1}</span></button>)}</div>
     <div className="svg-tools svg-layer-actions"><button type="button" className="secondary" disabled={disabled||!active||shapes.at(-1)?.id===active.id} onClick={()=>active&&commit(reorder(shapes,active.id,1))} aria-label={t("Поднять фигуру")}><ArrowUp size={15}/></button><button type="button" className="secondary" disabled={disabled||!active||shapes[0]?.id===active.id} onClick={()=>active&&commit(reorder(shapes,active.id,-1))} aria-label={t("Опустить фигуру")}><ArrowDown size={15}/></button><button type="button" className="secondary" disabled={disabled||!active} onClick={duplicate} aria-label={t("Дублировать фигуру")}><Copy size={15}/></button><button type="button" className="secondary" disabled={disabled||!active} aria-label={t('Отразить горизонтально')} onClick={()=>active&&replace(mirrorShape(active,'x'))}><FlipHorizontal2 size={15}/></button><button type="button" className="secondary" disabled={disabled||!active} aria-label={t('Отразить вертикально')} onClick={()=>active&&replace(mirrorShape(active,'y'))}><FlipVertical2 size={15}/></button><button type="button" className="secondary" disabled={disabled||!active} onClick={remove} aria-label={t("Удалить фигуру")}><Trash2 size={15}/></button></div>
    </section>
   </aside>
  </div>
  <div className="svg-doc-actions"><button type="button" className="secondary" disabled={disabled||!shapes.length} onClick={()=>{commit([]);setSelected(null);resetVertices();}}>{t("Очистить")}</button><button type="button" className="secondary" disabled={disabled} onClick={()=>fileRef.current?.click()}><Upload size={15}/>{" "+t("Открыть редактируемый SVG")}</button><input ref={fileRef} type="file" accept=".svg,image/svg+xml" aria-label={t("Редактируемый SVG")} className="svg-hidden-input" onChange={e=>void importFile(e.target.files?.[0]??null)}/><button type="button" className="secondary" disabled={disabled||!shapes.length} onClick={exportFile}><Download size={15}/>{" "+t("Скачать SVG")}</button></div>
  {message&&<p role="status" className="small">{t(message)}</p>}
  <p className="small muted">{t("История до {count} действий, стрелки/Delete — правка, Ctrl/⌘+Z — отмена. Холст 64×64, края обрезаются. Импорт набора сохраняет фигуры и стиль; другой SVG можно загрузить отдельно.",{count:MAX_HISTORY})}</p>
 </div>;
}
