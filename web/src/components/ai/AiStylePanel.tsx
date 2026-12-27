import {useTranslation} from '../../i18n';
import {useEffect,useRef,useState} from 'react';
import {Sparkles} from 'lucide-react';
import {optionalJson,postJson} from '../../api/client';
import {hex,normalizeStyle,mergeBasicStyle} from '../../domain';
import type {Layer,Style} from '../../domain/types';
type Status={enabled:boolean;feature_compiled:boolean;max_description_chars:number;preview_only:true};
export function AiStylePanel({layer,draft,onDraft,prefix=""}:{layer:Layer;draft:Style;onDraft:(s:Style)=>void;prefix?:string}){
 const {t}=useTranslation();
 const [status,setStatus]=useState<Status|null>(null),[description,setDescription]=useState(''),[proposal,setProposal]=useState<Style|null>(null),[busy,setBusy]=useState(false),[error,setError]=useState(''),request=useRef<AbortController|null>(null);
 useEffect(()=>{const ctrl=new AbortController();optionalJson<Status>(prefix+'/ai/style/status',ctrl.signal).then(setStatus).catch(()=>setStatus(null));return()=>{ctrl.abort();request.current?.abort();}},[prefix]);
 async function generate(){
  if(!status?.enabled||!description.trim()||busy)return;
  request.current?.abort();const ctrl=new AbortController();request.current=ctrl;setBusy(true);setError('');setProposal(null);
  const {fill,stroke,point,width,radius,generalize}=draft;
  try{const r=await postJson<{style:unknown;preview_only:boolean}>(prefix+'/ai/style/generate',{layer_id:layer.id,description:description.trim(),current_style:{fill,stroke,point,width,radius,generalize}},ctrl.signal);const s=normalizeStyle(r.style);if(!r.preview_only||!s)throw Error('Некорректный ответ AI');setProposal(s);}
  catch(e){if(!ctrl.signal.aborted)setError(e instanceof Error?e.message:'Сервис AI недоступен');}
  finally{if(!ctrl.signal.aborted)setBusy(false);}
 }
 return <details className="inspector-section"><summary><Sparkles size={16}/>{" "+t("AI · предложить стиль")}</summary>
  {!status?.enabled?<p className="muted small">{t("AI выключен или не настроен на сервере. Обычный редактор всегда доступен.")}</p>:<>
   <p className="muted small">{t("Только по запросу. Описание и текущий стиль отправятся провайдеру, запрос может быть платным. Геоданные не отправляются.")}</p>
   <textarea aria-label={t("Описание стиля для AI")} value={description} onChange={e=>setDescription(e.target.value)} maxLength={Math.min(1000,status.max_description_chars||1000)} placeholder={t("Например: спокойные натуральные цвета, тонкие контуры")} rows={3}/>
   <button className="secondary wide" disabled={busy||!description.trim()} onClick={generate}>{busy?t("Подготовка…"):t("Предложить стиль")}</button>
   {error&&<div role="alert" className="notice warning">{t(error)}</div>}
   {proposal&&<div className="ai-preview"><b>{t("Предложение, ещё не применено")}</b><div className="swatch-row">{(['fill','stroke','point'] as const).map(k=><span key={k} style={{background:hex(proposal[k])}} title={t(({fill:"Заливка",stroke:"Контур",point:"Точки"} as const)[k])}/>)}</div><span className="small">{t("Толщина {width} px · Радиус {radius} px", {width:proposal.width,radius:proposal.radius})}</span><button className="primary wide" onClick={()=>{onDraft(mergeBasicStyle(draft,proposal));setProposal(null);}}>{t("Подставить в редактор")}</button></div>}
  </>}
 </details>;
}
