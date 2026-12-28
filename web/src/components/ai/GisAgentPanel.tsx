import {useTranslation} from '../../i18n';
import {useEffect,useMemo,useRef,useState} from 'react';
import {MainContainer,ChatContainer,MessageList,Message,TypingIndicator} from '@chatscope/chat-ui-kit-react';
import '@chatscope/chat-ui-kit-styles/dist/default/styles.min.css';
import Markdown from 'react-markdown';
import {Bot,Database,Send,Square,Trash2,Download} from 'lucide-react';
import {GisAgentClient,contextBytes,applyAgentStylePatch,type AgentResponse,type AgentStatus,type AgentProposal,type AgentSymbolProposal} from '../../sdk/gisAgent';
import type {Layer} from '../../domain/types';
import {mergeBasicStyle} from '../../domain';
const fingerprint=(l:Layer)=>JSON.stringify([l.id,l.kind,l.override??l.style,l.visible,l.opacity]);
type Turn={role:'user'|'assistant';text:string;result?:AgentResponse;privateDerived?:boolean;snapshots?:Record<string,string>;applied?:string[]};
export function GisAgentPanel({prefix,active,layers,referenceText,providerIdentity,onPatch}:{prefix:string;active:boolean;layers:Layer[];referenceText:string;providerIdentity:string;onPatch?:(id:string,patch:Partial<Layer>)=>void|boolean}){
 const {t,language}=useTranslation();
 const sdk=useMemo(()=>new GisAgentClient(prefix),[prefix]);
 const [status,setStatus]=useState<AgentStatus|null>(null),[model,setModel]=useState(''),[msg,setMsg]=useState(''),[context,setContext]=useState(''),[turns,setTurns]=useState<Turn[]>([]),[chosen,setChosen]=useState<string[]>([]),[consent,setConsent]=useState(false),[sampleConsent,setSampleConsent]=useState(false),[sampleColumns,setSampleColumns]=useState<string[]>([]),[referenceConsent,setReferenceConsent]=useState(false),[busy,setBusy]=useState(false),[error,setError]=useState(''),[history,setHistory]=useState(false);
 const abort=useRef<AbortController|null>(null);
 function resetConsent(){setConsent(false);setSampleConsent(false);setReferenceConsent(false);}
 useEffect(()=>{const ctrl=new AbortController();resetConsent();setStatus(null);if(active)sdk.status(ctrl.signal).then(s=>{setStatus(s);setModel(m=>s.models.some(x=>x.id===m)?m:s.models[0]?.id??'');setSampleColumns(old=>old.filter(c=>s.sample_columns.includes(c)));}).catch(e=>{if(!ctrl.signal.aborted)setError(String(e));});return()=>ctrl.abort();},[sdk,active,providerIdentity]);
 useEffect(()=>{resetConsent();},[referenceText]);
 useEffect(()=>{setChosen([]);setTurns([]);setContext('');setHistory(false);setSampleColumns([]);resetConsent();return()=>{abort.current?.abort();};},[sdk]);
 const selected=status?.models.find(x=>x.id===model);const historyText=history?turns.filter(turn=>!turn.privateDerived).map(turn=>`${turn.role}: ${turn.text}`).join('\n'):'';
 const inputContext=[historyText,context].filter(Boolean).join('\n\n');
 const ids=chosen.filter(id=>layers.some(l=>l.id===id));
 const scoped=!!ids.length||!!inputContext;
 const layerScope=JSON.stringify(ids.map(id=>[id,layers.find(l=>l.id===id)?.title]));
 useEffect(()=>{resetConsent();},[layerScope]);
 const referenceAvailable=!!referenceText.trim()&&contextBytes(referenceText)<=65536&&Array.from(referenceText).length<=12000;
 const selectedColumns=sampleColumns.filter(c=>status?.sample_columns.includes(c));
 const used=contextBytes(inputContext)+contextBytes(msg)+(referenceConsent?contextBytes(referenceText):0);
 const maxLayers=status?.max_layers??128;
 const blocked=busy||!status?.enabled||!selected||!msg.trim()||used+2048>selected.input_byte_budget||scoped&&!consent||(scoped||referenceConsent)&&!status.router||sampleConsent&&(!ids.length||!selectedColumns.length)||referenceConsent&&!referenceAvailable;
 async function send(){
  if(blocked||!status||!selected)return;
  const snapshots=Object.fromEntries(layers.filter(l=>ids.includes(l.id)).map(l=>[l.id,fingerprint(l)]));
  const text=msg.trim();setTurns(old=>[...old,{role:'user',text}]);setMsg('');resetConsent();setBusy(true);setError('');const ctrl=new AbortController();abort.current=ctrl;
  try{const res=await sdk.run({model,expected_router:status.router??undefined,message:text,context:inputContext,layers:ids,consent,sample_consent:sampleConsent,sample_columns:sampleConsent?selectedColumns:[],reference:referenceConsent?{text:referenceText,consent:true}:undefined},ctrl.signal);setTurns(old=>[...old,{role:'assistant',text:res.reply,result:res,privateDerived:scoped||referenceConsent||sampleConsent||!!res.trace.length,snapshots}]);}
  catch(e){if(!ctrl.signal.aborted)setError(e instanceof Error?e.message:'Ошибка агента');}
  finally{if(abort.current===ctrl){setBusy(false);abort.current=null;}}
 }
 function currentProposal(turn:Turn,p:AgentProposal){const l=layers.find(l=>l.id===p.layer_id);return l&&turn.snapshots?.[p.layer_id]===fingerprint(l)&&!turn.applied?.includes(p.layer_id)?l:null;}
 function apply(i:number,p:AgentProposal){
  const turn=turns[i],layer=turn&&currentProposal(turn,p);
  if(!layer||!onPatch){setError('Слой изменился. Запросите новое предложение.');return;}
  const patch:Partial<Layer>={};
  if(p.mode==='style_patch'){const old=layer.override??layer.style;if(!old){setError('Основной стиль недоступен.');return;}try{patch.override=applyAgentStylePatch(old,p.style_patch,p.base_style_fields);}catch(e){setError(e instanceof Error?e.message:'Несовместимые настройки стиля');return;}}
  else if(p.style){const old=layer.override??layer.style;if(!old){setError('Основной стиль недоступен.');return;}patch.override=mergeBasicStyle(old,p.style);}
  if(p.visible!==null)patch.visible=p.visible;if(p.opacity!==null)patch.opacity=p.opacity;
  if(onPatch(p.layer_id,patch)===false){setError('Связанный стиль нельзя изменять автоматически.');return;}
  setTurns(old=>old.map((v,n)=>n===i?{...v,applied:[...(v.applied??[]),p.layer_id]}:v));
 }
 function downloadSymbol(p:AgentSymbolProposal){
  const url=URL.createObjectURL(new Blob([p.svg],{type:'image/svg+xml'}));const a=document.createElement('a');a.href=url;a.download='map-symbol.svg';a.click();setTimeout(()=>URL.revokeObjectURL(url),1000);
 }
 return <details className="assistant-section agent-panel"><summary><Bot size={16}/>{" "+t("GIS-агент · анализ данных")}</summary>
 <div className="assistant-fields">
 {!status?.enabled?<p className="assistant-status">{t("Агент отключён. MAP_AI_AGENT=1 и настроенный провайдер.")}</p>:<>
 <label className="field">{t("Модель агента")}<select value={model} disabled={busy} onChange={e=>{setModel(e.target.value);resetConsent();}}>{status.models.map(m=><option key={m.id} value={m.id}>{t("{model} · {tokens} токенов*", {model:m.id,tokens:m.declared_context_tokens.toLocaleString(language==="en"?"en-US":"ru-RU")})}</option>)}</select></label>
 <p className="assistant-note">{t("Получатель данных: {router} · {model}",{router:status.router??t("Не настроен"),model})}</p>
 <div className="field-action"><button type="button" className="secondary" disabled={busy||!layers.length} onClick={()=>{setChosen(layers.slice(0,maxLayers).map(l=>l.id));resetConsent();}}>{t("Весь активный проект")}</button><span className="small">{t("Доступ к слоям: {count}/{total}",{count:ids.length,total:Math.min(layers.length,maxLayers)})}</span></div>
 <details className="assistant-config-help"><summary>{t("Контекст, слои и инструменты")}</summary>
 <p className="small muted">{t("* Окно объявлено администратором, не подтверждается API модели. Лимит UTF-8 задаётся администратором (1–4 байта на токен); точный лимит проверяет провайдер.")}</p>
 <label className="field">{t("Дополнительный контекст")}<textarea rows={3} value={context} onChange={e=>{setContext(e.target.value);resetConsent();}} placeholder={t("Документация, схема, уточнения")} disabled={busy}/></label>
 <label className="field">{t("Загрузить текстовый контекст")}<input type="file" accept=".txt,.md,.json,.sql,.csv,text/plain" disabled={busy} onChange={async e=>{const f=e.target.files?.[0];if(!f)return;if(f.size>4000000){setError("Файл превышает лимит контекста 4 МБ");return;}try{setContext(await f.text());resetConsent();setError('');}catch{setError("Не удалось прочитать файл");}}}/></label>
 <label className="checkbox-row"><input type="checkbox" checked={history} disabled={busy} onChange={e=>{setHistory(e.target.checked);resetConsent();}}/>{" "+t("Передать историю чата без ответов с данными и наблюдений инструментов")}</label>
 {selected&&<p className="small muted">{t("Контекст: {used} / {limit} байт; дополнительно резерв для схемы и ответа.", {used:used.toLocaleString(language==="en"?"en-US":"ru-RU"),limit:selected.input_byte_budget.toLocaleString(language==="en"?"en-US":"ru-RU")})}</p>}
 <div className="block-heading"><Database size={15}/>{" "+t("Слои для инструментов ({count}/{limit})",{count:ids.length,limit:maxLayers})}</div>
 <div className="field-action"><button type="button" className="secondary" disabled={busy||!layers.length} onClick={()=>{setChosen(layers.slice(0,maxLayers).map(l=>l.id));resetConsent();}}>{t("Выбрать доступные слои")}</button><button type="button" className="secondary" disabled={busy||!ids.length} onClick={()=>{setChosen([]);resetConsent();}}>{t("Снять выбор")}</button></div>
 {layers.length>maxLayers&&<p className="small muted">{t("За запрос доступно до {limit} слоёв.",{limit:maxLayers})}</p>}
 <div className="assistant-layers">{layers.map(l=><label key={l.id} className="checkbox-row"><input type="checkbox" checked={ids.includes(l.id)} disabled={busy||!ids.includes(l.id)&&ids.length>=maxLayers} onChange={()=>{setChosen(old=>old.includes(l.id)?old.filter(x=>x!==l.id):[...old,l.id]);resetConsent();}}/>{l.title}</label>)}</div>
 <p className="small muted">{t("Схема, стили, проверка запросов, оценка плана и ограниченная выборка. SVG и стили требуют просмотра.")}</p>
 <div className="block-heading">{t("Значения из данных (необязательно)")}</div>
 <p className="small muted">{t("До 20 строк, только выбранные колонки, разрешённые администратором; без геометрии и растровых пикселей.")}</p>
 <div className="assistant-layers">{status.sample_columns.map(col=><label key={col} className="checkbox-row"><input type="checkbox" checked={selectedColumns.includes(col)} disabled={busy||!ids.length} onChange={()=>{setSampleColumns(old=>old.includes(col)?old.filter(c=>c!==col):[...old,col]);setSampleConsent(false);}}/>{col}</label>)}</div>
 {!status.sample_columns.length&&<p className="small muted">{t("Нет разрешённых колонок; выборка отключена.")}</p>}
 {referenceAvailable&&<><div className="block-heading">{t("Текст PDF для анализа")}</div><textarea readOnly aria-label={t("Извлечённый текст PDF для агента")} rows={3} value={referenceText}/><p className="small muted">{t("Только локально извлечённый текст; изображения и оригинал не передаются.")}</p></>}
 </details>
 {scoped&&<label className="checkbox-row"><input type="checkbox" checked={consent} disabled={busy} onChange={e=>setConsent(e.target.checked)}/>{" "+t("Разрешаю передачу выбранной структуры, стилей, условий запросов и дополнительного контекста указанному провайдеру.")}</label>}
 {!!ids.length&&!!selectedColumns.length&&<label className="checkbox-row"><input type="checkbox" checked={sampleConsent} disabled={busy} onChange={e=>setSampleConsent(e.target.checked)}/>{" "+t("Отдельно разрешаю отправить значения и оценки плана выбранных колонок.")}</label>}
 {referenceAvailable&&<label className="checkbox-row"><input type="checkbox" checked={referenceConsent} disabled={busy} onChange={e=>setReferenceConsent(e.target.checked)}/>{" "+t("Отдельно разрешаю отправить извлечённый текст PDF агенту.")}</label>}
 <MainContainer className="gis-agent-chat" style={{height:350}}><ChatContainer><MessageList typingIndicator={busy?<TypingIndicator content={t("Агент анализирует…")}/>:undefined}>
 {turns.map((turn,i)=><Message key={i} model={{direction:turn.role==='user'?'outgoing':'incoming',position:'single',type:'custom',sender:turn.role==='user'?t("Вы"):t("GIS агент")}}><Message.CustomContent><div className="agent-message"><Markdown skipHtml components={{a:({children})=><span>{children}</span>,img:()=>null}}>{turn.text}</Markdown>{turn.result&&<details><summary>{t("Инструменты: {count} · {status}", {count:turn.result.trace.length,status:turn.result.complete?t("завершено"):turn.result.stop_reason==='repeated_tool'?t("повтор инструмента"):t("лимит шагов")})}</summary>{turn.result.trace.map((o,j)=><details key={j}><summary>{o.tool} · {o.layer}</summary><pre>{JSON.stringify(o.result,null,2)}</pre></details>)}</details>}{turn.result?.proposals?.map(p=><div key={p.layer_id} className="assistant-proposal agent-proposal"><strong>{layers.find(l=>l.id===p.layer_id)?.title??t("Слой недоступен")}</strong>{p.style&&<span className="assistant-preview-colors">{[p.style.fill,p.style.stroke,p.style.point].map((c,j)=><i key={j} style={{background:'rgba('+c.slice(0,3).map(v=>Math.round(v*255)).join(',')+','+c[3]+')'}}/>)}{" "+t("ширина {width}px · радиус {radius}px",{width:p.style.width,radius:p.style.radius})}</span>}{p.visible!==null&&<span>{t("Видимость:")+" "}{p.visible?t("да"):t("нет")}</span>}{p.opacity!==null&&<span>{t("Непрозрачность {value}%",{value:Math.round(p.opacity*100)})}</span>}{p.mode==='style_patch'?<><details><summary>{t("Изменения стиля ({count})",{count:Object.keys(p.style_patch??{}).length})}</summary><pre>{JSON.stringify(p.style_patch,null,2)}</pre></details><small>{t("Меняются только указанные поля. Проект не сохраняется автоматически.")}</small></>:<small>{t("Основной стиль; расширенные настройки сохранены. Проект не сохраняется автоматически.")}</small>}<button type="button" className="secondary wide" disabled={!onPatch||!currentProposal(turn,p)} onClick={()=>apply(i,p)}>{turn.applied?.includes(p.layer_id)?t("Применено к черновику"):currentProposal(turn,p)?t("Применить к черновику"):t("Слой изменился")}</button></div>)}{turn.result?.symbol_proposals?.map(p=><div key={'symbol-'+p.layer_id} className="assistant-proposal agent-symbol-proposal"><strong>{p.title}</strong><img src={p.preview_png} width={64} height={64} alt={t("Предпросмотр символа SVG")} style={{objectFit:'contain',background:'#fff',border:'1px solid #9a9a9a'}}/><small>{t("Проверенный SVG. Скачайте и импортируйте вручную; проект не изменён.")}</small><button type="button" className="secondary wide" onClick={()=>downloadSymbol(p)}><Download size={14}/>{" "+t("Скачать SVG")}</button></div>)}</div></Message.CustomContent></Message>)}
 </MessageList></ChatContainer></MainContainer>
 <label className="field">{t("Задание агенту")}<textarea rows={3} value={msg} onChange={e=>setMsg(e.target.value)} placeholder={t("Проанализируй схему выбранного слоя и предложи фильтр…")} disabled={busy}/></label>
 <p className="assistant-note">{t("Текст и выбранный контекст передаются внешней модели. Не вводите секреты.")}{" "+t("Возможна тарификация. Разрешения действуют только на следующий запрос.")}</p>
 <div className="field-action"><button className="primary" disabled={!!blocked} onClick={()=>void send()}><Send size={14}/>{" "+t("Отправить")}</button>{busy&&<button className="secondary" onClick={()=>{abort.current?.abort();setBusy(false);}}><Square size={14}/>{" "+t("Отменить ожидание")}</button>}<button aria-label={t("Очистить чат")} className="secondary" disabled={busy} onClick={()=>{setTurns([]);setError('');resetConsent();}}><Trash2 size={14}/></button></div>
 </>}{error&&<p className="warning-text small" role="alert">{t(error)}</p>}
 </div></details>;
}
