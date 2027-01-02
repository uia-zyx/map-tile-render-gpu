import {StudioButton} from "../layout/StudioGlassControls";
import {useEffect,useRef,useState} from "react";
import {History,RotateCcw,RefreshCw,X} from "lucide-react";
import {getJson,postJson} from "../../api/client";
import {useTranslation} from "../../i18n";
import "./projectHistory.css";
type Revision={revision:string;created_ms:number;reason:string;current:boolean;restored_from?:string|null};
type HistoryData={enabled:boolean;limit:number;current_revision:string;revisions:Revision[]};
type BuiltinStyle={available:boolean;release?:string;revision?:string;update_available?:boolean;changes?:{updated:number;added:number;customized:number}};
type RevisionDiff={current_revision:string;target_revision:string;metadata:string[];nodes:{added:number;removed:number;changed:number;order_changed:boolean}};
const reasons:Record<string,string>={initial:"Первоначальная версия",save:"Сохранение",rollback:"Восстановление",recovered:"Обнаруженное изменение"};
const fields:Record<string,string>={title:"Название",view:"Вид",sources:"Источники",style_library:"Библиотека стилей",palettes:"Палитры"};
export function ProjectHistory({prefix,onClose,onRestored}:{prefix:string;onClose:()=>void;onRestored:(kind?:"style")=>Promise<void>}){
 const {t,language}=useTranslation();
 const dialog=useRef<HTMLDialogElement>(null),controller=useRef<AbortController|null>(null);
 const [builtin,setBuiltin]=useState<BuiltinStyle|null>(null);
 const [data,setData]=useState<HistoryData|null>(null),[selected,setSelected]=useState<Revision|null>(null),[diff,setDiff]=useState<RevisionDiff|null>(null),[busy,setBusy]=useState(false),[error,setError]=useState('');
 async function load(){
  controller.current?.abort();const ctrl=new AbortController();controller.current=ctrl;setBusy(true);setError('');setSelected(null);setDiff(null);setBuiltin(null);
  try{const [result,style]=await Promise.all([getJson<HistoryData>(prefix+"/history",ctrl.signal),getJson<BuiltinStyle>(prefix+"/builtin-style",ctrl.signal).catch(()=>null)]);if(!ctrl.signal.aborted){setData(result);setBuiltin(style);}}catch{if(!ctrl.signal.aborted)setError("История версий недоступна.");}
  finally{if(!ctrl.signal.aborted)setBusy(false);}
 }
 useEffect(()=>{const d=dialog.current;if(d&&!d.open)d.showModal();void load();return()=>{controller.current?.abort();d?.close();};},[prefix]);
 async function inspect(row:Revision){
  controller.current?.abort();const ctrl=new AbortController();controller.current=ctrl;setBusy(true);setError('');setSelected(row);setDiff(null);
  try{const result=await getJson<RevisionDiff>(prefix+"/history/"+encodeURIComponent(row.revision)+"/diff",ctrl.signal);if(!ctrl.signal.aborted)setDiff(result);}
  catch{if(!ctrl.signal.aborted)setError("Версия недоступна. Обновите историю.");}finally{if(!ctrl.signal.aborted)setBusy(false);}
 }
 async function restore(){
  if(!selected||!diff||!data||diff.current_revision!==data.current_revision)return;
  if(!window.confirm(t("Восстановить выбранную версию? Текущая версия останется в истории, файлы не удаляются.")))return;
  setBusy(true);setError('');
  try{
   const result=await postJson<{applied:boolean;revision:string}>(prefix+"/history/"+encodeURIComponent(selected.revision)+"/rollback",{expected_revision:diff.current_revision});
   if(!result.applied)throw Error("rollback");await onRestored();
  }catch(e){setError(e instanceof Error&&e.message.startsWith("HTTP 409")?"Проект изменился на сервере. Обновите историю и повторите.":"Не удалось восстановить версию.");setBusy(false);}
 }
 async function updateBuiltin(){
  if(!builtin?.update_available||!builtin.release||!builtin.revision||data?.current_revision!==builtin.revision)return;
  if(!window.confirm(t("Применить актуальное встроенное оформление? Оно заменит оформление совпадающих стандартных слоёв. Данные, рельеф, пользовательские слои и предыдущая версия сохранятся.")))return;
  setBusy(true);setError('');
  try{const result=await postJson<{applied:boolean}>(prefix+"/builtin-style",{expected_revision:builtin.revision,release:builtin.release});if(result.applied)await onRestored("style");else await load();}
  catch(e){setError(e instanceof Error&&e.message.startsWith("HTTP 409")?"Проект изменился на сервере. Обновите историю и повторите.":"Не удалось обновить встроенный стиль.");setBusy(false);}
 }
 return <dialog ref={dialog} className="project-history-dialog" aria-label={t("История версий")} onCancel={e=>{e.preventDefault();if(!busy)onClose();}}>
   <header><h2><History size={20}/> {t("История версий")}</h2><StudioButton className="icon-btn" aria-label={t("Закрыть историю")} disabled={busy} onClick={onClose}><X size={18}/></StudioButton></header>
   <div className="project-history-body">
    <p>{t("Хранятся последние {count} сохранённых версий настроек. Файлы и исходные данные не откатываются.",{count:data?.limit??16})}</p>
    <StudioButton className="secondary" disabled={busy} onClick={load}><RefreshCw size={15}/> {t("Обновить историю")}</StudioButton>
    {builtin?.available&&<section className="project-history-diff" aria-label={t("Встроенное оформление")}>
      <h3>{t("Встроенное оформление")}</h3>
      <p>{t("Версия каталога")}: <code>{builtin.release}</code> · {t(builtin.update_available?"Доступно обновление":"Оформление актуально")}</p>
      {builtin.update_available&&<p>{t("Слоёв к обновлению: {count}",{count:(builtin.changes?.updated??0)+(builtin.changes?.added??0)})}</p>}
      <StudioButton className="secondary" disabled={busy||!builtin.update_available||data?.current_revision!==builtin.revision} onClick={updateBuiltin}><RefreshCw size={15}/> {t("Обновить встроенный стиль")}</StudioButton>
      <small>{t("Импорт PBF и рельефа не требуется. Предыдущая версия останется в истории.")}</small>
    </section>}
    {error&&<p role="alert" className="notice">{t(error)}</p>}
    {busy&&<p role="status">{t("Загрузка…")}</p>}
    {data?.revisions.map(row=><button key={row.revision} className={"project-history-row"+(selected?.revision===row.revision?" selected":"")} disabled={busy} onClick={()=>inspect(row)}>
      <span>{t(reasons[row.reason]??"Сохранение")} {row.current&&<strong className="tag">{t("Текущая")}</strong>}</span>
      <time>{row.created_ms?new Date(row.created_ms).toLocaleString(language==="en"?"en-US":"ru-RU"):t("Дата исходной версии неизвестна")}</time>
      <small>#{row.revision.split("-")[0]}</small>
    </button>)}
    {diff&&selected&&<section aria-label={t("Отличия от текущей версии")} className="project-history-diff">
      <h3>{t("Отличия от текущей версии")}</h3>
      <dl><div><dt>{t("Добавлено объектов стиля")}</dt><dd>{diff.nodes.added}</dd></div><div><dt>{t("Удалено объектов стиля")}</dt><dd>{diff.nodes.removed}</dd></div><div><dt>{t("Изменено объектов стиля")}</dt><dd>{diff.nodes.changed}</dd></div><div><dt>{t("Порядок слоёв")}</dt><dd>{t(diff.nodes.order_changed?"Изменён":"Без изменений")}</dd></div></dl>
      {diff.metadata.length>0&&<p>{t("Другие изменения:")} {diff.metadata.map(x=>t(fields[x]??"Настройки")).join(", ")}</p>}
      {diff.current_revision!==data?.current_revision&&<p role="alert">{t("Проект изменился на сервере. Обновите историю и повторите.")}</p>}
      <StudioButton className="secondary wide" disabled={busy||selected.current||diff.current_revision!==data?.current_revision} onClick={restore}><RotateCcw size={17}/> {t("Восстановить как новую версию")}</StudioButton>
    </section>}
   </div>
 </dialog>;
}
