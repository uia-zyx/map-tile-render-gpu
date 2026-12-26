import {useEffect,useRef,useState} from 'react';
import {Palette,RefreshCw,X,Check} from 'lucide-react';
import {getJson,postJson} from '../api';
import {useTranslation} from '../i18n';
import type {ActiveProject} from '../types';
import './templateRefresh.css';
type Preset={id:string;title:string};
type Change={property:string;before:unknown;after:unknown};
type LayerPreview={id:string;title:string;changes:Change[]};
type Preview={revision:string;layers:LayerPreview[];skipped:number;missing:number};
type Selection={layer_id:string;property:string};
const key=(layer:string,property:string)=>JSON.stringify([layer,property]);
const labels:Record<string,string>={
 'style.fill':'Заливка','style.polygon_fills':'Компоненты заливки','style.expressions':'Выражения стиля','style.symbol_passes':'Проходы отрисовки',
 'style.feature_fill':'Цвета по значениям','style.point_outline':'Обводка точки','style.stroke':'Контур','style.width':'Толщина линии',
 'style.point':'Цвет точки','style.radius':'Размер точки','style.generalize':'Упрощение','style.generalization':'Правила упрощения',
 'style.road_attributes':'Атрибуты линии','style.line_options':'Параметры линии','style.road_options':'Параметры сети',
 'style.point_declutter':'Разнесение точек','style.building_aggregation':'Агрегация объектов','style.label':'Подписи',
 'style.dash':'Штриховка линии','style.casing':'Внешний контур','style.symbol':'Символ','style.hatch':'Штриховка',
 'style.pattern':'Текстура','style.point_asset':'Изображение точки','style.civil_symbols':'Автоматические символы',
 'style.civil_symbols_monochrome':'Монохромные символы','style.civil_symbols_fallback':'Резервный символ',
 'style.civil_symbols_historical':'Набор символов','opacity':'Непрозрачность','blend_mode':'Режим смешивания',
 'hillshade':'Теневой рельеф','raster_display':'Отображение растра',
};
function ValuePreview({value}:{value:unknown}){
 const {t}=useTranslation();
 if(value===null||value===undefined)return <span className="template-value muted">—</span>;
 if(Array.isArray(value)&&value.length===4&&value.every(n=>typeof n==='number'&&Number.isFinite(n)&&n>=0&&n<=1)){
  const [r,g,b,a]=value as number[];
  const hex='#'+[r,g,b].map(n=>Math.round(n*255).toString(16).padStart(2,'0')).join('').toUpperCase();
  return <span className="template-value" title={hex+' · '+Math.round(a*100)+'%'}><i style={{background:'rgba('+[Math.round(r*255),Math.round(g*255),Math.round(b*255),a].join(',')+')'}}/>{hex}{a!==1&&' · '+Math.round(a*100)+'%'}</span>;
 }
 if(typeof value==='boolean')return <span className="template-value">{value?t("Да"):t("Нет")}</span>;
 if(typeof value==='object')return <details className="template-value"><summary>{t("Параметры")}</summary><pre>{JSON.stringify(value,null,2)}</pre></details>;
 return <span className="template-value" title={String(value)}>{String(value)}</span>;
}
export function TemplateRefresh({prefix,revision,scope,onClose,onApplied}:{prefix:string;revision:string;scope:string;onClose:()=>void;onApplied:(active:ActiveProject)=>Promise<void>}){
 const {t}=useTranslation();
 const dialog=useRef<HTMLDialogElement>(null),controller=useRef<AbortController|null>(null);
 const [presets,setPresets]=useState<Preset[]>([]),[preset,setPreset]=useState(''),[preview,setPreview]=useState<Preview|null>(null),[chosen,setChosen]=useState<Set<string>>(new Set()),[busy,setBusy]=useState(false),[error,setError]=useState('');
 useEffect(()=>{const d=dialog.current;if(d&&!d.open)d.showModal();
  const ctrl=new AbortController();controller.current=ctrl;
  getJson<{presets?:Preset[]}>('/api/projects',ctrl.signal).then(result=>{
   if(ctrl.signal.aborted)return;const items=Array.isArray(result.presets)?result.presets:[];setPresets(items);
   const prefer=scope.replace(/^example-/,'');setPreset(items.some(p=>p.id===prefer)?prefer:items[0]?.id??'');
  }).catch(()=>{if(!ctrl.signal.aborted)setError('Шаблоны недоступны')});
  return()=>{controller.current?.abort();d?.close();};
 },[prefix,scope]);
 async function inspect(){
  if(!preset||busy)return;controller.current?.abort();const ctrl=new AbortController();controller.current=ctrl;setBusy(true);setError('');setPreview(null);setChosen(new Set());
  try{const p=await postJson<Preview>(prefix+'/template-preview',{preset,expected_revision:revision},ctrl.signal);
   if(!ctrl.signal.aborted){if(p.revision!==revision||!Array.isArray(p.layers))throw Error('preview');setPreview(p);}
  }catch(e){if(!ctrl.signal.aborted)setError(e instanceof Error&&e.message.startsWith('HTTP 409')?'Проект изменился. Обновите карту.':'Не удалось сравнить шаблон');}
  finally{if(!ctrl.signal.aborted)setBusy(false);}
 }
 function toggle(layer:LayerPreview,property?:string){
  const keys=(property?[property]:layer.changes.map(c=>c.property)).map(p=>key(layer.id,p));setChosen(prev=>{const next=new Set(prev),all=keys.every(k=>next.has(k));for(const k of keys){if(all)next.delete(k);else next.add(k)}return next;});
 }
 const total=preview?.layers.reduce((a,l)=>a+l.changes.length,0)??0;
 async function apply(){
  if(!preview||preview.revision!==revision||!chosen.size||busy)return;const selected:Selection[]=preview.layers.flatMap(layer=>layer.changes.filter(c=>chosen.has(key(layer.id,c.property))).map(c=>({layer_id:layer.id,property:c.property})));
  setBusy(true);setError('');
  try{const result=await postJson<ActiveProject>(prefix+'/template-apply',{preset,expected_revision:preview.revision,selected});if(!result.applied||result.id!==scope)throw Error('apply');await onApplied(result);}
  catch(e){setError(e instanceof Error&&e.message.startsWith('HTTP 409')?'Проект изменился. Обновите карту.':'Выбранные параметры несовместимы. Попробуйте выбрать связанные параметры вместе.');setBusy(false);}
 }
 return <dialog ref={dialog} className="template-refresh-dialog" aria-label={t("Обновить стили из шаблона")} onCancel={e=>{e.preventDefault();if(!busy)onClose();}}>
  <header><h2><Palette size={19}/>{t("Обновить стили из шаблона")}</h2><button className="icon-btn" disabled={busy} onClick={onClose} aria-label={t("Закрыть обновление стилей")}><X size={18}/></button></header>
  <div className="template-refresh-body"><p>{t("Выберите только нужные изменения. Данные, фильтры, порядок и остальные настройки сохранятся.")}</p>
   <div className="template-refresh-toolbar"><select aria-label={t("Шаблон оформления")} value={preset} disabled={busy} onChange={e=>{setPreset(e.target.value);setPreview(null);setChosen(new Set());setError('')}}><option value="">{t("Выберите шаблон")}</option>{presets.map(p=><option key={p.id} value={p.id}>{t(p.title)}</option>)}</select><button className="secondary" disabled={!preset||busy} onClick={inspect}><RefreshCw size={15}/>{t("Сравнить")}</button></div>
   {error&&<div role="alert" className="notice warning">{t(error)}</div>}
   {busy&&<p role="status">{t("Загрузка…")}</p>}
   {preview&&<>
    <div className="template-refresh-toolbar template-count"><strong>{t("Изменения: {count}",{count:total})}</strong><button className="text-button" disabled={busy||!total} onClick={()=>setChosen(new Set(preview.layers.flatMap(l=>l.changes.map(c=>key(l.id,c.property)))))}>{t("Выбрать всё")}</button><button className="text-button" disabled={busy||!chosen.size} onClick={()=>setChosen(new Set())}>{t("Снять выбор")}</button></div>
    {!!(preview.skipped||preview.missing)&&<p className="muted">{t("Несовпадающие или общие слои пропущены: {skipped}; отсутствующие слои не добавляются: {missing}.",{skipped:preview.skipped,missing:preview.missing})}</p>}
    {!total&&<p role="status">{t("Нет изменений для совпадающих слоёв")}</p>}
    {preview.layers.map(l=><details className="template-refresh-layer" key={l.id}><summary><span>{l.title}</span><small>{l.changes.filter(c=>chosen.has(key(l.id,c.property))).length}/{l.changes.length}</small></summary><label className="checkbox-row template-select-layer"><input type="checkbox" disabled={busy} checked={l.changes.every(c=>chosen.has(key(l.id,c.property)))} onChange={()=>toggle(l)}/>{t("Все параметры слоя")}</label>
     {l.changes.map(c=><div className="template-refresh-change" key={c.property}><label className="checkbox-row"><input type="checkbox" disabled={busy} data-template-layer={l.id} data-template-property={c.property} checked={chosen.has(key(l.id,c.property))} onChange={()=>toggle(l,c.property)}/>{t(labels[c.property]??c.property)}</label><div className="template-refresh-values"><ValuePreview value={c.before}/><span>→</span><ValuePreview value={c.after}/></div></div>)}
    </details>)}</>}
  </div>
  <footer><span>{t("Выбрано: {count}",{count:chosen.size})}</span><button className="primary" disabled={busy||!preview||!chosen.size||preview.revision!==revision} onClick={apply}><Check size={16}/>{t("Применить выбранное")}</button></footer>
 </dialog>;
}
