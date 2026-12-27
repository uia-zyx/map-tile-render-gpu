import {useEffect,useRef,useState} from 'react';
import {Eye} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {postJson} from '../../api/client';
import type {Renderer} from '../../domain/types';
export type MapVisionView={expected_revision:string;lon:number;lat:number;zoom:number;layers:string[];priorities:number[];buffer:number;renderer:Renderer};
type Target={router:string;model:string};
type Frame={scope:'current'|'overview'|'detail';zoom:number;bbox:number[]|null;width:number;height:number;status:string;busy_retries?:number;data_url:string|null};
type Preview={revision:string;frames:Frame[];token:string|null;expires_seconds:number;layer_count:number;local_only:true;sent_to_model:false;sample:'centered_native_square';crs:'EPSG:3857'};
type Result={revision:string;reply:string;findings:{scope:Frame['scope'];observation:string}[];preview_only:true;sent_scopes:Frame['scope'][]};
const scopes={current:'Текущий масштаб',overview:'Обзорный масштаб',detail:'Подробный масштаб'} as const;
const reasons:Record<string,string>={outside_extent:'Область вне доступной карты',render_failed:'Сервер не отрисовал область',render_timeout:'Отрисовка не завершилась вовремя',render_busy:'Рендерер занят',image_budget:'Снимок превышает допустимый размер',invalid_image:'Не удалось получить PNG'};
const sameView=(a:MapVisionView,b:MapVisionView)=>JSON.stringify(a)===JSON.stringify(b);
export function MapVisionPanel({prefix,enabled,target,getView}:{prefix:string;enabled:boolean;target:Target|null;getView:()=>MapVisionView|null}){
 const {t}=useTranslation();
 const [preview,setPreview]=useState<Preview|null>(null),[consent,setConsent]=useState(false),[question,setQuestion]=useState(''),[busy,setBusy]=useState(false),[error,setError]=useState(''),[result,setResult]=useState<Result|null>(null);
 const captured=useRef<MapVisionView|null>(null);const expiry=useRef(0);const [expired,setExpired]=useState(false);
 useEffect(()=>{setConsent(false);},[target?.router,target?.model,enabled]);
 useEffect(()=>{if(!preview?.token)return;const ms=Math.max(0,expiry.current-Date.now());const timer=window.setTimeout(()=>{setExpired(true);setConsent(false)},ms);return()=>window.clearTimeout(timer)},[preview]);
 const current=getView(),ready=enabled&&!!target&&!!current&&current.layers.length>=1&&current.layers.length<=32;
 async function render(){const view=getView();if(!view||!enabled||busy)return;setBusy(true);setError('');setPreview(null);setResult(null);setConsent(false);setExpired(false);captured.current=null;
  try{const p=await postJson<Preview>(prefix+'/ai/map-vision/preview',view);if(p.local_only!==true||p.sent_to_model!==false||p.revision!==view.expected_revision||!Array.isArray(p.frames)||p.frames.length!==3)throw Error('');
   if(p.frames.some(f=>!['current','overview','detail'].includes(f.scope)||!Number.isInteger(f.zoom)||f.data_url&&!f.data_url.startsWith('data:image/png;base64,')))throw Error('');
   captured.current=view;expiry.current=Date.now()+p.expires_seconds*1000;setPreview(p);
  }catch{setError('Не удалось подготовить снимки карты. Проверьте проект и повторите.')}finally{setBusy(false);}}
 async function analyze(){const view=getView();if(!preview?.token||!consent||!view||!captured.current||!sameView(view,captured.current)||!target||!enabled||busy||Date.now()>=expiry.current){setError('Карта или снимки изменились. Подготовьте снимки заново.');setConsent(false);return;}
  const token=preview.token;setConsent(false);setExpired(true);setBusy(true);setError('');setResult(null);
  try{const res=await postJson<Result>(prefix+'/ai/map-vision/analyze',{expected_revision:view.expected_revision,token,consent:true,expected_router:target.router,expected_model:target.model,question:question.trim()||t("Сравни читаемость карты на этих масштабах.")});if(res.preview_only!==true||res.revision!==preview.revision||typeof res.reply!=='string'||!Array.isArray(res.findings))throw Error('');setResult(res);}
  catch{setError('Не удалось получить визуальный анализ. Подготовьте снимки и подтвердите отправку заново.')}finally{setBusy(false);}}
 const matching=!!current&&!!captured.current&&sameView(current,captured.current);
 return <details className="assistant-section map-vision-panel"><summary><Eye size={16}/> {t("Визуальная проверка карты")}</summary><div className="assistant-fields">
  <p className="assistant-note">{t("Проверка сохранённой карты в центре текущего вида: до трёх реальных PNG 512×512, белый фон, без интерфейса.")}</p>
  {!enabled&&<p className="assistant-note">{t("Визуальный анализ карты отключён сервером или модель не настроена.")}</p>}
  {enabled&&!current&&<p className="assistant-note">{t("Сохраните проект и откройте единый PNG с обычными тайлами.")}</p>}
  {current&&(current.layers.length<1||current.layers.length>32)&&<p className="assistant-note">{t("Для проверки нужно 1–32 видимых слоя.")}</p>}
  <button type="button" className="secondary wide" disabled={!ready||busy} onClick={()=>void render()}>{busy?t("Подождите…"):t("Подготовить снимки карты локально")}</button>
  {preview&&<>{!expired&&<p className="assistant-note">{t("Снимки подготовлены сервером. В модель ещё ничего не отправлено.")}</p>}
    <div style={{display:'grid',gridTemplateColumns:'repeat(auto-fit,minmax(min(100%,150px),1fr))',gap:8}}>{preview.frames.map(f=><figure key={f.scope} style={{margin:0,minWidth:0}}>{f.data_url?<img src={f.data_url} alt={t(scopes[f.scope])+' · z'+f.zoom} style={{display:'block',width:'100%',height:'auto',aspectRatio:'1'}}/>:<p className="notice warning">{t(reasons[f.status]??reasons.render_failed)}</p>}<figcaption>{t(scopes[f.scope])} · z{f.zoom}</figcaption></figure>)}</div>
    {preview.token&&<><label className="field">{t("Что проверить на карте?")}<textarea rows={2} maxLength={1000} value={question} onChange={e=>setQuestion(e.target.value)} placeholder={t("Сравни читаемость карты на этих масштабах.")}/></label>
    <label className="checkbox-row"><input type="checkbox" checked={consent} disabled={!ready||busy||expired||!matching} onChange={e=>setConsent(e.target.checked)}/>{t("Разрешаю передачу этих снимков выбранной модели один раз")}</label>
    <p className="assistant-note">{t("Снимки могут содержать конфиденциальные данные и подписи. Проверьте их перед отправкой. Внешний запрос может тарифицироваться.")} {target&&<strong>{target.router} · {target.model}</strong>}</p>
    <button type="button" className="primary wide" disabled={!ready||busy||!consent||expired||!matching} onClick={()=>void analyze()}>{t("Сравнить масштабы с помощью ИИ")}</button></>}
   {expired&&!result&&<p className="assistant-note">{t("Снимки устарели или уже использованы. Подготовьте новые.")}</p>}</>}
  {error&&<p className="notice warning" role="alert">{t(error)}</p>}
  {result&&<section aria-live="polite" className="assistant-proposal"><strong>{t("Визуальный анализ · только рекомендации")}</strong><p>{result.reply}</p>{result.findings.map(f=><div key={f.scope}><strong>{t(scopes[f.scope])}</strong><p>{f.observation}</p></div>)}</section>}
 </div></details>;
}
