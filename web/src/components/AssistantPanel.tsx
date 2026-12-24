import {useEffect,useState,lazy,Suspense} from 'react';
import {Bot,FileText,Settings,Send,ShieldCheck,Check} from 'lucide-react';
import {getJson,postJson} from '../api';
const GisAgentPanel=lazy(()=>import('./GisAgentPanel').then(m=>({default:m.GisAgentPanel})));
import {mergeBasicStyle,normalizeStyle,kindLabel} from '../domain';
import type {Layer,Style} from '../types';
import {ProjectStylePanel} from './ProjectStylePanel';
import type {ProjectProposal} from '../projectAiDomain';

type Info={router:string;model:string;timeout_seconds:number;max_tokens:number;format:'json_schema'|'json_object';rate_limit:number;token_field:'max_completion_tokens'|'max_tokens'};
type SettingsStatus={enabled:boolean;feature_compiled:boolean;configuration_allowed:boolean;runtime_override:boolean;key_set:boolean;persistence:string;configured:Info|null;routers:string[];model_listing:boolean;pdf_vision:boolean};
type Config={router:'openai'|'openrouter';model:string;timeout_seconds:number;max_tokens:number;format:'json_schema'|'json_object';rate_limit:number;token_field:'max_completion_tokens'|'max_tokens'};
const defaultConfig:Config={router:'openai',model:'',timeout_seconds:20,max_tokens:1200,format:'json_schema',rate_limit:6,token_field:'max_completion_tokens'};
type Proposal={layer_id:string;style:Style|null;visible:boolean|null;opacity:number|null};
type Group={title:string;layer_ids:string[]};
type ChatResult={reply:string;proposals:Proposal[];groups:Group[];preview_only:true;groups_review_only:true};
type Turn={role:'user'|'assistant';text:string;result?:ChatResult;applied?:string[];referenceDerived?:boolean};
type PdfPreview={pages:number;extracted_pages:number;text:string;text_truncated:boolean;pages_truncated:boolean;images:{page:number;width:number;height:number;data_url:string}[];image_warning:boolean;local_only:true;sent_to_model:false;vision_supported:boolean};
type Props={prefix?:string;active:boolean;layers:Layer[];selected:string|null;onPatch:(id:string,patch:Partial<Layer>)=>void;onProjectApply?:(rows:ProjectProposal[],expected:string,save:boolean)=>Promise<void>};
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
export function AssistantPanel({active,layers,selected,onPatch,onProjectApply,prefix=""}:Props){
 const [status,setStatus]=useState<SettingsStatus|null>(null),[config,setConfig]=useState<Config>(defaultConfig),[key,setKey]=useState(''),[configBusy,setConfigBusy]=useState(false),[settingsMessage,setSettingsMessage]=useState(''),[settingsExpanded,setSettingsExpanded]=useState(!onProjectApply);
 const [chosen,setChosen]=useState<string[]>([]),[message,setMessage]=useState(''),[turns,setTurns]=useState<Turn[]>([]),[busy,setBusy]=useState(false),[chatError,setChatError]=useState('');
 const [file,setFile]=useState<File|null>(null),[pdf,setPdf]=useState<PdfPreview|null>(null),[pdfBusy,setPdfBusy]=useState(false),[pdfError,setPdfError]=useState(''),[includeReference,setIncludeReference]=useState(false),[includeImages,setIncludeImages]=useState(false);
 const [initialized,setInitialized]=useState(false),[agentVisited,setAgentVisited]=useState(false);
 useEffect(()=>{if(active)setAgentVisited(true)},[active]);
 async function reloadSettings(){try{const s=await getJson<SettingsStatus>('/ai/settings');setStatus(s);if(s.configured?.router==='openai'||s.configured?.router==='openrouter'){setConfig({...s.configured,router:s.configured.router})}}catch{setStatus(null);setSettingsMessage('Настройки ассистента недоступны на этом сервере.');}}
 useEffect(()=>{if(active){setIncludeReference(false);setIncludeImages(false);void reloadSettings()}},[active]);
 useEffect(()=>{if(!initialized&&selected&&layers.some(l=>l.id===selected)){setChosen([selected]);setInitialized(true)}},[selected,layers,initialized]);
 const selectedLayers=chosen.flatMap(id=>layers.find(l=>l.id===id)??[]);
 const toggle=(id:string)=>setChosen(old=>old.includes(id)?old.filter(x=>x!==id):old.length<8?[...old,id]:old);
 async function configure(reset=false){
  if(configBusy||!status?.configuration_allowed||!reset&&(!key.trim()||!config.model.trim()))return;
  setConfigBusy(true);setSettingsMessage('');setIncludeReference(false);setIncludeImages(false);
  try{const result=await postJson<SettingsStatus>('/ai/settings',reset?{action:'reset'}:{action:'configure',...config,api_key:key});setStatus(result);setSettingsMessage(reset?'Возвращены настройки сервера.':'Сохранено в памяти сервера. Ключ скрыт. Проверка модели выполняется только при отправке запроса.')}
  catch(e){setSettingsMessage(e instanceof Error?e.message:'Не удалось настроить провайдера')}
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
  onPatch(p.layer_id,patch);
  setTurns(t=>t.map((item,i)=>i===turnIndex?{...item,applied:[...(item.applied??[]),p.layer_id]}:item));
 }
 const title=(id:string)=>layers.find(l=>l.id===id)?.title??'Слой недоступен';
 return <section className="assistant-panel" aria-label="ИИ ассистент">
  <header className="assistant-heading"><Bot size={23}/><div><h2>ИИ-ассистент карты</h2><p>Проектное оформление, анализ данных, референсы и проверяемые предложения.</p></div></header>
  {(active||agentVisited)&&<Suspense fallback={<p className="small muted">Загрузка инструментов агента…</p>}><GisAgentPanel prefix={prefix} active={active} layers={layers}/></Suspense>}
  <div className="assistant-note">В режиме локального референса в модель отправляются ваш текст, короткая история диалога, типы выбранных слоёв и параметры стилей. Названия и схема в режиме всего проекта передаются только при отдельном согласии ниже. Не передаются геометрия, координаты, пути и пароли. Внешний запрос может тарифицироваться. OpenRouter может передавать текст провайдеру выбранной модели. Не вводите секреты.</div>
  <details className="assistant-section" open={settingsExpanded} onToggle={e=>setSettingsExpanded(e.currentTarget.open)}>
   <summary><Settings size={15}/> Провайдер и ключ</summary>
   <div className="assistant-fields">
    <div role="status" className="assistant-status">{status?.enabled?'ИИ включён · '+(status.configured?.router??'сервер')+(status.configured?.model?' / '+status.configured.model:''):status===null?'Проверяем настройки…':'ИИ не настроен'}{status?.runtime_override?' · память сервера':''}</div>
    {!status?.configuration_allowed&&<p className="assistant-note">Настройка ключа через браузер доступна только при явном разрешении сервера и локальном соединении. Можно использовать серверные переменные окружения.</p>}
    <fieldset disabled={!status?.configuration_allowed||configBusy}>
     <label className="field">Маршрутизатор<select value={config.router} onChange={e=>setConfig(c=>({...c,router:e.target.value as Config['router'],token_field:e.target.value==='openrouter'?'max_tokens':'max_completion_tokens'}))}><option value="openai">OpenAI</option><option value="openrouter">OpenRouter</option></select></label>
     <label className="field">Модель (точный ID)<input value={config.model} onChange={e=>setConfig(c=>({...c,model:e.target.value}))} maxLength={160} placeholder="ID из каталога провайдера"/></label>
     <label className="field">API-ключ<input type="password" autoComplete="new-password" spellCheck={false} value={key} onChange={e=>setKey(e.target.value)} maxLength={4096} placeholder={status?.key_set?'•••••••• (введите новый для изменения)':'Вставьте ключ'}/></label>
     <div className="assistant-grid">
      <label className="field">Таймаут, сек<input type="number" min={5} max={60} value={config.timeout_seconds} onChange={e=>setConfig(c=>({...c,timeout_seconds:Number(e.target.value)}))}/></label>
      <label className="field">Лимит токенов<input type="number" min={128} max={2048} value={config.max_tokens} onChange={e=>setConfig(c=>({...c,max_tokens:Number(e.target.value)}))}/></label>
      <label className="field">Запросов/мин<input type="number" min={1} max={30} value={config.rate_limit} onChange={e=>setConfig(c=>({...c,rate_limit:Number(e.target.value)}))}/></label>
      <label className="field">Формат<select value={config.format} onChange={e=>setConfig(c=>({...c,format:e.target.value as Config['format']}))}><option value="json_schema">JSON Schema</option><option value="json_object">JSON Object</option></select></label>
      <label className="field">Поле лимита<select value={config.token_field} onChange={e=>setConfig(c=>({...c,token_field:e.target.value as Config['token_field']}))}><option value="max_completion_tokens">completion tokens</option><option value="max_tokens">legacy max_tokens</option></select></label>
     </div>
     <button className="primary wide" disabled={!key.trim()||!config.model.trim()} onClick={()=>void configure()}>Сохранить в памяти</button>
     <button className="secondary wide" disabled={!status?.runtime_override} onClick={()=>void configure(true)}>Сбросить на настройки сервера</button>
    </fieldset>
    <p className="assistant-note"><ShieldCheck size={13}/> Ключ не возвращается в браузер и не сохраняется в проектах. После перезапуска настройки из памяти исчезнут; повторно введите ключ при изменении. Модель не проверяется до явного запроса.</p>
    {settingsMessage&&<p className="assistant-status" role="status">{settingsMessage}</p>}
   </div>
  </details>
  {onProjectApply&&<ProjectStylePanel prefix={prefix} layers={layers} status={status} configBusy={configBusy} onApply={onProjectApply}/>}
  <details className="assistant-section assistant-extra" open={!onProjectApply?true:undefined}><summary>Дополнительно · референс PDF и выбранные слои</summary><div className="assistant-fields">
  <details className="assistant-section">
   <summary><FileText size={15}/> PDF-референс · локальный разбор</summary>
   <div className="assistant-fields">
    <input aria-label="PDF референс" type="file" accept="application/pdf,.pdf" disabled={pdfBusy||busy} onChange={e=>{setFile(e.target.files?.[0]??null);setPdf(null);setIncludeReference(false);setIncludeImages(false)}}/>
    <button className="secondary wide" disabled={!file||pdfBusy||busy} onClick={()=>void parsePdf()}>{pdfBusy?'Извлечение…':'Разобрать PDF локально'}</button>
    {pdfError&&<p role="alert" className="assistant-status">{pdfError}</p>}
    {pdf&&<><p className="assistant-note">Локально: {pdf.extracted_pages} из {pdf.pages} стр.{pdf.pages_truncated?' · остальные страницы не разобраны':''}{pdf.text_truncated?' · текст сокращён':''}. В модель ничего не отправлено.</p>
     {pdf.images.map(i=><figure key={i.page} className="assistant-pdf"><img src={i.data_url} alt={'Предпросмотр PDF, страница '+i.page}/><figcaption>Страница {i.page}</figcaption></figure>)}
     {pdf.image_warning&&<p className="assistant-note">Некоторые изображения недоступны.</p>}
     <label className="field">Извлечённый текст<textarea aria-label="Извлечённый текст PDF" readOnly rows={5} value={pdf.text}/></label>
     {!pdf.text.trim()&&<p className="assistant-note">Текст не извлечён. Для сканированных документов пока нет локального OCR. Если vision разрешён сервером, можно отдельно передать показанные изображения для визуального анализа.</p>}
     <label className="checkbox-row"><input type="checkbox" checked={includeReference} disabled={busy||!pdf.text.trim()} onChange={e=>setIncludeReference(e.target.checked)}/> Передать извлечённый текст PDF при следующем запросе</label>
     <label className="checkbox-row"><input type="checkbox" checked={includeImages} disabled={busy||!status?.pdf_vision||!status.configured||!pdf.vision_supported||!pdf.images.length} onChange={e=>setIncludeImages(e.target.checked)}/> Передать показанные изображения страниц PDF при следующем запросе</label><p className="assistant-note">На изображениях могут оставаться конфиденциальные надписи и координаты. Перед отправкой проверьте содержимое страниц.</p>
     <p className="assistant-note">{status?.pdf_vision&&status.configured&&pdf.vision_supported?'Отметьте только если разрешаете передачу именно показанных растров внешнему провайдеру выбранной модели. Это отдельное разрешение от отправки текста. Модель должна поддерживать vision и выбранный формат ответа; запрос может тарифицироваться.':'Визуальный анализ отключён сервером или модель не настроена. Изображения остаются локальными.'} Оба разрешения действуют только на следующий запрос; исходный PDF и его метаданные не отправляются. Ответы, полученные с референсом, остаются в локальном диалоге и не включаются в последующую отправку истории.</p>
    </>}
   </div>
  </details>
  <div className="assistant-section"><strong>Дополнительная локальная работа с референсом · Слои для обсуждения ({selectedLayers.length}/8)</strong>
   <div className="assistant-layers">{layers.map(l=><label key={l.id} className="checkbox-row"><input type="checkbox" checked={chosen.includes(l.id)} disabled={!chosen.includes(l.id)&&chosen.length>=8} onChange={()=>toggle(l.id)}/><span>{l.title}<small>{kindLabel[l.kind]||l.kind}</small></span></label>)}</div>
  </div>
  <div className="assistant-chat" aria-live="polite">
   {turns.length===0&&<p className="assistant-note">Напишите: «Сделай лес приглушённым, выдели дороги и предложи группы слоёв».</p>}
   {turns.map((t,i)=><article key={i} className={'chat-turn '+t.role}><strong>{t.role==='user'?'Вы':'ИИ'}</strong><p>{t.text}</p>
    {t.result&&<><small>Предложения не применены автоматически.</small>{t.result.proposals.map(p=><div key={p.layer_id} className="assistant-proposal"><strong>{title(p.layer_id)}</strong>{p.style&&<span className="assistant-preview-colors">{[p.style.fill,p.style.stroke,p.style.point].map((c,j)=><i key={j} style={{background:'rgba('+c.slice(0,3).map(v=>Math.round(v*255)).join(',')+','+c[3]+')'}}/>)} ширина {p.style.width}px · радиус {p.style.radius}px</span>}{p.visible!==null&&<span>Видимость: {p.visible?'да':'нет'}</span>}{p.opacity!==null&&<span>Непрозрачность {Math.round(p.opacity*100)}%</span>}<button className="secondary wide" disabled={t.applied?.includes(p.layer_id)||!layers.some(l=>l.id===p.layer_id)} onClick={()=>apply(i,p)}>{t.applied?.includes(p.layer_id)?<><Check size={14}/> Применено к просмотру</>:'Применить к просмотру'}</button></div>)}
    {t.result.groups.length>0&&<div className="assistant-proposal"><strong>Предложенные группы (только просмотр)</strong>{t.result.groups.map((g,j)=><p key={j}>{g.title}: {g.layer_ids.map(title).join(', ')}</p>)}</div>}</>}
   </article>)}
  </div>
  {chatError&&<p className="assistant-status" role="alert">{chatError}</p>}
  <label className="field">Сообщение<textarea rows={3} maxLength={2000} value={message} onChange={e=>setMessage(e.target.value)} placeholder="Опишите задачу"/></label>
  <button className="primary wide" disabled={!status?.enabled||busy||configBusy||pdfBusy||!selectedLayers.length||!message.trim()} onClick={()=>void send()}><Send size={15}/>{busy?'Запрос выполняется…':'Отправить ИИ (внешний запрос)'}</button>
  <button className="text-button" disabled={busy||!turns.length} onClick={()=>{setTurns([]);setChatError('')}}>Очистить локальный диалог</button>
 </div></details>
 </section>
}
