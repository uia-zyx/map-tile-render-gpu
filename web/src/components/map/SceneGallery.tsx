import {useEffect,useRef,useState} from 'react';
import {useTranslation} from '../../i18n';
import type {HomeView} from '../../domain/types';
import type {ObliqueCamera} from './ObliqueControls';
import {isScenePresets,presetCamera,primaryScenePresets,photoPresetIds,type PresetContext} from './scenePresets';
type Item={id:string;title:string;file:string;variant?:string;width:number;height:number;sha256:string;backend?:string;terrain?:string;available?:boolean;params?:Record<string,unknown>};
type Catalog={version:1;synthetic:true;items:Item[];attribution?:string};
type Preview={id:string;title:string;url:string;terrain:string;backend:string;imagery:boolean;tile:string;effectiveGsd:string};
type Props={prefix:string;layers:string[];getView?:()=>HomeView;defaults:ObliqueCamera;context:PresetContext;params:(camera:ObliqueCamera,layers:string[])=>URLSearchParams;revision?:string};
const valid=(v:unknown):v is Catalog=>{
 const c=v as Catalog;
 return !!c&&c.version===1&&c.synthetic===true&&Array.isArray(c.items)&&c.items.length<=256&&c.items.every(i=>typeof i.title==='string'&&typeof i.file==='string'&&/^[A-Za-z0-9][A-Za-z0-9_.-]{0,123}\.png$/.test(i.file)&&!i.file.includes('..')&&typeof i.sha256==='string'&&/^[a-f0-9]{64}$/i.test(i.sha256));
};
export function previewTile(view:HomeView|undefined):{z:number;x:number;y:number}|null{
 if(!view||![view.lon,view.lat,view.zoom].every(Number.isFinite)||Math.abs(view.lon)>180||Math.abs(view.lat)>90)return null;
 const z=Math.max(1,Math.min(22,Math.floor(view.zoom))),n=2**z,lat=Math.max(-85.05112878,Math.min(85.05112878,view.lat))*Math.PI/180;
 const clamp=(v:number)=>Math.max(0,Math.min(n-1,Math.floor(v)));
 return {z,x:clamp((view.lon+180)/360*n),y:clamp((1-Math.asinh(Math.tan(lat))/Math.PI)/2*n)};
}
const tileKey=(view:HomeView|undefined)=>{const a=previewTile(view);return a?a.z+'/'+a.x+'/'+a.y:''};
const primaryEntry=(i:Item)=>photoPresetIds.some(id=>i.variant===id);
const pngSignature=async(blob:Blob)=>{const v=new Uint8Array(await blob.slice(0,8).arrayBuffer());return v.length===8&&v.every((b,i)=>b===[137,80,78,71,13,10,26,10][i])};
export function SceneGallery(props:Props){
 const {t,language}=useTranslation(),[open,setOpen]=useState(false),[catalog,setCatalog]=useState<Catalog|null>(null),[missing,setMissing]=useState(false),[active,setActive]=useState<Item|null>(null);
 const [previews,setPreviews]=useState<Preview[]>([]),[selected,setSelected]=useState<Preview|null>(null),[busy,setBusy]=useState(false),[status,setStatus]=useState('');
 const run=useRef<AbortController|null>(null),urls=useRef<string[]>([]),latest=useRef(props);latest.current=props;
 const scope=props.prefix+'|'+(props.revision??'')+'|'+props.layers.join(',')+'|'+props.context.live;
 const clear=()=>{run.current?.abort();run.current=null;urls.current.forEach(URL.revokeObjectURL);urls.current=[];setPreviews([]);setSelected(null);setBusy(false);setStatus('')};
 useEffect(()=>{clear();return()=>{run.current?.abort();urls.current.forEach(URL.revokeObjectURL);urls.current=[]}},[open,scope]);
 useEffect(()=>{if(!open)return;const controller=new AbortController();setMissing(false);setCatalog(null);setActive(null);
 fetch('/scene3d/gallery/catalog.json',{signal:controller.signal}).then(r=>{if(!r.ok)throw new Error('Gallery unavailable');return r.json()}).then(v=>{if(!controller.signal.aborted&&valid(v)&&v.items.some(i=>i.available!==false&&primaryEntry(i)))setCatalog({...v,items:v.items.filter(primaryEntry)});else if(!controller.signal.aborted)setMissing(true)}).catch(()=>{if(!controller.signal.aborted)setMissing(true)});
 return()=>controller.abort();
 },[open]);
 const generate=async()=>{
  clear();const p=latest.current,view=p.getView?.(),tile=previewTile(view);if(!tile||p.context.live||!p.layers.length){setStatus(t('Недоступен текущий регион 3D PNG.'));return;}
  const ctrl=new AbortController();run.current=ctrl;setBusy(true);
  const key=tileKey(view),scopeKey=scope;let failed=0,produced=0;
  const validRun=()=>!ctrl.signal.aborted&&run.current===ctrl&&tileKey(latest.current.getView?.())===key&&latest.current.prefix+'|'+(latest.current.revision??'')+'|'+latest.current.layers.join(',')+'|'+latest.current.context.live===scopeKey;
  // A pan within the same tile is harmless; a new tile/region cancels the batch.
  const watcher=window.setInterval(()=>{if(!validRun()&&!ctrl.signal.aborted){ctrl.abort();if(run.current===ctrl){urls.current.forEach(URL.revokeObjectURL);urls.current=[];setPreviews([]);setSelected(null);}}},250);
  try{
   const res=await fetch('/scene3d/gallery/presets.json',{signal:ctrl.signal});const data:unknown=await res.json();
   if(!res.ok||!isScenePresets(data))throw new Error('Presets unavailable');
   const profiles=primaryScenePresets(data);
   for(const preset of profiles){
    if(!validRun())break;
    const id=preset.id;
    const camera=presetCamera(preset,p.defaults,{...p.context,live:false,zoom:tile.z});
    if(!camera){failed++;continue;}
    setStatus(t('Генерируем PNG…')+' '+(produced+failed+1)+'/'+profiles.length+' · '+(language==='ru'?preset.title_ru:preset.title));
    // At most one existing native render is admitted by this gallery at a
    // time. Requests are scoped to the current saved project and real tile.
    const request=new AbortController(),abort=()=>request.abort();
    // Do not impose an independent 25-second gallery deadline. Dense scenes
    // use the actual render-server limits and the explicit operator cancel.
    ctrl.signal.addEventListener('abort',abort,{once:true});
    try{
     const query=p.params({...camera,gsdLatitude:Math.max(-85.051129,Math.min(85.051129,view!.lat))},p.layers);const response=await fetch(p.prefix+'/tiles3d/'+tile.z+'/'+tile.x+'/'+tile.y+'.png?'+query,{signal:request.signal});
     if(!response.ok||!response.headers.get('content-type')?.includes('image/png'))throw new Error('Native render unavailable');
     const blob=await response.blob();if(blob.size>8*1024*1024||!await pngSignature(blob))throw new Error('Invalid native PNG');
     if(!validRun())break;
     const item:Preview={id,title:language==='ru'?preset.title_ru:preset.title,url:URL.createObjectURL(blob),terrain:response.headers.get('X-Map-3D-Terrain')??'unknown',backend:response.headers.get('X-Map-3D-Backend')??'unknown',imagery:(response.headers.get('X-Map-Imagery')??'').startsWith('georeferenced-raster-drape'),tile:key,effectiveGsd:response.headers.get('X-Map-3D-GSD-Effective-Ground-M')??''};
     urls.current.push(item.url);produced++;setPreviews(old=>[...old,item]);setSelected(old=>old??item);
    }catch{if(validRun())failed++}
    finally{ctrl.signal.removeEventListener('abort',abort)}
   }
   if(validRun())setStatus(t('Готово')+': '+produced+(failed?' · '+t('Недоступно')+': '+failed:''));
  }catch{if(validRun())setStatus(t('Не удалось получить параметры примера.'))}
  finally{window.clearInterval(watcher);if(run.current===ctrl){run.current=null;setBusy(false);if(ctrl.signal.aborted)setStatus(t('Генерация остановлена.'));}}
 };
 const terrainLabel=(item:Preview)=>item.terrain==='dem'?t('Рельеф из выбранного DEM'):item.terrain==='flat-preview'||item.terrain==='flat'?t('Без измеренного рельефа'):t('Рельеф не подтверждён');
 return <section className="scene-gallery"><button className="secondary wide" type="button" aria-expanded={open} onClick={()=>setOpen(!open)}>{t('Галерея примера 3D')}</button>
 {open&&<div className="scene-gallery-body">
 <small>{t('Синтетические рендеры, не спутниковые снимки.')}</small>
 <small>{t('Создайте примеры из текущего сохранённого проекта и вида карты. Это не снимки со спутника.')}</small>
 <button className="secondary wide" type="button" disabled={busy||props.context.live||!props.getView||!props.layers.length} onClick={()=>void generate()}>{t(busy?'Генерируем PNG…':'Сгенерировать примеры текущего региона')}</button>
 {busy&&<button type="button" className="secondary wide" onClick={()=>run.current?.abort()}>{t('Отменить')}</button>}
 {props.context.live&&<small>{t('Для генерации галереи переключитесь на 3D PNG.')}</small>}
 {status&&<small role="status">{status}</small>}
 {selected&&<figure><img src={selected.url} alt={selected.title}/><figcaption>{selected.title} · z/x/y {selected.tile} · {terrainLabel(selected)}{selected.effectiveGsd?' · '+t('Фактическое разрешение')+' '+selected.effectiveGsd+' '+t('м/пикс.'):''}{selected.backend!=='unknown'?' · '+selected.backend:''}{selected.imagery?' · '+t('Геопривязанная подложка'):''}</figcaption><a href={selected.url} download={selected.id+'.png'}>{t('Скачать PNG')}</a></figure>}
 <div className="scene-gallery-grid">{previews.map(i=><button type="button" key={i.id} className="secondary" aria-pressed={selected?.id===i.id} onClick={()=>setSelected(i)}><img loading="lazy" decoding="async" src={i.url} alt=""/><span>{i.title}</span></button>)}</div>
 {!catalog&&!missing?<small role="status">{t('Загрузка галереи…')}</small>:catalog?<>
 <small>{t('Архивные примеры · могут относиться к другому региону')}</small>
 {active&&<figure><img src={'/scene3d/gallery/'+encodeURIComponent(active.file)} alt={active.title}/><figcaption>{active.title} · {active.width} × {active.height}</figcaption><a href={'/scene3d/gallery/'+encodeURIComponent(active.file)} download={active.file}>{t('Скачать PNG')}</a></figure>}
 <div className="scene-gallery-grid">{catalog.items.filter(i=>i.available!==false).map(i=><button type="button" key={i.file} className="secondary" aria-pressed={active?.file===i.file} onClick={()=>setActive(i)}><img loading="lazy" decoding="async" src={'/scene3d/gallery/'+encodeURIComponent(i.file)} alt=""/><span>{i.title}</span></button>)}</div>
 {typeof catalog.attribution==='string'&&<small>{catalog.attribution}</small>}</>:null}
 </div>}</section>;
}
