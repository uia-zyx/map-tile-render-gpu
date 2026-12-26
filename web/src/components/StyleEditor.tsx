import {FeatureFilterOptions} from './FeatureFilterOptions';
import {FieldFormatEditor} from './StyleExpressionOptions';
import {useTranslation} from '../i18n';
import {useEffect,useRef,useState,useReducer} from 'react';
import {Palette,RotateCcw,Check,Save,Type,MapPin,MoveHorizontal,Square,SlidersHorizontal,Undo2,Redo2} from 'lucide-react';
import type {LabelStyle,Layer,Rgba,Style,Template,MaskSource,SpatialMask,ProjectPalette} from '../types';
import {availableFonts,DEFAULT_FONT,fontKey,normalizeFont,clamp,hex,normalizeStyle,validLabelFields,rgba,topoStyle,mergeBasicStyle} from '../domain';
import {PatternOptions} from './PatternOptions';
import {PointAssetOptions} from './PointAssetOptions';
import {GeneralizationOptions} from './GeneralizationOptions';
import {PointDeclutterOptions} from './PointDeclutterOptions';
import {BuildingAggregationOptions} from './BuildingAggregationOptions';
import {LineAppearanceOptions} from './LineAppearanceOptions';
import {MaskAttributeField} from './MaskAttributeField';
import {CasingOptions,SymbolOptions,HatchOptions} from './SymbolizationOptions';
import {StyleExpressionOptions} from './StyleExpressionOptions';
import {SymbolPassOptions} from './SymbolPassOptions';
import {hasSymbolPasses,validSymbolPassStyle} from '../symbolPassDomain';
import {PaletteSwatches} from './ProjectStyleLibrary';
import {hasExpressions,validExpressionStyle} from '../styleExpressionDomain';
import {FontCatalogDialog,fontDisplayName} from './FontCatalogDialog';
import {styleDraftReducer,styleHistory} from '../styleDraftHistory';
type Props={sharedEditing?:boolean;palettes?:ProjectPalette[];expressionSupport?:boolean;symbolPassSupport?:boolean;spatialMaskSupport?:boolean;layers?:Layer[];lineOptionsSupport?:boolean;pointOutlineSupport?:boolean;featureFillSupport?:boolean;layer:Layer;zoom:number;onApply:(s:Style|null)=>void;onDirty?:(dirty:boolean)=>void;templates:Template[];onSaveTemplate:(t:Template)=>boolean;labelSupport:boolean;dashSupport:boolean;casingSupport:boolean;symbolSupport:boolean;hatchSupport:boolean;patternSupport?:boolean;pointAssetSupport?:boolean;civilSymbolSupport?:boolean;patternPrefix?:string;labelFonts?:unknown};
const countKey=(count:number,language:string,one:string,few:string,many:string)=>{const rule=new Intl.PluralRules(language).select(count);return rule==='one'?one:rule==='few'?few:many;};
const labelDefault:LabelStyle={field:'name',size:14,color:[.12,.16,.19,1],halo:[1,1,1,1],halo_width:1.5,placement:'auto',suffix:'',repeat_distance:256,min_zoom:0,max_zoom:22};
const cssColor=(c:Rgba)=>'rgba('+c.slice(0,3).map(v=>Math.round(v*255)).join(',')+','+c[3]+')';
function ColorField({name,value,onChange,quick=false}:{name:string;value:Rgba;onChange:(c:Rgba)=>void;quick?:boolean}){
 const {t,language}=useTranslation();return <div className="color-picker"><div className="color-field"><label>{name}</label><input type="color" aria-label={name+(" "+t("цвет"))} value={hex(value)} onChange={e=>onChange(rgba(e.target.value,value[3]))}/><input aria-label={name+(" "+t("альфа"))} type="range" min="0" max="1" step=".05" value={value[3]} onChange={e=>onChange([...value.slice(0,3),Number(e.target.value)] as Rgba)}/><output>{Math.round(value[3]*100)}%</output></div>{quick&&<div className="color-quick" role="group" aria-label={(t("Быстрые цвета:")+" ")+name}><button type="button" className="secondary" aria-label={name+(t(": чёрный"))} onClick={()=>onChange([0,0,0,1])}><i style={{background:'#000'}}/>{t("Чёрный")}</button><button type="button" className="secondary" aria-label={name+(t(": белый"))} onClick={()=>onChange([1,1,1,1])}><i style={{background:'#fff'}}/>{t("Белый")}</button><button type="button" className="secondary" aria-label={name+(t(": прозрачный"))} onClick={()=>onChange([value[0],value[1],value[2],0])}><i className="transparent-swatch"/>{t("Прозрачный")}</button></div>}</div>}
