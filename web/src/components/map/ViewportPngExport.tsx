import {useEffect,useRef,useState} from 'react';
import {Download, X} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {type PngSelection,planViewportPng,exportViewportPng} from '../../domain/render/viewportPngExport';
import {renderHttpError,RenderHttpError,renderFailureMessage} from '../../domain/render/renderHttpError';
import {fetchSharedTile} from '../../domain/render/sharedTileFetch';
import type {Layer} from '../../domain/types';
import './viewportPngExport.css';

type Snapshot={selection:PngSelection;prefix:string;query:string;layers:Layer[];frame:Blob|null};
function download(blob:Blob,name:string){
 const url=URL.createObjectURL(blob),a=document.createElement('a');a.href=url;a.download=name;
 document.body.append(a);a.click();a.remove();setTimeout(()=>URL.revokeObjectURL(url),30_000);
}
export function ViewportPngExport({snapshot,frameReady,onOpen}:{snapshot:()=>Snapshot|null;frameReady:boolean;onOpen?:()=>void}){
 const {t}=useTranslation();
 const [open,setOpen]=useState(false),[busy,setBusy]=useState(false),[status,setStatus]=useState(''),[error,setError]=useState(false);
 const running=useRef<AbortController|null>(null);
 useEffect(()=>()=>{running.current?.abort();running.current=null;},[]);
 const run=async(mode:'frame'|'tile'|'group')=>{
  if(running.current)return;
  setError(false);setStatus('');
  const s=snapshot();
  if(!s){setError(true);setStatus(t('Карта ещё не готова.'));return;}
  if(mode==='frame'){
   if(!s.frame){setError(true);setStatus(t('Дождитесь готового кадра текущей области.'));return;}
   download(s.frame,'rustmap-viewport-z'+s.selection.z+'.png');setStatus(t('PNG сохранён.'));return;
  }
  const ctrl=new AbortController();running.current=ctrl;setBusy(true);
  try{
   const plan=planViewportPng(s.selection,mode==='tile'),first=plan.tiles[0];
   setStatus(t('Подготовка PNG…'));
   const blob=await exportViewportPng(plan,async(tile,signal)=>{
    const url=s.prefix+'/tiles3d/'+plan.z+'/'+tile.x+'/'+tile.y+'.png?'+s.query;
    const response=await fetchSharedTile(()=>fetch(url,{signal,credentials:'same-origin'}),signal,()=>!signal.aborted);
    if(!response||signal.aborted)throw new DOMException('Aborted','AbortError');
    const coordinate=plan.z+'/'+tile.x+'/'+tile.y;
    if(!response.ok||!response.headers.get('content-type')?.includes('image/png'))throw await renderHttpError(response,s.layers,'@'+coordinate);
    if(response.headers.get('x-map-partial')==='true')throw Error(t('Сервер вернул неполный тайл.')+' '+coordinate);
    return response.blob();
   },ctrl,(done,total)=>{if(running.current===ctrl)setStatus(t('Тайлы: {done}/{total}',{done,total}));});
   if(!ctrl.signal.aborted){download(blob,'rustmap-z'+plan.z+'-'+first.x+'-'+first.y+(mode==='group'?'-'+plan.width+'x'+plan.height:'')+'.png');setStatus(t('PNG сохранён.'));}
  }catch(e){if(running.current!==ctrl)return;const cancelled=e instanceof DOMException&&e.name==='AbortError';setError(!cancelled);setStatus(cancelled?t('Экспорт отменён.'):e instanceof RenderHttpError?'HTTP '+e.detail.status+': '+t(renderFailureMessage(e.detail)):t(e instanceof Error?e.message:'Не удалось собрать PNG.'));}
  finally{if(running.current===ctrl){running.current=null;setBusy(false);}}
 };
 return <div className="viewport-png-export">
  <button type="button" className="icon-btn viewport-png-button" title={t('Скачать PNG')} aria-label={t('Скачать PNG')} aria-expanded={open} onClick={()=>{if(!open)onOpen?.();setOpen(!open)}}><Download size={18}/></button>
  {open&&<div className="viewport-png-menu" role="group" aria-label={t('Скачать PNG')} onKeyDown={e=>{if(e.key==='Escape')setOpen(false);}}>
   <header><strong>{t('Скачать PNG')}</strong><button className="icon-btn" type="button" aria-label={t('Закрыть')} onClick={()=>setOpen(false)}><X size={15}/></button></header>
   <button type="button" className="secondary" disabled={busy||!frameReady} onClick={()=>void run('frame')}>{t('Готовый кадр без повторного рендера')}</button>
   <button type="button" className="secondary" disabled={busy} onClick={()=>void run('tile')}>{t('Центральный тайл · 256 × 256')}</button>
   <button type="button" className="secondary" disabled={busy} onClick={()=>void run('group')}>{t('Все видимые тайлы одним PNG')}</button>
   <small>{t('Группа сохраняется целыми тайлами в исходной пиксельной сетке, без элементов интерфейса.')}</small>
   {busy&&<button type="button" className="secondary" onClick={()=>running.current?.abort()}>{t('Отмена')}</button>}
   {status&&<span role={error?'alert':'status'} className={error?'notice warning':'notice'}>{status}</span>}
  </div>}
 </div>;
}
