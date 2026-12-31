import {useEffect,useState} from 'react';
import {useTranslation} from '../../i18n';
type Item={id:string;title:string;file:string;width:number;height:number;sha256:string;backend?:string;terrain?:string;available?:boolean;params?:Record<string,unknown>};
type Catalog={version:1;synthetic:true;items:Item[];attribution?:string};
const valid=(v:unknown):v is Catalog=>{
 const c=v as Catalog;
 return !!c&&c.version===1&&c.synthetic===true&&Array.isArray(c.items)&&c.items.length<=256&&c.items.every(i=>typeof i.title==='string'&&typeof i.file==='string'&&/^[A-Za-z0-9][A-Za-z0-9_.-]{0,123}\.png$/.test(i.file)&&!i.file.includes('..')&&typeof i.sha256==='string'&&/^[a-f0-9]{64}$/i.test(i.sha256));
};
export function SceneGallery(){
 const {t}=useTranslation(),[open,setOpen]=useState(false),[catalog,setCatalog]=useState<Catalog|null>(null),[error,setError]=useState(false),[active,setActive]=useState<Item|null>(null);
 useEffect(()=>{if(!open)return;const controller=new AbortController();setError(false);setCatalog(null);setActive(null);
 fetch('/scene3d/gallery/catalog.json',{signal:controller.signal}).then(r=>{if(!r.ok)throw new Error('Gallery unavailable');return r.json()}).then(v=>{if(!valid(v))throw new Error('Invalid catalog');setCatalog(v)}).catch(()=>{if(!controller.signal.aborted)setError(true)});
 return()=>controller.abort();
 },[open]);
 return <section className="scene-gallery"><button className="secondary wide" type="button" aria-expanded={open} onClick={()=>setOpen(!open)}>{t('Галерея примера 3D')}</button>
 {open&&<div className="scene-gallery-body">
 {error?<small role="status">{t('Галерея ещё не создана. Запустите генерацию в examples/scene3d.')}</small>:!catalog?<small role="status">{t('Загрузка галереи…')}</small>:<>
 <small>{t('Синтетические рендеры, не спутниковые снимки.')}</small>
 {active&&<figure><img src={'/scene3d/gallery/'+encodeURIComponent(active.file)} alt={active.title}/><figcaption>{active.title} · {active.width} × {active.height}</figcaption><a href={'/scene3d/gallery/'+encodeURIComponent(active.file)} download={active.file}>{t('Скачать PNG')}</a></figure>}
 <div className="scene-gallery-grid">{catalog.items.filter(i=>i.available!==false).map(i=><button type="button" key={i.file} className="secondary" aria-pressed={active?.file===i.file} onClick={()=>setActive(i)}><img loading="lazy" decoding="async" src={'/scene3d/gallery/'+encodeURIComponent(i.file)} alt=""/><span>{i.title}</span></button>)}</div>
 {typeof catalog.attribution==='string'&&<small>{catalog.attribution}</small>}</>}
 </div>}</section>;
}