function LabelContrastPreview({label}:{label:LabelStyle}){
 const {t,language}=useTranslation();
 const style={color:cssColor(label.color),fontSize:label.size+'px',WebkitTextStroke:2*label.halo_width+'px '+cssColor(label.halo),paintOrder:'stroke fill' as const,...(label.background?{backgroundColor:cssColor(label.background.color),padding:label.background.padding+'px'}:{})};
 return <div className="label-contrast-preview" aria-label={t("Пример контраста подписи")}><div className="label-preview-light"><span style={style}>{t("Карта")}{label.suffix}</span></div><div className="label-preview-dark"><span style={style}>{t("Карта")}{label.suffix}</span></div><small>{t("Предпросмотр цвета; шрифт рисует сервер.")}</small></div>;
}
function NumberField({name,value,min,max,step=.25,onChange}:{name:string;value:number;min:number;max:number;step?:number;onChange:(n:number)=>void}){return <label className="field">{name}<input type="number" min={min} max={max} step={step} value={value} onChange={e=>{if(e.target.value!==''&&Number.isFinite(Number(e.target.value)))onChange(clamp(Number(e.target.value),min,max));}}/></label>}
export function StyleEditor(p:Props){
 const {t,language}=useTranslation();
 const source=p.layer.style, [history,dispatchDraft]=useReducer(styleDraftReducer,p.layer.override??source,styleHistory),[template,setTemplate]=useState(''),[name,setName]=useState(''),[message,setMessage]=useState(''),[fontCatalogOpen,setFontCatalogOpen]=useState(false);
 // Parent update caused by our own Apply/Reset must not erase its feedback.
 // External style refreshes/persistence still clear stale local notices.
 const draft=history.present;
 const ownAction=useRef<{id:string;source:Style|null;override:Style|null}|null>(null);
 useEffect(()=>{const own=ownAction.current;const preserve=own?.id===p.layer.id&&own.source===p.layer.style&&own.override===p.layer.override;ownAction.current=null;dispatchDraft({kind:'reset',style:p.layer.override??p.layer.style});if(!preserve)setMessage('');setName('');setTemplate('');},[p.layer.id,p.layer.override,p.layer.style]);
 const dirty=JSON.stringify(draft)!==JSON.stringify(p.layer.override??source);
 useEffect(()=>{p.onDirty?.(dirty);return()=>p.onDirty?.(false);},[dirty,p.onDirty]);
 function commitOverride(s:Style|null,notice:string){ownAction.current=s===p.layer.override?null:{id:p.layer.id,source:p.layer.style,override:s};p.onApply(s);setMessage(notice);}
 if(!source||!draft)return <div className="inspector-section"><div className="section-title"><Palette size={17}/>{" "+t("Стиль растра")}</div><p className="muted small">{t("Для растра доступны настройки композиции.")}</p></div>;
 const edit=(change:Partial<Style>)=>{setMessage('');dispatchDraft({kind:'change',change});};
 const replaceDraft=(s:Style)=>{setMessage('');dispatchDraft({kind:'replace',style:s});};
 const label=draft.label;
 const invalidLabelFields=!!label&&p.labelSupport&&!validLabelFields(label);
 const fonts=availableFonts(p.labelFonts),chosenFont=label?normalizeFont(label):DEFAULT_FONT;
 const chosenKey=chosenFont?fontKey(chosenFont):'';
 const unsupportedFont=!!label&&(!chosenFont||(p.labelFonts!==undefined?!fonts.some(f=>fontKey(f)===chosenKey):chosenKey!==fontKey(DEFAULT_FONT)));
 const editLabel=(change:Partial<LabelStyle>)=>edit({label:{...(label??labelDefault),...change}});
 const geometry=(p.layer.geometry_type||'').toLowerCase(),known=!!geometry&&!/geometry|collection|mixed|unknown/.test(geometry);
 const point=!known||geometry.includes('point'),line=!known||geometry.includes('line'),polygon=!known||geometry.includes('polygon');
 const symbolPassActive=hasSymbolPasses(draft),eligiblePass=known&&!point&&(line||polygon);
 const expressionActive=hasExpressions(draft),advancedActive=expressionActive||symbolPassActive,invalidExpression=!validExpressionStyle(draft)||!validSymbolPassStyle(draft)||symbolPassActive&&(!eligiblePass||!p.symbolPassSupport);
 function clean(s:Style){const n=normalizeStyle(s);if(!n||p.sharedEditing&&!!s.spatial_mask||invalidExpression||(!p.expressionSupport&&hasExpressions(s))||(s.spatial_mask&&n.spatial_mask?.sources.some(src=>src.layer_id===p.layer.id||!p.layers?.some(l=>l.id===src.layer_id&&!["raster","hillshade"].includes(l.kind))))||(p.pointAssetSupport&&s.point_asset&&!n.point_asset)||unsupportedFont||(s.building_aggregation&&!n.building_aggregation)||(s.point_declutter&&!n.point_declutter)||(s.generalization&&!n.generalization)||(p.labelSupport&&s.label&&!n.label)||(p.dashSupport&&s.dash&&!n.dash)||(p.casingSupport&&s.casing&&!n.casing)||(p.symbolSupport&&s.symbol&&!n.symbol)||(p.hatchSupport&&s.hatch&&!n.hatch)||(p.patternSupport&&s.pattern&&!n.pattern))return null;if(!p.labelSupport)delete n.label;if(!p.dashSupport)delete n.dash;if(!p.casingSupport)delete n.casing;if(!p.symbolSupport)delete n.symbol;if(!p.hatchSupport)delete n.hatch;if(!p.patternSupport)delete n.pattern;if(!p.pointAssetSupport)delete n.point_asset;if(!p.civilSymbolSupport&&s.civil_symbols!==p.layer.style?.civil_symbols)return null;return n;}
 function apply(){const s=clean(draft!);if(!s){setMessage(unsupportedFont?'Выбранный шрифт недоступен на сервере. Выберите доступное начертание.':'Проверьте значения стиля');return;}commitOverride(s,'Стиль применён к карте. Сохраните проект для экспорта.');}
 function saveTemplate(){const t=clean(draft!);if(!t||!name.trim()){setMessage('Введите имя шаблона и проверьте стиль');return;}const ok=p.onSaveTemplate({name:name.trim().slice(0,80),style:t});setMessage(ok?'Локальный шаблон сохранён':'Не удалось сохранить в браузере');if(ok)setName('');}
 return <div className="style-editor" onKeyDown={e=>{if(e.target instanceof HTMLElement&&['INPUT','TEXTAREA','SELECT'].includes(e.target.tagName)||!(e.ctrlKey||e.metaKey)||e.altKey)return;if(e.key.toLowerCase()==='z'||e.key.toLowerCase()==='y'){e.preventDefault();setMessage('');dispatchDraft({kind:e.shiftKey||e.key.toLowerCase()==='y'?'redo':'undo'});}}}>
  <div className="section-title style-history-toolbar"><Palette size={17}/>{" "+t("Оформление геометрии")+" "}{dirty&&<span className="tag pending">{t("Черновик")}</span>}<div className="style-history-buttons"><button type="button" className="icon-btn" disabled={!history.past.length} aria-label={t("Отменить правку стиля")} title={t("Отменить правку стиля")} onClick={()=>{setMessage('');dispatchDraft({kind:'undo'});}}><Undo2 size={15}/></button><button type="button" className="icon-btn" disabled={!history.future.length} aria-label={t("Повторить правку стиля")} title={t("Повторить правку стиля")} onClick={()=>{setMessage('');dispatchDraft({kind:'redo'});}}><Redo2 size={15}/></button></div></div>
  <FeatureFilterOptions style={draft} layer={p.layer} prefix={p.patternPrefix} onChange={edit}/>
  {!symbolPassActive&&!!p.palettes?.length&&<PaletteSwatches palettes={p.palettes} style={draft} onChange={edit} point={point} line={line} polygon={polygon}/>}
  {!symbolPassActive&&(p.expressionSupport||expressionActive)&&<StyleExpressionOptions style={draft} layer={p.layer} prefix={p.patternPrefix} point={point} line={line} polygon={polygon} onChange={edit}/>}
  {(symbolPassActive||p.symbolPassSupport&&eligiblePass)&&<SymbolPassOptions style={draft} layer={p.layer} prefix={p.patternPrefix} polygon={polygon} eligible={eligiblePass&&!!p.symbolPassSupport} palettes={p.palettes} onChange={edit}/>}
  {!known&&<p className="muted small">{t("Смешанный или неизвестный тип геометрии.")}</p>}
  {!symbolPassActive&&polygon&&<div className="style-block"><div className="block-heading"><Square size={15}/>{" "+t("Полигоны")}</div><ColorField name={t("Заливка")} quick value={draft.fill} onChange={fill=>edit({fill})}/>{!expressionActive&&p.hatchSupport&&<HatchOptions style={draft} onChange={edit}/>} {!expressionActive&&p.patternSupport&&!draft.feature_fill&&!draft.spatial_mask&&<PatternOptions style={draft} onChange={edit} prefix={p.patternPrefix}/>}</div>}
  {!advancedActive&&polygon&&p.featureFillSupport&&<FeatureFillOptions style={draft} source={p.layer} prefix={p.patternPrefix} onChange={edit}/>}
  {!symbolPassActive&&(line||polygon)&&<div className="style-block"><div className="block-heading"><MoveHorizontal size={15}/> {line?(t("Линии и границы")):(t("Границы"))}</div><ColorField name={t("Контур")} value={draft.stroke} onChange={stroke=>edit({stroke})}/><NumberField name={t("Толщина, px")} value={draft.width} min={0} max={64} onChange={width=>edit({width})}/>
   {p.dashSupport?<><label className="checkbox-row"><input type="checkbox" checked={!!draft.dash} onChange={e=>edit({dash:e.target.checked?[6,4]:null})}/>{t("Штриховая линия")}</label>{draft.dash&&<div className="field-grid"><NumberField name={t("Штрих, px")} value={draft.dash[0]} min={.5} max={256} onChange={n=>edit({dash:[n,draft.dash![1]]})}/><NumberField name={t("Пробел, px")} value={draft.dash[1]} min={.5} max={256} onChange={n=>edit({dash:[draft.dash![0],n]})}/></div>}</>:<span className="small muted">{t("Штриховые линии недоступны.")}</span>}
   {!expressionActive&&p.casingSupport&&<CasingOptions style={draft} onChange={edit}/>}{!expressionActive&&line&&<label className="checkbox-row"><input type="checkbox" checked={!!draft.road_attributes} onChange={e=>edit({road_attributes:e.target.checked})}/>{t("Стиль по дорожным атрибутам")}</label>}
   {!expressionActive&&p.lineOptionsSupport&&<LineAppearanceOptions style={draft} zoom={p.zoom} onChange={edit}/>}
  </div>}
  {point&&<div className="style-block"><div className="block-heading"><MapPin size={15}/>{" "+t("Точки")}</div>{!expressionActive&&p.civilSymbolSupport&&<label className="checkbox-row"><input type="checkbox" checked={!!draft.civil_symbols} onChange={e=>edit({civil_symbols:e.target.checked,point_asset:null})}/>{t("Автоматический символ по классу")}</label>}{draft.civil_symbols?<><label className="checkbox-row"><input type="checkbox" checked={!!draft.civil_symbols_monochrome} onChange={e=>edit({civil_symbols_monochrome:e.target.checked})}/>{t("Монохромные символы")}</label><label className="checkbox-row"><input type="checkbox" checked={!!draft.civil_symbols_fallback} onChange={e=>edit({civil_symbols_fallback:e.target.checked})}/>{t("Резервный знак по классу объекта")}</label><p className="small muted">{t("Авторазмер и масштаб знаков.")}</p></>:<>{!draft.point_asset&&<><ColorField name={t("Маркер")} value={draft.point} onChange={point=>edit({point})}/><NumberField name={t("Радиус, px")} value={draft.radius} min={0} max={64} onChange={radius=>edit({radius})}/></>}{!draft.point_asset&&p.symbolSupport&&<SymbolOptions style={draft} onChange={edit}/>} {!expressionActive&&p.pointAssetSupport&&<PointAssetOptions style={draft} onChange={edit} prefix={p.patternPrefix}/>}</>}</div>}
  {!p.sharedEditing&&!advancedActive&&(line||polygon)&&p.spatialMaskSupport&&<SpatialMaskOptions style={draft} target={p.layer.id} layers={p.layers??[]} prefix={p.patternPrefix} line={line} polygon={polygon} onChange={edit}/>}
  {point&&p.pointOutlineSupport&&<div className="style-block"><div className="block-heading">{t("Обводка значков")}</div><label className="checkbox-row"><input type="checkbox" checked={!!draft.point_outline} onChange={e=>edit({point_outline:e.target.checked?{color:[1,.98,.93,.95],width:1.25}:null})}/>{t("Контур вокруг знака")}</label>{draft.point_outline&&<><ColorField name={t("Цвет обводки")} value={draft.point_outline.color} onChange={color=>edit({point_outline:{...draft.point_outline!,color}})}/><NumberField name={t("Ширина обводки, px")} value={draft.point_outline.width} min={0} max={4} step={.25} onChange={width=>edit({point_outline:{...draft.point_outline!,width}})}/><p className="small muted">{t("Серверная обводка символа с учётом коллизий.")}</p></>}</div>}

  <details className="inspector-section"><summary><SlidersHorizontal size={15}/>{" "+t("Упрощение и масштаб")}</summary><label className="checkbox-row"><input type="checkbox" checked={draft.generalize} onChange={e=>edit({generalize:e.target.checked})}/>{t("Упрощение на малых масштабах")}</label><FeatureZoomOptions style={draft} source={p.layer} prefix={p.patternPrefix} onChange={edit}/><GeneralizationOptions style={draft} onChange={edit} expressionActive={advancedActive} point={point} line={line} polygon={polygon}/><PointDeclutterOptions style={draft} onChange={edit} point={point}/>{!advancedActive&&polygon&&<BuildingAggregationOptions style={draft} onChange={edit} zoom={p.zoom} layer={p.layer}/>}</details>
  <details className="inspector-section"><summary><Type size={16}/>{" "+t("Подписи объектов")+" "}{label&&<span className="tag">{t("Включены")}</span>}</summary>
   {!p.labelSupport?<p className="muted small">{t("Сервер не подтвердил поддержку надписей.")}</p>:<>
    <label className="checkbox-row"><input type="checkbox" checked={!!label} onChange={e=>edit({label:e.target.checked?structuredClone(labelDefault):null})}/>{t("Показывать подписи")}</label>
    {label&&<><MaskAttributeField source={p.layer} prefix={p.patternPrefix} value={label.field} label={t("Поле подписи")} manualLabel={t("Поле подписи вручную")} maxLength={129} onChange={field=>editLabel({field})}/>
    <label className="checkbox-row"><input type="checkbox" checked={!!label.field_format} onChange={e=>editLabel({field_format:e.target.checked?'string':undefined,json_path:undefined})}/>{t("Преобразовать поле подписи")}</label>
    {label.field_format&&<FieldFormatEditor format={label.field_format} path={label.json_path} onChange={(field_format,json_path)=>editLabel({field_format,json_path})}/>}
    {fonts.length>0?<label className="field">{t("Шрифт и начертание")}<select value={chosenKey} onChange={e=>{const f=fonts.find(x=>fontKey(x)===e.target.value);if(f)editLabel(f);}}>{unsupportedFont&&<option value={chosenKey} disabled>{t("Недоступное начертание")}</option>}{fonts.map(f=><option key={fontKey(f)} value={fontKey(f)}>{fontDisplayName(f).split(" · ").map((part,i)=>i?t(part):part).join(" · ")}</option>)}</select></label>:<p className="small muted">{p.labelFonts===undefined?(t("Сервер не предоставил каталог; доступен прежний DejaVu Sans.")):(t("Нет доступных шрифтов с кириллицей на сервере."))}</p>}
    {fonts.length>0&&<><button type="button" className="secondary wide" onClick={()=>setFontCatalogOpen(true)}><Type size={15}/>{" "+t("Библиотека шрифтов ·")+" "}{fonts.length}</button>{fontCatalogOpen&&<FontCatalogDialog faces={fonts} selected={chosenKey} close={()=>setFontCatalogOpen(false)} onSelect={face=>{editLabel(face);setFontCatalogOpen(false);}}/>}</>}
    {unsupportedFont&&<p className="warning-text small">{t("Выбранный шрифт недоступен; стиль не будет отправлен с подменой.")}</p>}
    <div className="field-grid"><NumberField name={t("Размер, px")} value={label.size} min={8} max={32} step={1} onChange={size=>editLabel({size})}/><NumberField name={t("Ореол, px")} value={label.halo_width} min={0} max={3} onChange={halo_width=>editLabel({halo_width})}/></div>
    <ColorField name={t("Текст")} quick value={label.color} onChange={color=>editLabel({color})}/><ColorField name={t("Ореол")} quick value={label.halo} onChange={halo=>editLabel({halo})}/><LabelContrastPreview label={label}/>
    <label className="field">{t("Размещение")}<select value={label.placement} onChange={e=>editLabel({placement:e.target.value as LabelStyle['placement']})}><option value="auto">{t("Автоматически")}</option><option value="point">{t("Точка")}</option><option value="line">{t("Вдоль линии")}</option><option value="polygon">{t("Внутри полигона")}</option></select></label>
    <label className="field">{t("Суффикс")}<input value={label.suffix} maxLength={34} onChange={e=>editLabel({suffix:e.target.value})} placeholder={" "+t("м")}/></label>
    <details className="inspector-section label-appearance-options"><summary>{t("Составная подпись и оформление")}</summary>
     {(label.extra_lines??[]).map((part,i)=>{
      const update=(patch:Partial<NonNullable<LabelStyle['extra_lines']>[number]>)=>editLabel({extra_lines:label.extra_lines!.map((v,n)=>n===i?{...v,...patch}:v)});
      return <div key={i} className="style-block"><div className="field-action"><strong>{t("Строка {n}",{n:i+2})}</strong><button type="button" className="secondary" onClick={()=>editLabel({extra_lines:label.extra_lines!.filter((_,n)=>n!==i)})}>{t("Удалить строку")}</button></div>
       <MaskAttributeField source={p.layer} prefix={p.patternPrefix} value={part.field} label={t("Поле строки")} manualLabel={t("Поле строки вручную")} maxLength={129} onChange={field=>update({field})}/>
       <label className="checkbox-row"><input type="checkbox" checked={!!part.field_format} onChange={e=>update({field_format:e.target.checked?'string':undefined,json_path:undefined})}/>{t("Преобразовать поле подписи")}</label>
       {part.field_format&&<FieldFormatEditor format={part.field_format} path={part.json_path} onChange={(field_format,json_path)=>update({field_format,json_path})}/>}
       <label className="field">{t("Суффикс")}<input value={part.suffix??''} maxLength={34} onChange={e=>update({suffix:e.target.value})}/></label>
      </div>;
     })}
     <button type="button" className="secondary wide" disabled={(label.extra_lines??[]).length>=2} onClick={()=>editLabel({extra_lines:[...(label.extra_lines??[]),{field:label.field}]})}>{t("+ Добавить строку")}</button>
     <label className="checkbox-row"><input type="checkbox" checked={!!label.background} onChange={e=>editLabel({background:e.target.checked?{color:[1,1,1,.85],padding:3}:undefined})}/>{t("Фон подписи")}</label>
     {label.background&&<><ColorField name={t("Цвет фона подписи")} value={label.background.color} onChange={color=>editLabel({background:{...label.background!,color}})}/><NumberField name={t("Поля фона, px")} value={label.background.padding} min={0} max={8} onChange={padding=>editLabel({background:{...label.background!,padding}})}/></>}
     <div className="field-grid"><NumberField name={t("Смещение X, px")} value={label.offset_px?.[0]??0} min={-32} max={32} step={1} onChange={x=>editLabel({offset_px:[x,label.offset_px?.[1]??0]})}/><NumberField name={t("Смещение Y, px")} value={label.offset_px?.[1]??0} min={-32} max={32} step={1} onChange={y=>editLabel({offset_px:[label.offset_px?.[0]??0,y]})}/></div>
     <NumberField name={t("Поворот подписи, °")} value={label.angle_deg??0} min={-180} max={180} step={1} onChange={angle_deg=>editLabel({angle_deg})}/>
     <label className="field">{t("Поле размера (8–32 px)")}<input value={label.size_field??''} maxLength={128} onChange={e=>editLabel({size_field:e.target.value||undefined})}/></label>
     <label className="field">{t("Поле поворота (−180…180°)")}<input value={label.angle_field??''} maxLength={128} onChange={e=>editLabel({angle_field:e.target.value||undefined})}/></label>
     <small className="muted">{t("Числовые поля заменяют размер и поворот; для линии поворот добавляется к её направлению.")}</small>
    </details>
    <label className="field">{t("Числовое поле приоритета (например label_priority)")}<input value={label.priority_field??''} maxLength={129} onChange={e=>editLabel({priority_field:e.target.value||undefined})}/></label>
    <label className="checkbox-row"><input type="checkbox" checked={label.repeat_distance>0} onChange={e=>editLabel({repeat_distance:e.target.checked?256:0})}/>{t("Повторять подпись вдоль длинной линии")}</label>
    {label.repeat_distance>0&&<NumberField name={t("Интервал, px")} value={label.repeat_distance} min={96} max={1024} step={16} onChange={repeat_distance=>editLabel({repeat_distance})}/>}
    <div className="field-grid"><NumberField name={t("От приближения (z)")} value={label.min_zoom} min={0} max={label.max_zoom} step={1} onChange={min_zoom=>editLabel({min_zoom:Math.round(min_zoom)})}/><NumberField name={t("До приближения (z)")} value={label.max_zoom} min={label.min_zoom} max={22} step={1} onChange={max_zoom=>editLabel({max_zoom:Math.round(max_zoom)})}/></div>
    <p className="muted small">{t("Поля: до 128 байт UTF-8. Суффикс: до 16 символов. Без управляющих символов. Подписи рисует CPU.")}</p>{invalidLabelFields&&<p className="warning-text small" role="alert">{t("Проверьте ограничения полей подписи. Исправьте значения, чтобы применить стиль.")}</p>}</>}
   </>}
  </details>

  <details className="inspector-section template-box"><summary><Save size={16}/>{" "+t("Шаблоны стиля")}</summary>
   <button className="secondary wide" disabled={symbolPassActive} onClick={()=>replaceDraft(mergeBasicStyle(draft,topoStyle(p.layer)))}>{t("Топографический (по мотивам)")}</button>
   <label className="field">{t("Сохранённые шаблоны")}<select aria-label={t("Сохранённые шаблоны")} value={template} onChange={e=>{setTemplate(e.target.value);if(e.target.value!==''&&p.templates[Number(e.target.value)])replaceDraft(structuredClone(p.templates[Number(e.target.value)].style));}}><option value="">{t("Выбрать")}</option>{p.templates.map((t,i)=><option key={i} value={i}>{t.name}</option>)}</select></label>
   <div className="field-action"><input aria-label={t("Имя шаблона")} placeholder={t("Имя стиля")} maxLength={80} value={name} onChange={e=>setName(e.target.value)}/><button className="secondary" onClick={saveTemplate} disabled={!name.trim()||invalidLabelFields||invalidExpression}>{t("Сохранить")}</button></div>
  </details>
  <div className="editor-actions"><button className="secondary" onClick={()=>{if(p.sharedEditing){dispatchDraft({kind:'reset',style:p.layer.override??source});setMessage('');}else{commitOverride(null,'Восстановлен стиль сервера');dispatchDraft({kind:'reset',style:source});}}}><RotateCcw size={15}/>{" "+t(p.sharedEditing?"Сбросить черновик":"Сбросить")}</button><button className="primary" onClick={apply} disabled={!dirty||invalidLabelFields||invalidExpression||(!p.expressionSupport&&expressionActive)}><Check size={16}/>{" "+t(p.sharedEditing?"Применить общий стиль":"Применить")}</button></div>
  {message&&<div className="notice" role="status">{t(message)}</div>}
 </div>
}

