import {useTranslation} from '../i18n';
import {useEffect,useMemo,useRef,useState} from 'react';
import {MainContainer,ChatContainer,MessageList,Message,TypingIndicator} from '@chatscope/chat-ui-kit-react';
import '@chatscope/chat-ui-kit-styles/dist/default/styles.min.css';
import Markdown from 'react-markdown';
import {Bot,Database,Send,Square,Trash2} from 'lucide-react';
import {GisAgentClient,contextBytes,type AgentResponse,type AgentStatus} from '../sdk/gisAgent';
import type {Layer} from '../types';
type Turn={role:'user'|'assistant';text:string;result?:AgentResponse};
export function GisAgentPanel({prefix,active,layers}:{prefix:string;active:boolean;layers:Layer[]}){
 const {t,language}=useTranslation();
 const sdk=useMemo(()=>new GisAgentClient(prefix),[prefix]);
 const [status,setStatus]=useState<AgentStatus|null>(null),[model,setModel]=useState(''),[msg,setMsg]=useState(''),[context,setContext]=useState(''),[turns,setTurns]=useState<Turn[]>([]),[chosen,setChosen]=useState<string[]>([]),[consent,setConsent]=useState(false),[busy,setBusy]=useState(false),[error,setError]=useState(''),[history,setHistory]=useState(false);
 const abort=useRef<AbortController|null>(null);
 useEffect(()=>{const ctrl=new AbortController();if(active)sdk.status(ctrl.signal).then(s=>{setStatus(s);setModel(m=>s.models.some(x=>x.id===m)?m:s.models[0]?.id??'');}).catch(e=>{if(!ctrl.signal.aborted)setError(String(e));});return()=>ctrl.abort();},[sdk,active]);
 useEffect(()=>()=>{abort.current?.abort();},[sdk]);
 const selected=status?.models.find(x=>x.id===model);const historyText=history?turns.map(t=>`${t.role}: ${t.text}`).join('\n'):'';
 const inputContext=[historyText,context].filter(Boolean).join('\n\n');const used=contextBytes(inputContext)+contextBytes(msg);
 const ids=chosen.filter(id=>layers.some(l=>l.id===id));
 async function send(){if(!status?.enabled||!selected||busy||!msg.trim()||ids.length&&!consent||used+2048>selected.input_byte_budget)return;const text=msg.trim();setTurns(t=>[...t,{role:'user',text}]);setMsg('');setConsent(false);setBusy(true);setError('');const ctrl=new AbortController();abort.current=ctrl;
  try{const res=await sdk.run({model,expected_router:status.router??undefined,message:text,context:inputContext,layers:ids,consent},ctrl.signal);setTurns(t=>[...t,{role:'assistant',text:res.reply,result:res}]);}catch(e){if(!ctrl.signal.aborted)setError(e instanceof Error?e.message:'Ошибка агента');}finally{if(abort.current===ctrl){setBusy(false);abort.current=null;}}
 }
 return <details className="assistant-section agent-panel"><summary><Bot size={16}/>{" "+t("GIS-агент · анализ данных")}</summary>
 <div className="assistant-fields">

 {!status?.enabled?<p className="assistant-status">{t("Агент отключён. MAP_AI_AGENT=1 и настроенный провайдер.")}</p>:<>
 <label className="field">{t("Модель агента")}<select value={model} disabled={busy} onChange={e=>{setModel(e.target.value);setConsent(false);}}>{status.models.map(m=><option key={m.id} value={m.id}>{t("{model} · {tokens} токенов*", {model:m.id,tokens:m.declared_context_tokens.toLocaleString(language==="en"?"en-US":"ru-RU")})}</option>)}</select></label>
 <details className="assistant-config-help"><summary>{t("Контекст, слои и инструменты")}</summary>
 <p className="small muted">{t("* Окно объявлено администратором, не подтверждается API модели. Лимит UTF-8 задаётся администратором (1–4 байта на токен); точный лимит проверяет провайдер.")}</p>
 <label className="field">{t("Дополнительный контекст")}<textarea rows={3} value={context} onChange={e=>setContext(e.target.value)} placeholder={t("Документация, схема, уточнения")} disabled={busy}/></label>
 <label className="field">{t("Загрузить текстовый контекст")}<input type="file" accept=".txt,.md,.json,.sql,.csv,text/plain" disabled={busy} onChange={async e=>{const f=e.target.files?.[0];if(!f)return;if(f.size>4000000){setError("Файл превышает лимит контекста 4 МБ");return;}try{setContext(await f.text());setError('');}catch{setError("Не удалось прочитать файл");}}}/></label>
 <label className="checkbox-row"><input type="checkbox" checked={history} disabled={busy} onChange={e=>setHistory(e.target.checked)}/>{" "+t("Передать историю этого чата (без результатов инструментов)")}</label>
 {selected&&<p className="small muted">{t("Контекст: {used} / {limit} байт; дополнительно резерв для схемы и ответа.", {used:used.toLocaleString(language==="en"?"en-US":"ru-RU"),limit:selected.input_byte_budget.toLocaleString(language==="en"?"en-US":"ru-RU")})}</p>}
 <div className="block-heading"><Database size={15}/>{" "+t("Слои для инструментов ({count}/8)",{count:ids.length})}</div>
 <div className="assistant-layers">{layers.map(l=><label key={l.id} className="checkbox-row"><input type="checkbox" checked={ids.includes(l.id)} disabled={busy||!ids.includes(l.id)&&ids.length>=8} onChange={()=>{setChosen(old=>old.includes(l.id)?old.filter(x=>x!==l.id):[...old,l.id]);setConsent(false);}}/>{l.title}</label>)}</div>
 <p className="small muted">{t("Разрешённые колонки выборки:")+" "}{status.sample_columns.join(', ')||t("нет; выборка отключена")}{t(". SQL произвольного вида и изменение БД запрещены.")}</p></details>
 {!!ids.length&&<label className="checkbox-row"><input type="checkbox" checked={consent} disabled={busy} onChange={e=>setConsent(e.target.checked)}/>{" "+t("Разрешаю передать внешней модели метаданные и ограниченные результаты выбранных слоёв. Возможна тарификация.")}</label>}
 <MainContainer className="gis-agent-chat" style={{height:350}}><ChatContainer><MessageList typingIndicator={busy?<TypingIndicator content={t("Агент анализирует…")}/>:undefined}>
 {turns.map((turn,i)=><Message key={i} model={{direction:turn.role==='user'?'outgoing':'incoming',position:'single',type:'custom',sender:turn.role==='user'?t("Вы"):t("GIS агент")}}><Message.CustomContent><div className="agent-message"><Markdown skipHtml components={{a:({children})=><span>{children}</span>,img:()=>null}}>{turn.text}</Markdown>{turn.result&&<details><summary>{t("Инструменты: {count} · {status}", {count:turn.result.trace.length,status:turn.result.complete?t("завершено"):t("лимит шагов")})}</summary>{turn.result.trace.map((o,j)=><details key={j}><summary>{o.tool} · {o.layer}</summary><pre>{JSON.stringify(o.result,null,2)}</pre></details>)}</details>}</div></Message.CustomContent></Message>)}
 </MessageList></ChatContainer></MainContainer>
 <label className="field">{t("Задание агенту")}<textarea rows={3} value={msg} onChange={e=>setMsg(e.target.value)} placeholder={t("Проанализируй схему выбранного слоя и предложи фильтр…")} disabled={busy}/></label>
 <p className="assistant-note">{t("Текст и выбранный контекст передаются внешней модели. Не вводите секреты.")}</p>
 <div className="field-action"><button className="primary" disabled={busy||!msg.trim()||!selected||used+2048>selected.input_byte_budget||!!ids.length&&!consent} onClick={()=>void send()}><Send size={14}/>{" "+t("Отправить")}</button>{busy&&<button className="secondary" onClick={()=>{abort.current?.abort();setBusy(false);}}><Square size={14}/>{" "+t("Отменить ожидание")}</button>}<button aria-label={t("Очистить чат")} className="secondary" disabled={busy} onClick={()=>{setTurns([]);setError('');}}><Trash2 size={14}/></button></div>
 </>}{error&&<p className="warning-text small" role="alert">{t(error)}</p>}
 </div></details>;
}
