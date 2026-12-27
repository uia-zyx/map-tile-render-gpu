import {useTranslation} from '../../i18n';
import {useEffect,useState,lazy,Suspense,useRef} from 'react';
import {Bot,FileText,Settings,Send,ShieldCheck,Check,Trash2} from 'lucide-react';
import {getJson,postJson} from '../../api/client';
const GisAgentPanel=lazy(()=>import('./GisAgentPanel').then(m=>({default:m.GisAgentPanel})));
import {mergeBasicStyle,normalizeStyle,kindLabel} from '../../domain';
import type {Layer,Style} from '../../domain/types';
import {ProjectStylePanel} from '../styles/ProjectStylePanel';
import {MapVisionPanel,type MapVisionView} from './MapVisionPanel';
import type {ProjectProposal} from '../../domain/project/projectAiDomain';

type Effort='auto'|'low'|'medium'|'high';
type Info={router:string;model:string;timeout_seconds:number;max_tokens:number|null;reasoning_effort?:Effort|null;format:'json_schema'|'json_object';rate_limit:number;token_field:'max_completion_tokens'|'max_tokens'};
type SettingsStatus={enabled:boolean;feature_compiled:boolean;configuration_allowed:boolean;runtime_override:boolean;key_set:boolean;persistence:string;configured:Info|null;routers:string[];model_listing:boolean;pdf_vision:boolean;map_vision?:boolean};
type Config={router:'openai'|'openrouter';model:string;timeout_seconds:number;max_tokens:number|null;reasoning_effort:Effort;format:'json_schema'|'json_object';rate_limit:number;token_field:'max_completion_tokens'|'max_tokens'};
const defaultConfig:Config={router:'openai',model:'',timeout_seconds:60,max_tokens:null,reasoning_effort:'auto',format:'json_schema',rate_limit:6,token_field:'max_completion_tokens'};
// Only the explicitly enabled local setup can read these values. The default
// is server session memory; browser key retention requires a separate opt-in.
const PREF_KEY='map-tile.ai.preferences.v1';
const SAVED_KEY='map-tile.ai.key.v1';
const localAuthority=()=>typeof location!=='undefined'&&['localhost','127.0.0.1','[::1]','::1'].includes(location.hostname);
function validConfig(value:unknown):value is Config{
 if(!value||typeof value!=='object')return false;
 const c=value as Config;
 return (c.router==='openai'||c.router==='openrouter')&&typeof c.model==='string'&&/^[A-Za-z0-9._:/-]{1,160}$/.test(c.model)&&Number.isInteger(c.timeout_seconds)&&c.timeout_seconds>=5&&c.timeout_seconds<=180&&(c.max_tokens===null||typeof c.max_tokens==='number'&&Number.isInteger(c.max_tokens)&&c.max_tokens>=1&&c.max_tokens<=131072)&&['auto','low','medium','high'].includes(c.reasoning_effort)&&Number.isInteger(c.rate_limit)&&c.rate_limit>=1&&c.rate_limit<=30&&['json_schema','json_object'].includes(c.format)&&['max_completion_tokens','max_tokens'].includes(c.token_field);
}
function configFrom(info:Info|null):Config {if(!info||(info.router!=='openai'&&info.router!=='openrouter'))return defaultConfig;return {router:info.router,model:info.model,timeout_seconds:info.timeout_seconds,max_tokens:info.max_tokens||null,reasoning_effort:info.reasoning_effort??'auto',format:info.format,rate_limit:info.rate_limit,token_field:info.token_field};}
function storedPrefs():Config|null{try{const raw=JSON.parse(localStorage.getItem(PREF_KEY)||'null');if(!raw||typeof raw!=='object')return null;const c={...raw,max_tokens:raw.max_tokens||null,reasoning_effort:raw.reasoning_effort??'auto'};if(!validConfig(c))return null;return configFrom(c);}catch{return null}}
function storedKey():string{try{const k=localStorage.getItem(SAVED_KEY)||'';return k.length<=4096?k:''}catch{return ''}}
function clearPreferences(){try{localStorage.removeItem(PREF_KEY);localStorage.removeItem(SAVED_KEY)}catch{/* storage can be disabled */}}
function persistPreferences(config:Config,key:string,remember:boolean):boolean{try{localStorage.setItem(PREF_KEY,JSON.stringify(config));if(remember)localStorage.setItem(SAVED_KEY,key);else localStorage.removeItem(SAVED_KEY);return true}catch{try{localStorage.removeItem(SAVED_KEY)}catch{/* unavailable */}return false}}
type Proposal={layer_id:string;style:Style|null;visible:boolean|null;opacity:number|null};
type Group={title:string;layer_ids:string[]};
type ChatResult={reply:string;proposals:Proposal[];groups:Group[];preview_only:true;groups_review_only:true};
type Turn={role:'user'|'assistant';text:string;result?:ChatResult;applied?:string[];referenceDerived?:boolean};
type PdfPreview={pages:number;extracted_pages:number;text:string;text_truncated:boolean;pages_truncated:boolean;images:{page:number;width:number;height:number;data_url:string}[];image_warning:boolean;local_only:true;sent_to_model:false;vision_supported:boolean};
type Props={prefix?:string;active:boolean;layers:Layer[];selected:string|null;onPatch:(id:string,patch:Partial<Layer>)=>void|boolean;onProjectApply?:(rows:ProjectProposal[],expected:string,save:boolean)=>Promise<void>;getMapVision?:()=>MapVisionView|null};
const basic=(s:Style)=>({fill:s.fill,stroke:s.stroke,point:s.point,width:s.width,radius:s.radius,generalize:s.generalize});
function normalizedResult(raw:ChatResult,ids:string[]):ChatResult{
 if(raw?.preview_only!==true||raw?.groups_review_only!==true||typeof raw.reply!=='string'||!Array.isArray(raw.proposals)||!Array.isArray(raw.groups)||raw.proposals.length>8||raw.groups.length>4)throw Error('Неверный формат предложения');
 const seen=new Set<string>();
 const proposals=raw.proposals.map(p=>{
  if(!ids.includes(p.layer_id)||seen.has(p.layer_id)||p.visible!==null&&typeof p.visible!=='boolean'||p.opacity!==null&&(typeof p.opacity!=='number'||!Number.isFinite(p.opacity)||p.opacity<0||p.opacity>1))throw Error('Неверные параметры слоя');
  seen.add(p.layer_id);const style=p.style===null?null:normalizeStyle(p.style);
  if(p.style!==null&&(!style||typeof p.style.generalize!=='boolean'))throw Error('Неверный формат стиля');
  return {...p,style}
 });
 const groups=raw.groups.map(g=>{if(typeof g.title!=='string'||!Array.isArray(g.layer_ids)||!g.layer_ids.length||new Set(g.layer_ids).size!==g.layer_ids.length||g.layer_ids.some(id=>!ids.includes(id)))throw Error('Неверные параметры группы');return g});
 return {...raw,proposals,groups}
}
export function AssistantPanel({active,layers,selected,onPatch,onProjectApply,getMapVision,prefix=""}:Props){
 const {t}=useTranslation();
 const [status,setStatus]=useState<SettingsStatus|null>(null),[config,setConfig]=useState<Config>(defaultConfig),[key,setKey]=useState(''),[configBusy,setConfigBusy]=useState(false),[settingsMessage,setSettingsMessage]=useState(''),[settingsExpanded,setSettingsExpanded]=useState(false),[remember,setRemember]=useState(false),[savedKey,setSavedKey]=useState(false),[settingsLoaded,setSettingsLoaded]=useState(false);
 const restored=useRef(false);
 const [chosen,setChosen]=useState<string[]>([]),[message,setMessage]=useState(''),[turns,setTurns]=useState<Turn[]>([]),[busy,setBusy]=useState(false),[chatError,setChatError]=useState('');
 const [file,setFile]=useState<File|null>(null),[pdf,setPdf]=useState<PdfPreview|null>(null),[pdfBusy,setPdfBusy]=useState(false),[pdfError,setPdfError]=useState(''),[includeReference,setIncludeReference]=useState(false),[includeImages,setIncludeImages]=useState(false);
 const [initialized,setInitialized]=useState(false),[agentVisited,setAgentVisited]=useState(false);
 useEffect(()=>{if(active)setAgentVisited(true)},[active]);
 async function reloadSettings(signal:AbortSignal){
  setConfigBusy(false);
  try{
   const s=await getJson<SettingsStatus>('/ai/settings',signal);
   if(signal.aborted)return;
   setStatus(s);setSettingsLoaded(true);
   if(s.configured?.router==='openai'||s.configured?.router==='openrouter')setConfig(configFrom(s.configured));
   if(!s.configuration_allowed||!localAuthority())return;
   const prefs=storedPrefs(),secret=storedKey();setSavedKey(!!secret);setRemember(!!secret);
   if(!s.enabled){
    if(prefs)setConfig(prefs);
    setSettingsExpanded(true);
    if(prefs&&secret&&!restored.current){
     restored.current=true;setConfigBusy(true);
     try{const result=await postJson<SettingsStatus>('/ai/settings',{action:'configure',...prefs,api_key:secret},signal);if(!signal.aborted){setStatus(result);setSettingsExpanded(!result.enabled);setSettingsMessage(result.enabled?'Настройки восстановлены.':'Настройте подключение.');}}
     catch{if(!signal.aborted)setSettingsMessage('Не удалось восстановить подключение. Измените настройки.');}
     finally{if(!signal.aborted)setConfigBusy(false);else restored.current=false}
    }
   }
  }catch{if(!signal.aborted){setStatus(null);setSettingsLoaded(true);setSettingsMessage('Настройки ассистента недоступны на этом сервере.');}}
 }
 useEffect(()=>{if(!active)return;const ctrl=new AbortController();setIncludeReference(false);setIncludeImages(false);void reloadSettings(ctrl.signal);return()=>ctrl.abort()},[active]);
 useEffect(()=>{if(!initialized&&selected&&layers.some(l=>l.id===selected)){setChosen([selected]);setInitialized(true)}},[selected,layers,initialized]);
 const selectedLayers=chosen.flatMap(id=>layers.find(l=>l.id===id)??[]);
 const toggle=(id:string)=>setChosen(old=>old.includes(id)?old.filter(x=>x!==id):old.length<8?[...old,id]:old);
 function clearLocal(){clearPreferences();setSavedKey(false);setRemember(false);setKey('');setConfig(defaultConfig);setSettingsMessage('Локальные настройки удалены. Серверное подключение не изменено.');}
 function toggleSettings(){if(settingsExpanded)setKey('');setSettingsExpanded(!settingsExpanded)}
 async function configure(reset=false){
  if(configBusy||!status?.configuration_allowed||!reset&&(!key.trim()||!validConfig(config)))return;
  setConfigBusy(true);setSettingsMessage('');setIncludeReference(false);setIncludeImages(false);
  if(reset){clearPreferences();setSavedKey(false);setRemember(false);setKey('')}
  try{
   const result=await postJson<SettingsStatus>('/ai/settings',reset?{action:'reset'}:{action:'configure',...config,api_key:key});setStatus(result);
   if(reset){setConfig(configFrom(result.configured));setSettingsMessage('Локальные данные удалены. Серверный сеанс сброшен.')}
   else{
    const saved=localAuthority()&&persistPreferences(config,key,remember);
    setSavedKey(saved&&remember);setRemember(saved&&remember);
    setSettingsMessage(saved||!remember?'Подключение настроено.':'Подключение настроено, но браузер не сохранил ключ.');
    if(saved||!remember)setSettingsExpanded(false);
   }
  }
  catch{setSettingsMessage(reset?'Браузер очищен. Не удалось сбросить серверный сеанс.':'Не удалось сохранить настройки. Проверьте поля и разрешение сервера.')}
  finally{setKey('');setConfigBusy(false)}
 }
 async function parsePdf(){
  if(!file||pdfBusy)return;
  setPdfError('');setPdf(null);setIncludeReference(false);setIncludeImages(false);
  if(file.size>8*1024*1024){setPdfError('Размер PDF больше 8 МиБ.');return}
  setPdfBusy(true);
  try{
   const response=await fetch('/ai/reference/pdf',{method:'POST',headers:{'Content-Type':'application/pdf'},body:file});
   if(!response.ok){const detail=await response.json().catch(()=>null);throw Error(detail?.error??'HTTP '+response.status)}
   const result:PdfPreview=await response.json();
   if(result.local_only!==true||result.sent_to_model!==false||typeof result.text!=='string'||!Array.isArray(result.images)||result.images.length>2||result.images.some(i=>!Number.isInteger(i.page)||i.page<1||i.page>2||!Number.isInteger(i.width)||i.width<1||i.width>1024||!Number.isInteger(i.height)||i.height<1||i.height>1024||typeof i.data_url!=='string'||!i.data_url.startsWith('data:image/png;base64,')||i.data_url.length>2_796_226)||new Set(result.images.map(i=>i.page)).size!==result.images.length)throw Error('Неверный ответ обработки PDF');
   setPdf(result)
  }catch(e){setPdfError(e instanceof Error?e.message:'Не удалось разобрать PDF')}
  finally{setPdfBusy(false)}
 }
 async function send(){
  if(busy||configBusy||pdfBusy||!message.trim()||!status?.enabled||!selectedLayers.length)return;
  if(includeImages&&(!status.pdf_vision||!status.configured||!pdf?.vision_supported||!pdf.images.length)){setIncludeImages(false);setChatError('Визуальный референс недоступен. Проверьте настройки и подтвердите передачу заново. Запрос не отправлен.');return}
  if(includeReference&&!pdf?.text.trim()){setIncludeReference(false);setChatError('Текст референса недоступен. Запрос не отправлен.');return}
  const text=message.trim();const prior=turns;setTurns([...prior,{role:'user',text}]);setMessage('');setBusy(true);setChatError('');
  const ids=selectedLayers.map(l=>l.id);
  const history=prior.filter(t=>!t.referenceDerived).slice(-5).map(t=>({role:t.role,text:t.text.slice(0,800)}));
  const body={message:text,layers:selectedLayers.map(l=>({layer_id:l.id,current_style:(l.override??l.style)?basic((l.override??l.style)!):null,visible:l.visible,opacity:l.opacity})),history,reference:includeReference&&pdf?.text.trim()?{text:pdf.text,consent:true}:null,visual_reference:includeImages&&status.pdf_vision&&status.configured&&pdf?.images.length?{consent:true,expected_router:status.configured.router,expected_model:status.configured.model,pages:pdf.images.map(i=>({page:i.page,data_url:i.data_url}))}:null};
  setIncludeReference(false);setIncludeImages(false); // require fresh explicit consent for every document transmission
  try{const result=normalizedResult(await postJson<ChatResult>(prefix+'/ai/chat',body),ids);setTurns(t=>[...t,{role:'assistant',text:result.reply,result,applied:[],referenceDerived:!!(body.reference||body.visual_reference)}])}
  catch(e){setChatError(e instanceof Error?e.message:'Не удалось получить предложение')}
  finally{setBusy(false)}
 }
 function apply(turnIndex:number,p:Proposal){
  const layer=layers.find(l=>l.id===p.layer_id);if(!layer)return;
  const patch:Partial<Layer>={};
  if(p.style&&(layer.override??layer.style))patch.override=mergeBasicStyle((layer.override??layer.style)!,p.style);
  if(p.visible!==null)patch.visible=p.visible;
  if(p.opacity!==null)patch.opacity=p.opacity;
  if(onPatch(p.layer_id,patch)===false){setChatError("ИИ не изменяет связанный стиль автоматически. Отвяжите слой или явно редактируйте общий стиль.");return;}
  setTurns(t=>t.map((item,i)=>i===turnIndex?{...item,applied:[...(item.applied??[]),p.layer_id]}:item));
 }
 const title=(id:string)=>layers.find(l=>l.id===id)?.title??t('Слой недоступен');
 return <section className="assistant-panel" aria-label={t("ИИ ассистент")}>
  <header className="assistant-heading"><Bot size={23}/><div className="assistant-heading-content"><h2>{t("ИИ-ассистент карты")}</h2><p role="status">{status?.enabled?(status.configured?.model||t("Серверная модель")):!settingsLoaded?t("Подключение…"):t("Не настроен")}{savedKey?" "+t("· Ключ сохранён"):''}</p></div><button type="button" className="secondary assistant-settings-button" aria-label={t("Настройки ИИ")} aria-expanded={settingsExpanded} aria-controls="assistant-provider-settings" onClick={toggleSettings}><Settings size={17}/><span>{t("Настройки")}</span></button></header>
  {settingsMessage&&!settingsExpanded&&<p className="assistant-status" role="status">{t(settingsMessage)}</p>}
  {settingsExpanded&&<section className="assistant-section assistant-provider" id="assistant-provider-settings" aria-label={t("Подключение модели")}>
   <h3>{t("Подключение модели")}</h3>
   {!settingsLoaded?<p className="assistant-note">{t("Проверяем разрешение сервера…")}</p>:!status?.configuration_allowed?<><p className="assistant-note">{t("Настройка через браузер закрыта. Включите")+" "}<code>MAP_AI_ENABLE=auto</code>{" "+t("и")+" "}<code>MAP_AI_UI_CONFIG=1</code>{t(", перезапустите сервер и откройте Studio на localhost.")}</p><details className="assistant-config-help"><summary>{t("Подробнее")}</summary><p className="small muted">{t("Нужна сборка ai-provider, локальный Host и same-origin соединение. Для Docker NAT администратор может явно задать доверенный адрес")+" "}<code>MAP_AI_UI_TRUSTED_PROXY_IP</code>{t(". Или используйте серверные")+" "}<code>MAP_AI_BASE_URL</code>, <code>MAP_AI_MODEL</code>, <code>MAP_AI_API_KEY</code>.</p></details>{localAuthority()&&<button type="button" className="secondary" onClick={clearLocal}><Trash2 size={15}/>{" "+t("Удалить локальные настройки")}</button>}</>:<div className="assistant-fields">
    <fieldset disabled={configBusy}>
     <label className="field">{t("Провайдер")}<select aria-label={t("Провайдер ИИ")} value={config.router} onChange={e=>setConfig(c=>({...c,router:e.target.value as Config['router'],token_field:e.target.value==='openrouter'?'max_tokens':'max_completion_tokens'}))}><option value="openai">OpenAI</option><option value="openrouter">OpenRouter</option></select></label>
     <label className="field">{t("Модель")}<input aria-label={t("Модель ИИ")} value={config.model} onChange={e=>setConfig(c=>({...c,model:e.target.value}))} maxLength={160} placeholder={t("ID модели от провайдера")}/></label>
     <label className="field">{t("API-ключ")}<input aria-label={t("API-ключ ИИ")} type="password" autoComplete="new-password" spellCheck={false} value={key} onChange={e=>setKey(e.target.value)} maxLength={4096} placeholder={savedKey?t("Ключ сохранён · введите новый для изменения"):status?.key_set?t("Ключ в памяти сервера · введите новый"):t("Вставьте ключ")}/></label>
     {localAuthority()&&<><label className="checkbox-row"><input type="checkbox" checked={remember} onChange={e=>setRemember(e.target.checked)}/>{" "+t("Запомнить ключ на этом компьютере")}</label>{remember&&<p className="assistant-note">{t("Ключ будет храниться в браузере без шифрования; его могут прочитать скрипты этого сайта или человек с доступом к профилю. Используйте только на доверенном компьютере.")}</p>}</>}
     <details className="assistant-config-help"><summary>{t("Дополнительные параметры")}</summary><div className="assistant-grid">
      <label className="field">{t("Таймаут, сек")}<input type="number" min={5} max={180} value={config.timeout_seconds} onChange={e=>setConfig(c=>({...c,timeout_seconds:Number(e.target.value)}))}/></label>
      <label className="field">{t("Бюджет ответа")}<input aria-label={t("Бюджет ответа")} type="number" min={1} max={131072} value={config.max_tokens??""} placeholder={t("Авто")} onChange={e=>setConfig(c=>({...c,max_tokens:e.target.value===""?null:Number(e.target.value)}))}/><small>{t("Пусто — без заданного лимита; действует лимит модели.")}</small></label>
      <label className="field">{t("Уровень рассуждения")}<select aria-label={t("Уровень рассуждения")} value={config.reasoning_effort} onChange={e=>setConfig(c=>({...c,reasoning_effort:e.target.value as Effort}))}><option value="auto">{t("Авто")}</option><option value="low">{t("Низкий")}</option><option value="medium">{t("Средний")}</option><option value="high">{t("Высокий")}</option></select><small>{t("Выбирайте явно только для поддерживающих моделей: высокий уровень может увеличить стоимость и время.")}</small></label>
      <label className="field">{t("Запросов/мин")}<input type="number" min={1} max={30} value={config.rate_limit} onChange={e=>setConfig(c=>({...c,rate_limit:Number(e.target.value)}))}/></label>
      <label className="field">{t("Формат")}<select value={config.format} onChange={e=>setConfig(c=>({...c,format:e.target.value as Config['format']}))}><option value="json_schema">JSON Schema</option><option value="json_object">JSON Object</option></select></label>
      <label className="field">{t("Поле лимита")}<select value={config.token_field} disabled={config.max_tokens===null} onChange={e=>setConfig(c=>({...c,token_field:e.target.value as Config['token_field']}))}><option value="max_completion_tokens">completion tokens</option><option value="max_tokens">legacy max_tokens</option></select></label>
     </div></details>
     <div className="field-action"><button className="primary wide" disabled={!key.trim()||!validConfig(config)} onClick={()=>void configure()}>{status?.enabled?t("Изменить"):t("Подключить")}</button><button className="secondary" onClick={()=>void configure(true)}><Trash2 size={15}/>{" "+t("Удалить")}</button></div>
    </fieldset>
    <p className="assistant-note"><ShieldCheck size={13}/>{" "+t("Ключ не сохраняется в проектах. Проверка модели и возможные расходы только при отправке запроса.")}</p>
   </div>}
   {settingsMessage&&<p className="assistant-status" role="status">{t(settingsMessage)}</p>}
  </section>}
  {getMapVision&&<MapVisionPanel prefix={prefix} enabled={status?.map_vision===true&&!configBusy} target={status?.configured??null} getView={getMapVision}/>}
  {onProjectApply&&<ProjectStylePanel prefix={prefix} layers={layers} status={status} configBusy={configBusy} onApply={onProjectApply}/>}
  <details className="assistant-section assistant-extra" open={!onProjectApply?true:undefined}><summary>{t("Референс PDF и отдельные слои")}</summary><div className="assistant-fields">
  <details className="assistant-section">
   <summary><FileText size={15}/>{" "+t("PDF-референс · локальный разбор")}</summary>
   <div className="assistant-fields">
    <input aria-label={t("PDF референс")} type="file" accept="application/pdf,.pdf" disabled={pdfBusy||busy} onChange={e=>{setFile(e.target.files?.[0]??null);setPdf(null);setIncludeReference(false);setIncludeImages(false)}}/>
    <button className="secondary wide" disabled={!file||pdfBusy||busy} onClick={()=>void parsePdf()}>{pdfBusy?t("Извлечение…"):t("Разобрать PDF локально")}</button>
    {pdfError&&<p role="alert" className="assistant-status">{t(pdfError)}</p>}
    {pdf&&<><p className="assistant-note">{t("Локально: {count} из {total} стр.", {count:pdf.extracted_pages,total:pdf.pages})}{pdf.pages_truncated?" "+t("· остальные страницы не разобраны"):''}{pdf.text_truncated?" "+t("· текст сокращён"):''}{t(". В модель ничего не отправлено.")}</p>
     {pdf.images.map(i=><figure key={i.page} className="assistant-pdf"><img src={i.data_url} alt={t("Предпросмотр PDF, страница {page}", {page:i.page})}/><figcaption>{t("Страница {page}", {page:i.page})}</figcaption></figure>)}
     {pdf.image_warning&&<p className="assistant-note">{t("Некоторые изображения недоступны.")}</p>}
     <label className="field">{t("Извлечённый текст")}<textarea aria-label={t("Извлечённый текст PDF")} readOnly rows={5} value={pdf.text}/></label>
     {!pdf.text.trim()&&<p className="assistant-note">{t("Текст не извлечён. Для сканированных документов пока нет локального OCR. Если vision разрешён сервером, можно отдельно передать показанные изображения для визуального анализа.")}</p>}
     <label className="checkbox-row"><input type="checkbox" checked={includeReference} disabled={busy||!pdf.text.trim()} onChange={e=>setIncludeReference(e.target.checked)}/>{" "+t("Передать извлечённый текст PDF при следующем запросе")}</label>
     <label className="checkbox-row"><input type="checkbox" checked={includeImages} disabled={busy||!status?.pdf_vision||!status.configured||!pdf.vision_supported||!pdf.images.length} onChange={e=>setIncludeImages(e.target.checked)}/>{" "+t("Передать показанные изображения страниц PDF при следующем запросе")}</label><p className="assistant-note">{t("На изображениях могут оставаться конфиденциальные надписи и координаты. Перед отправкой проверьте содержимое страниц.")}</p>
     <p className="assistant-note">{status?.pdf_vision&&status.configured&&pdf.vision_supported?t("Отметьте только если разрешаете передачу именно показанных растров внешнему провайдеру выбранной модели. Это отдельное разрешение от отправки текста. Модель должна поддерживать vision и выбранный формат ответа; запрос может тарифицироваться."):t("Визуальный анализ отключён сервером или модель не настроена. Изображения остаются локальными.")}{" "+t("Оба разрешения действуют только на следующий запрос; исходный PDF и его метаданные не отправляются. Ответы, полученные с референсом, остаются в локальном диалоге и не включаются в последующую отправку истории.")}</p>
    </>}
   </div>
  </details>
  <div className="assistant-section"><strong>{t("Слои для обсуждения ({count}/8)", {count:selectedLayers.length})}</strong>
   <div className="assistant-layers">{layers.map(l=><label key={l.id} className="checkbox-row"><input type="checkbox" checked={chosen.includes(l.id)} disabled={!chosen.includes(l.id)&&chosen.length>=8} onChange={()=>toggle(l.id)}/><span>{l.title}<small>{kindLabel[l.kind]?t(kindLabel[l.kind]):l.kind}</small></span></label>)}</div>
  </div>
  <div className="assistant-chat" aria-live="polite">
   {turns.length===0&&<p className="assistant-note">{t("Напишите: «Сделай лес приглушённым, выдели дороги и предложи группы слоёв».")}</p>}
   {turns.map((turn,i)=><article key={i} className={'chat-turn '+turn.role}><strong>{turn.role==='user'?t("Вы"):t("ИИ")}</strong><p>{turn.text}</p>
    {turn.result&&<><small>{t("Предложения не применены автоматически.")}</small>{turn.result.proposals.map(p=><div key={p.layer_id} className="assistant-proposal"><strong>{title(p.layer_id)}</strong>{p.style&&<span className="assistant-preview-colors">{[p.style.fill,p.style.stroke,p.style.point].map((c,j)=><i key={j} style={{background:'rgba('+c.slice(0,3).map(v=>Math.round(v*255)).join(',')+','+c[3]+')'}}/>)}{" "+t("ширина {width}px · радиус {radius}px",{width:p.style.width,radius:p.style.radius})}</span>}{p.visible!==null&&<span>{t("Видимость:")+" "}{p.visible?t("да"):t("нет")}</span>}{p.opacity!==null&&<span>{t("Непрозрачность {value}%", {value:Math.round(p.opacity*100)})}</span>}<button className="secondary wide" disabled={turn.applied?.includes(p.layer_id)||!layers.some(l=>l.id===p.layer_id)} onClick={()=>apply(i,p)}>{turn.applied?.includes(p.layer_id)?<><Check size={14}/>{" "+t("Применено к просмотру")}</>:t("Применить к просмотру")}</button></div>)}
    {turn.result.groups.length>0&&<div className="assistant-proposal"><strong>{t("Предложенные группы (только просмотр)")}</strong>{turn.result.groups.map((g,j)=><p key={j}>{g.title}: {g.layer_ids.map(title).join(', ')}</p>)}</div>}</>}
   </article>)}
  </div>
  {chatError&&<p className="assistant-status" role="alert">{t(chatError)}</p>}
  <label className="field">{t("Сообщение")}<textarea rows={3} maxLength={2000} value={message} onChange={e=>setMessage(e.target.value)} placeholder={t("Опишите задачу")}/></label>
  <p className="assistant-note">{t("Внешний запрос: текст, короткая история диалога, параметры выбранных слоёв; может тарифицироваться. Не вводите секреты.")}</p>
  <button className="primary wide" disabled={!status?.enabled||busy||configBusy||pdfBusy||!selectedLayers.length||!message.trim()} onClick={()=>void send()}><Send size={15}/>{busy?t("Запрос выполняется…"):t("Отправить ИИ (внешний запрос)")}</button>
  <button className="text-button" disabled={busy||!turns.length} onClick={()=>{setTurns([]);setChatError('')}}>{t("Очистить локальный диалог")}</button>
 </div></details>
 {(active||agentVisited)&&<Suspense fallback={<p className="small muted">{t("Загрузка инструментов агента…")}</p>}><GisAgentPanel prefix={prefix} active={active} layers={layers} referenceText={pdf?.text??""} onPatch={onPatch} providerIdentity={JSON.stringify([status?.enabled,status?.configured?.router,status?.configured?.model,status?.configured?.reasoning_effort,status?.configured?.max_tokens])}/></Suspense>}
 </section>
}