function SpatialMaskOptions({style,target,layers,prefix,line,polygon,onChange}:{style:Style;target:string;layers:Layer[];prefix?:string;line:boolean;polygon:boolean;onChange:(s:Partial<Style>)=>void}){
 const {t,language}=useTranslation();
 const options=layers.filter(l=>l.id!==target&&!['raster','hillshade'].includes(l.kind)&&(!l.geometry_type||/polygon|unknown|geometry|collection|mixed/i.test(l.geometry_type)));
 const m=style.spatial_mask;
 const newSource=(id:string):MaskSource=>({layer_id:id,operation:'include',filter:null,buffer_m:0,min_zoom:0,max_zoom:22});
 const patch=(part:Partial<SpatialMask>)=>{if(m)onChange({spatial_mask:{...m,...part}})};
 const patchSource=(index:number,part:Partial<MaskSource>)=>{if(m)patch({sources:m.sources.map((s,i)=>i===index?{...s,...part}:s)})};
 return <details className="inspector-section"><summary>{t("Цвет внутри области (маска)")+" "}{m&&<span className="tag">{t(countKey(m.sources.length,language,"{count} источник","{count} источника","{count} источников"),{count:m.sources.length})}</span>}</summary>
  <label className="checkbox-row"><input type="checkbox" checked={!!m} disabled={!!style.pattern||(!m&&!options.length)} onChange={e=>onChange({spatial_mask:e.target.checked?{sources:[newSource(options[0].id)],invert:false,...(line?{inside_stroke:[1,1,1,1]}:{inside_fill:[1,1,1,1]})}:null})}/>{t("Менять цвет внутри маски")}</label>
  {style.pattern&&<p className="small muted">{t("Сначала отключите текстурную заливку.")}</p>}
  {m&&<>
   <p className="small muted">{t("Маска меняет цвет, а не геометрию. Скрытый источник тоже действует.")}</p><details className="inspector-section"><summary>{t("Как работает маска")}</summary><p className="small muted">{t("Основной цвет действует снаружи. Белая линия создаёт светлый просвет.")}</p><p className="small muted">{t("Прозрачная линия показывает нижние слои, но не вырезает их; отдельная обводка может остаться видимой.")}</p></details>
   <label className="checkbox-row"><input type="checkbox" checked={m.invert} onChange={e=>patch({invert:e.target.checked})}/>{t("Инвертировать область")}</label>
   {(line||polygon)&&<><label className="checkbox-row"><input type="checkbox" checked={!!m.inside_stroke} onChange={e=>patch({inside_stroke:e.target.checked?[1,1,1,1]:null})}/>{t("Цвет линий внутри")}</label>{m.inside_stroke&&<ColorField name={t("Линии внутри")} quick value={m.inside_stroke} onChange={inside_stroke=>patch({inside_stroke})}/>}</>}
   {polygon&&<><label className="checkbox-row"><input type="checkbox" checked={!!m.inside_fill} onChange={e=>patch({inside_fill:e.target.checked?[1,1,1,1]:null})}/>{t("Цвет заливки внутри")}</label>{m.inside_fill&&<ColorField name={t("Заливка внутри")} quick value={m.inside_fill} onChange={inside_fill=>patch({inside_fill})}/>}</>}
   {m.sources.map((s,i)=><div className="style-block" key={i}>
    <div className="field-action"><strong>{t("Источник маски")}</strong><button className="secondary" disabled={m.sources.length===1} onClick={()=>patch({sources:m.sources.filter((_,k)=>k!==i)})}>{t("Удалить")}</button></div>
    <label className="field">{t("Полигональный слой")}<select value={s.layer_id} onChange={e=>patchSource(i,{layer_id:e.target.value})}>{!options.some(l=>l.id===s.layer_id)&&<option value={s.layer_id}>{s.layer_id}</option>}{options.map(l=><option key={l.id} value={l.id}>{l.title} ({l.id})</option>)}</select></label>
    <label className="field">{t("Операция")}<select value={s.operation} onChange={e=>patchSource(i,{operation:e.target.value as MaskSource['operation']})}><option value="include">{t("Включить область")}</option><option value="exclude">{t("Вычесть область")}</option></select></label>
    <NumberField name={t("Буфер вокруг полигона, м")} value={s.buffer_m} min={0} max={100} step={1} onChange={buffer_m=>patchSource(i,{buffer_m})}/>
    <div className="field-grid"><NumberField name={t("От z")} value={s.min_zoom} min={0} max={s.max_zoom} step={1} onChange={n=>patchSource(i,{min_zoom:Math.round(n)})}/><NumberField name={t("До z")} value={s.max_zoom} min={s.min_zoom} max={22} step={1} onChange={n=>patchSource(i,{max_zoom:Math.round(n)})}/></div>
    <label className="checkbox-row"><input type="checkbox" checked={!!s.filter} onChange={e=>patchSource(i,{filter:e.target.checked?{field:'',op:'in',values:['']}:null})}/>{t("Условие по атрибуту")}</label>
    {s.filter&&<><MaskAttributeField key={s.layer_id} source={options.find(l=>l.id===s.layer_id)} prefix={prefix} value={s.filter.field} onChange={field=>patchSource(i,{filter:{...s.filter!,field}})}/>
     <label className="field">{t("Сравнение")}<select value={s.filter.op} onChange={e=>patchSource(i,{filter:{...s.filter!,op:e.target.value as 'in'|'not_in'}})}><option value="in">{t("В списке")}</option><option value="not_in">{t("Не в списке")}</option></select></label>
     <div className="field"><strong>{t("Значения поля")}</strong>{s.filter.values.map((value,j)=><div className="field-action" key={j}><input aria-label={t("Значение маски {index}",{index:j+1})} value={value} maxLength={128} placeholder={t("Точное значение атрибута")} onChange={e=>patchSource(i,{filter:{...s.filter!,values:s.filter!.values.map((v,k)=>j===k?e.target.value:v)}})}/><button type="button" className="secondary" aria-label={t("Удалить значение {index}",{index:j+1})} disabled={s.filter!.values.length===1} onClick={()=>patchSource(i,{filter:{...s.filter!,values:s.filter!.values.filter((_,k)=>j!==k)}})}>×</button></div>)}<button type="button" className="secondary wide" disabled={s.filter.values.length>=64} onClick={()=>patchSource(i,{filter:{...s.filter!,values:[...s.filter!.values,'']}})}>{t("Добавить значение")}</button>{(!s.filter.field.trim()||s.filter.values.some(v=>!v.trim()))&&<p className="small warning-text">{t("Заполните поле и все значения условия.")}</p>}</div></>}
   </div>)}
   <button className="secondary wide" disabled={m.sources.length>=4||!options.length} onClick={()=>patch({sources:[...m.sources,newSource(options[0].id)]})}>{t("Добавить слой маски")}</button>
   <details className="inspector-section"><summary>{t("Ограничения")}</summary><p className="small muted">{t("До 4 источников. Условия по значениям, без SQL; отсутствующие свойства пропускаются.")}</p><p className="small muted">{t("Буфер до 128 px на высоких зумах. Альфа умножается на исходную прозрачность.")}</p></details>
  </>}
 </details>;
}

