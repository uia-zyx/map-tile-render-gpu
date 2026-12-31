import {StudioButton} from "../layout/StudioGlassControls";
import {useTranslation} from '../../i18n';
import {lazy,Suspense,useEffect,useRef,useState} from 'react';
import {ImagePlus,PenTool,X} from 'lucide-react';
import type {PatternStyle,Style} from '../../domain/types';
import {clamp} from '../../domain';
const SvgEditor=lazy(()=>import('./SvgEditor').then(m=>({default:m.SvgEditor})));
import {createHistory,makeShape,shapesSvg,INITIAL_STYLE} from '../../domain/style/svgEditorDomain';
export {shapesSvg} from '../../domain/style/svgEditorDomain';

type Asset={asset_id:string;width:number;height:number;nominal_size_px?:number;anchor?:'center'|'bottom'};
type BuiltinAsset=Asset&{id:string;title:string;kind:'point'|'polygon-pattern'};
const assetId=(s:unknown):s is string=>typeof s==='string'&&/^[0-9a-f]{64}$/.test(s);
const patternUrl=(id:string)=>'/patterns/'+encodeURIComponent(id);
const limit=512*1024;
export function SymbolAssetDialog({close,onAsset,prefix,libraryKind='polygon-pattern'}:{close:()=>void;onAsset:(a:Asset)=>void;prefix:string;libraryKind?:BuiltinAsset['kind']}){
 const {t,language}=useTranslation();
 const dialog=useRef<HTMLDialogElement>(null),[tab,setTab]=useState<'draw'|'upload'|'library'>('draw'),[history,setHistory]=useState(()=>createHistory([makeShape('circle',1,[[20,20],[44,44]],INITIAL_STYLE)!])),[file,setFile]=useState<File|null>(null),[asset,setAsset]=useState<Asset|null>(null),[busy,setBusy]=useState(false),[message,setMessage]=useState('');

 const active=useRef<AbortController|null>(null),[library,setLibrary]=useState<BuiltinAsset[]>([]);
 useEffect(()=>{const ctrl=new AbortController();fetch(prefix+'/builtin-symbols',{signal:ctrl.signal}).then(r=>r.ok?r.json():null).then(data=>{if(!ctrl.signal.aborted&&Array.isArray(data?.symbols))setLibrary(data.symbols.filter((a:BuiltinAsset)=>a&&a.kind===libraryKind&&assetId(a.asset_id)&&typeof a.title==='string'&&typeof a.id==='string'&&Number.isInteger(a.width)&&Number.isInteger(a.height)&&a.width>0&&a.width<=256&&a.height>0&&a.height<=256));}).catch(()=>{});return()=>ctrl.abort();},[prefix,libraryKind]);
 useEffect(()=>{dialog.current?.showModal();return()=>active.current?.abort();},[]);
 async function upload(){
  setMessage('');setAsset(null);let data:Blob;
  if(tab==='draw'){if(!history.present.length){setMessage('Нарисуйте хотя бы один символ');return;}try{data=new Blob([shapesSvg(history.present)],{type:'image/svg+xml'});}catch(e){setMessage(e instanceof Error?e.message:'Неподдерживаемая геометрия');return;}}else{if(!file){setMessage('Выберите SVG, PNG или JPEG');return;}const type=file.type||(/\.svg$/i.test(file.name)?'image/svg+xml':/\.png$/i.test(file.name)?'image/png':/\.jpe?g$/i.test(file.name)?'image/jpeg':'');if(!['image/svg+xml','image/png','image/jpeg'].includes(type)||file.size>limit){setMessage('Допустимы SVG/PNG/JPEG до 512 КБ');return;}data=file.slice(0,file.size,type);}
  if(data.size>limit){setMessage('Файл слишком большой');return;}
  const ctrl=new AbortController();active.current?.abort();active.current=ctrl;setBusy(true);
  try{const r=await fetch(prefix+'/patterns',{method:'POST',headers:{'Content-Type':data.type},body:data,signal:ctrl.signal});const a=await r.json();if(!r.ok||!assetId(a.asset_id)||!Number.isInteger(a.width)||!Number.isInteger(a.height)||a.width<1||a.width>256||a.height<1||a.height>256)throw Error('Сервер отклонил узор. Проверьте формат и ограничения.');setAsset(a);setMessage('Проверено сервером. Теперь можно выбрать этот узор.');}catch(e){if(!ctrl.signal.aborted)setMessage(e instanceof Error?e.message:'Ошибка загрузки');}finally{if(!ctrl.signal.aborted)setBusy(false);}
 }
 return <dialog ref={dialog} className={tab==='draw'?'pattern-modal svg-editor-modal':'pattern-modal'} aria-label={t("Редактор узора")} onCancel={e=>{e.preventDefault();close();}}>
  <div className="pattern-modal-header"><strong><PenTool size={18}/>{" "+t("Редактор узора")}</strong><StudioButton className="icon-btn" onClick={close} aria-label={t("Закрыть редактор")}><X size={20}/></StudioButton></div>
  <div className="tabs pattern-tabs"><button type="button" aria-pressed={tab==='draw'} disabled={busy} onClick={()=>{setTab('draw');setAsset(null);}}>{t("Нарисовать")}</button><button type="button" aria-pressed={tab==='upload'} disabled={busy} onClick={()=>{setTab('upload');setAsset(null);}}>{t("Загрузить SVG/PNG/JPEG")}</button>{library.length>0&&<button type="button" aria-pressed={tab==='library'} disabled={busy} onClick={()=>{setTab('library');setAsset(null);}}>{t("Библиотека")}</button>}</div>
  {tab==='library'?<div className="builtin-symbol-grid" aria-label={t("Библиотека символов")}>{library.map(a=><StudioButton type="button" className="secondary" key={a.id} aria-pressed={asset?.asset_id===a.asset_id} onClick={()=>{setAsset(a);setMessage(a.title);}} title={t(a.title)}><img loading="lazy" src={prefix+patternUrl(a.asset_id)} alt="" width={32} height={32}/><span>{t(a.title)}</span></StudioButton>)}</div>:tab==='draw'?<Suspense fallback={<small role="status" className="muted">{t('Загрузка…')}</small>}><SvgEditor history={history} disabled={busy} onHistory={h=>{setHistory(h);setAsset(null);setMessage('');}}/></Suspense>:<><p className="small muted">{t("SVG: фигуры и контуры, без CSS, ссылок, шрифтов, скриптов. Растр ≤ 256×256 px. Превью после проверки.")}</p><input type="file" accept="image/svg+xml,image/png,image/jpeg,.svg,.png,.jpg,.jpeg" aria-label={t("Файл узора")} disabled={busy} onChange={e=>{setFile(e.target.files?.[0]??null);setAsset(null);}}/></>}
  {(asset||message)&&<div className="pattern-upload-result">{asset&&<img src={prefix+patternUrl(asset.asset_id)} alt={t("Проверенный узор")}/>}{message&&<p className="small" role="status">{t(message)}</p>}</div>}<div className="pattern-modal-footer">{tab!=='library'&&<StudioButton className="secondary" disabled={busy} onClick={upload}><ImagePlus size={16}/> {busy?(t("Проверка…")):(t("Проверить и сохранить"))}</StudioButton>}<StudioButton className="primary" disabled={!asset||busy} onClick={()=>asset&&onAsset(asset)}>{t("Выбрать узор")}</StudioButton></div>
 </dialog>;
}
function RepeatPreview({p,prefix}:{p:PatternStyle;prefix:string}){
 const {t,language}=useTranslation();
 const canvas=useRef<HTMLCanvasElement>(null);
 useEffect(()=>{const c=canvas.current,ctx=c?.getContext('2d');if(!c||!ctx)return;let cancelled=false;ctx.clearRect(0,0,c.width,c.height);const img=new Image();img.onload=()=>{if(cancelled)return;const w=img.naturalWidth,h=img.naturalHeight;if(!w||!h||w>256||h>256)return;const src=document.createElement('canvas');src.width=w;src.height=h;const sc=src.getContext('2d');if(!sc)return;sc.drawImage(img,0,0);const data=sc.getImageData(0,0,w,h).data,out=ctx.createImageData(c.width,c.height),scale=p.size/Math.max(w,h),sw=w*scale,sh=h*scale,sx=sw+p.gap,sy=sh+p.gap,rad=p.angle*Math.PI/180,cos=Math.cos(rad),sin=Math.sin(rad),mod=(x:number,y:number)=>((x%y)+y)%y;for(let i=0;i<c.width*c.height;i++){let x=i%c.width+.5,y=Math.floor(i/c.width)+.5,u=mod(cos*x+sin*y,sx),v=mod(-sin*x+cos*y,sy);if(u>=sw||v>=sh)continue;const at=(Math.min(h-1,Math.floor(v/scale))*w+Math.min(w-1,Math.floor(u/scale)))*4;out.data.set(data.subarray(at,at+4),i*4);out.data[i*4+3]=Math.round(data[at+3]*p.opacity);}ctx.putImageData(out,0,0);};img.src=prefix+patternUrl(p.asset_id);return()=>{cancelled=true;img.onload=null;};},[p.asset_id,p.size,p.gap,p.angle,p.opacity,prefix]);
 return <canvas className="pattern-preview" width={256} height={74} ref={canvas} aria-label={t("Предпросмотр повторения узора")}/>;
}
export function PatternOptions({style,onChange,prefix=''}:{style:Style;onChange:(s:Partial<Style>)=>void;prefix?:string}){
 const {t,language}=useTranslation();
 const [open,setOpen]=useState(false),p=style.pattern;
 const change=(v:Partial<PatternStyle>)=>p&&onChange({pattern:{...p,...v}});
 function number(label:string,key:'size'|'gap'|'angle'|'opacity',min:number,max:number,step:number){return <label className="field">{label}<input type="number" min={min} max={max} step={step} value={p![key]} onChange={e=>{if(e.target.value!==''&&Number.isFinite(Number(e.target.value)))change({[key]:clamp(Number(e.target.value),min,max)});}}/></label>;}
 return <div className="pattern-options"><StudioButton data-tool-help="pattern" className="secondary wide" onClick={()=>setOpen(true)}><PenTool size={15}/> {p?(t("Заменить узор")):(t("Создать / загрузить узор"))}</StudioButton>{p&&<><RepeatPreview p={p} prefix={prefix}/><div className="field-grid">{number((t("Размер, px")),'size',2,128,1)}{number((t("Интервал, px")),'gap',0,128,1)}{number((t("Поворот, °")),'angle',0,360,1)}{number((t("Непрозрачность")),'opacity',0,1,.05)}</div><p className="small muted">{t("Предпросмотр повторения; «Применить» перерисует карту с глобальной привязкой узора и границами полигона.")}</p><StudioButton className="text-button" onClick={()=>onChange({pattern:null})}>{t("Убрать узор")}</StudioButton></>}{open&&<SymbolAssetDialog prefix={prefix} close={()=>setOpen(false)} onAsset={a=>{onChange({pattern:{asset_id:a.asset_id,size:p?.size??a.nominal_size_px??20,gap:p?.gap??6,angle:p?.angle??0,opacity:p?.opacity??1}});setOpen(false);}}/>}</div>;
}