function FeatureZoomOptions({style,source,prefix,onChange}:{style:Style;source:Layer;prefix?:string;onChange:(s:Partial<Style>)=>void}){
 const {t,language}=useTranslation();
 const r=style.feature_zoom;
 const [key,setKey]=useState('');
 const patch=(part:Partial<NonNullable<Style['feature_zoom']>>)=>{if(r)onChange({feature_zoom:{...r,...part}});};
 return <details className="inspector-section"><summary>{t("Видимость по классу объектов")+" "}{r&&<span className="tag">{t(countKey(Object.keys(r.categories).length,language,"{count} правило","{count} правила","{count} правил"),{count:Object.keys(r.categories).length})}</span>}</summary>
 <label className="checkbox-row"><input type="checkbox" checked={!!r} onChange={e=>onChange({feature_zoom:e.target.checked?{field:'',default_range:[1,22],categories:{}}:null})}/>{t("Масштабные правила объектов")}</label>
 {r&&<><MaskAttributeField source={source} prefix={prefix} value={r.field} label={t("Поле видимости")} manualLabel={t("Поле видимости вручную")} onChange={field=>patch({field})}/><p className="small muted">{t("Диапазон z для каждого значения; остальные — по умолчанию. Видимость слоя не расширяется.")}</p>
 <div className="field-grid"><NumberField name={t("Минимум по умолчанию")} value={r.default_range[0]} min={0} max={r.default_range[1]} onChange={n=>patch({default_range:[Math.round(n),r.default_range[1]]})}/><NumberField name={t("Максимум")} value={r.default_range[1]} min={r.default_range[0]} max={22} onChange={n=>patch({default_range:[r.default_range[0],Math.round(n)]})}/></div>
 {Object.entries(r.categories).map(([cat,range])=><div key={cat} className="field"><label>{cat} <button type="button" onClick={()=>{const {[cat]:_removed,...categories}=r.categories;patch({categories});}}>{t("Удалить")}</button></label><div className="field-grid"><NumberField name={t("От z")} value={range[0]} min={0} max={range[1]} onChange={n=>patch({categories:{...r.categories,[cat]:[Math.round(n),range[1]]}})}/><NumberField name={t("До z")} value={range[1]} min={range[0]} max={22} onChange={n=>patch({categories:{...r.categories,[cat]:[range[0],Math.round(n)]}})}/></div></div>)}
 <label className="field">{t("Новая категория")}<input value={key} maxLength={128} onChange={e=>setKey(e.target.value)}/></label><button type="button" disabled={!key.trim()||key in r.categories||Object.keys(r.categories).length>=64} onClick={()=>{patch({categories:{...r.categories,[key.trim()]:[...r.default_range]}});setKey('');}}>{t("Добавить правило")}</button></>}
 </details>;
}

function FeatureFillOptions({style,source,prefix,onChange}:{style:Style;source:Layer;prefix?:string;onChange:(s:Partial<Style>)=>void}){
 const {t,language}=useTranslation();
 const rules=style.feature_fill,[key,setKey]=useState('');
 const patch=(part:Partial<NonNullable<Style['feature_fill']>>)=>{if(rules)onChange({feature_fill:{...rules,...part}});};
 return <details className="inspector-section"><summary>{t("Цвета по значениям поля")+" "}{rules&&<span className="tag">{t(countKey(Object.keys(rules.categories).length,language,"{count} цвет","{count} цвета","{count} цветов"),{count:Object.keys(rules.categories).length})}</span>}</summary>
 <label className="checkbox-row"><input type="checkbox" checked={!!rules} disabled={!!style.pattern} onChange={e=>onChange({feature_fill:e.target.checked?{field:'',categories:{}}:null})}/>{t("Разные цвета по классу")}</label>{style.pattern&&<p className="small muted">{t("Сначала отключите текстуру полигона.")}</p>}
 {rules&&<><MaskAttributeField source={source} prefix={prefix} value={rules.field} label={t("Поле цвета")} manualLabel={t("Поле цвета вручную")} onChange={field=>patch({field})}/>
 {Object.entries(rules.categories).map(([cat,color])=><div key={cat} className="field"><div className="field-action"><span>{cat}</span><button type="button" className="secondary" onClick={()=>{const {[cat]:_removed,...categories}=rules.categories;patch({categories});}}>{t("Удалить")}</button></div><ColorField name={cat} quick value={color} onChange={c=>patch({categories:{...rules.categories,[cat]:c}})}/></div>)}
 <label className="field">{t("Значение поля")}<input value={key} maxLength={128} onChange={e=>setKey(e.target.value)}/></label><button type="button" className="secondary" disabled={!key.trim()||key.trim() in rules.categories||Object.keys(rules.categories).length>=64} onClick={()=>{patch({categories:{...rules.categories,[key.trim()]:[...style.fill]}});setKey('');}}>{t("Добавить цвет")}</button><p className="small muted">{t("Другие значения используют основную заливку. При общем контуре можно разделить до 8 классов.")}</p></>}
 </details>;
}
