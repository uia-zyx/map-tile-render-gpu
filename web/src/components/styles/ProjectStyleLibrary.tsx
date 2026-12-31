import {StudioButton} from "../layout/StudioGlassControls";
import {useEffect,useRef,useState} from 'react';
import {Link2,Unlink,Palette,Plus,Trash2,X} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {hex,rgba} from '../../domain';
import {createSharedStyle,renameSharedStyle,linkLayerStyle,deleteSharedStyle,linkedLayerIds,sharedStyle,saveProjectPalette,deleteProjectPalette,validResourceTitle,STYLE_LIBRARY_LIMIT,PALETTE_LIMIT,PALETTE_COLOR_LIMIT,applyPaletteSwatch,type PaletteProperty} from '../../domain/style/linkedStyleDomain';
import type {ProjectDraft,ProjectPalette,Layer,Style,Rgba} from '../../domain/types';

const colorCss=(c:Rgba)=>'rgba('+c.slice(0,3).map(v=>Math.round(v*255)).join(',')+','+c[3]+')';
const newId=(prefix:string)=>prefix+'-'+Array.from(crypto.getRandomValues(new Uint8Array(12)),b=>b.toString(16).padStart(2,'0')).join('');
export function SharedStyleControl({draft,layer,editing,onManage,onEdit,onDisconnect,disabled}:{draft:ProjectDraft;layer:Layer;editing:boolean;onManage:()=>void;onEdit:()=>void;onDisconnect:()=>void;disabled:boolean}){
 const {t}=useTranslation(),def=sharedStyle(draft,layer.id);
 return <details className="inspector-section linked-style-control compact-inspector-section" aria-label={t("Связанный стиль")}><summary><Link2 size={16}/><span>{t("Связанный стиль")}</span><small title={def?.title}>{def?.title??t("Независимый стиль")}</small></summary>
 {def?<><div className="linked-style-current"><strong>{def.title}</strong><span className="tag">{t("Связано слоёв: {count}",{count:linkedLayerIds(draft,def.id).length})}</span></div>
 {editing?<p className="notice warning">{t("Вы редактируете общий стиль. Применение изменит все связанные слои.")}</p>:<StudioButton className="secondary wide" disabled={disabled} onClick={onEdit}>{t("Редактировать общий стиль")}</StudioButton>}
 <StudioButton type="button" className="text-button" disabled={disabled} onClick={onDisconnect}><Unlink size={14}/> {t("Отвязать с сохранением копии")}</StudioButton></>:null}
 <StudioButton type="button" className="secondary wide" disabled={disabled} onClick={onManage}><Palette size={15}/> {t("Стили и палитры проекта")}</StudioButton>
 </details>;
}
type Props={draft:ProjectDraft;layer?:Layer;stylesEnabled:boolean;palettesEnabled:boolean;onChange:(draft:ProjectDraft)=>void;onClose:()=>void};
export function ProjectStyleLibrary({draft,layer,stylesEnabled,palettesEnabled,onChange,onClose}:Props){
 const {t}=useTranslation(),dialog=useRef<HTMLDialogElement>(null),[tab,setTab]=useState<'styles'|'palettes'>(stylesEnabled?'styles':'palettes'),[selected,setSelected]=useState(draft.style_library?.[0]?.id??''),[newTitle,setNewTitle]=useState(''),[rename,setRename]=useState(''),[error,setError]=useState(''),[palette,setPalette]=useState<ProjectPalette|null>(null);
 const styles=draft.style_library??[],palettes=draft.palettes??[],def=styles.find(s=>s.id===selected),layerPaint=layer?.override??layer?.style,currentLink=layer?sharedStyle(draft,layer.id):undefined;
 const vector=!!layer&&!!layerPaint&&!['raster','hillshade'].includes(layer.kind);
 useEffect(()=>{const d=dialog.current;if(d&&!d.open)d.showModal();return()=>{if(d?.open)d.close();};},[]);
 useEffect(()=>{setRename(def?.title??'');},[def?.id,def?.title]);
 function action(change:()=>ProjectDraft){setError('');try{onChange(change());return true;}catch(e){setError(e instanceof Error?e.message:'Проверьте значения стиля');return false;}}
 function create(){if(!layerPaint||!vector)return;const id=newId('style');if(action(()=>createSharedStyle(draft,id,newTitle,layerPaint))){setSelected(id);setNewTitle('');}}
 function freshPalette(){setError('');setPalette({id:newId('palette'),title:'',colors:[[.17,.47,.77,1]]});}
 return <dialog ref={dialog} className="project-structure-modal style-library-modal" aria-label={t("Стили и палитры проекта")} onCancel={e=>{e.preventDefault();onClose();}}>
 <header className="structure-header"><h2>{t("Стили и палитры проекта")}</h2><StudioButton className="icon-btn" aria-label={t("Закрыть библиотеку стилей")} onClick={onClose}><X size={18}/></StudioButton></header>
 <div className="structure-content">
 <nav className="style-library-tabs" aria-label={t("Библиотека стилей")}>{stylesEnabled&&<button className={tab==='styles'?'primary':'secondary'} onClick={()=>{setTab('styles');setError('');}}>{t("Общие стили")}</button>}{palettesEnabled&&<button className={tab==='palettes'?'primary':'secondary'} onClick={()=>{setTab('palettes');setError('');}}>{t("Палитры проекта")}</button>}</nav>
 {tab==='styles'&&<>
  <div className="style-library-block"><strong>{t("Создать общий стиль из выбранного слоя")}</strong>
   <span className="small muted">{vector?layer!.title:t("Выберите векторный слой на карте.")}</span>
   {vector&&layerPaint?.spatial_mask&&<p className="small warning-text">{t("Общий стиль не поддерживает пространственную маску. Сначала отвяжите слой.")}</p>}
   <label className="field">{t("Название общего стиля")}<input aria-label={t("Название общего стиля")} value={newTitle} maxLength={256} onChange={e=>setNewTitle(e.target.value)}/></label>
   <StudioButton className="secondary" disabled={!vector||!!layerPaint?.spatial_mask||!validResourceTitle(newTitle)||styles.length>=STYLE_LIBRARY_LIMIT} onClick={create}><Plus size={15}/> {t("Создать общий стиль")}</StudioButton>
  </div>
  <label className="field">{t("Общий стиль проекта")}<select aria-label={t("Общий стиль проекта")} value={def?.id??''} onChange={e=>setSelected(e.target.value)}><option value="">{t("Выбрать")}</option>{styles.map(s=><option key={s.id} value={s.id}>{s.title}</option>)}</select></label>
  {def&&<section className="style-library-block">
   <div className="linked-style-current"><strong>{def.title}</strong><span className="tag">{t("Связано слоёв: {count}",{count:linkedLayerIds(draft,def.id).length})}</span></div>
   <div className="library-swatches" aria-label={t("Образец оформления")}>{def.style.symbol_passes?.length?def.style.symbol_passes.map((r,i)=><i key={i} title={r.title} style={{background:colorCss(r.fill[3]>0?r.fill:r.stroke)}}/>):(['fill','stroke','point'] as const).map(p=><i key={p} title={p} style={{background:colorCss(def.style[p])}}/>)}</div>
   <label className="field">{t("Новое название")}<input value={rename} aria-label={t("Новое название")} onChange={e=>setRename(e.target.value)}/></label>
   <StudioButton className="secondary" disabled={!validResourceTitle(rename)||rename.trim()===def.title} onClick={()=>action(()=>renameSharedStyle(draft,def.id,rename))}>{t("Сохранить название")}</StudioButton>
   <StudioButton className="primary" disabled={!vector||currentLink?.id===def.id||!!def.style.symbol_passes&&!/^(multi)?(linestring|polygon)$/i.test(layer?.geometry_type??'')} onClick={()=>{if(layer&&window.confirm(t("Связать слой «{layer}» со стилем «{style}»? Его текущее оформление будет заменено.",{layer:layer.title,style:def.title})))action(()=>linkLayerStyle(draft,layer.id,def.id));}}><Link2 size={15}/> {currentLink?.id===def.id?t("Слой уже связан"):t("Связать выбранный слой")}</StudioButton>
   <StudioButton className="secondary" disabled={linkedLayerIds(draft,def.id).length>0} onClick={()=>{if(action(()=>deleteSharedStyle(draft,def.id)))setSelected('');}}><Trash2 size={15}/> {t("Удалить общий стиль")}</StudioButton>
   {linkedLayerIds(draft,def.id).length>0&&<small className="muted">{t("Сначала отвяжите все слои от этого стиля.")}</small>}
  </section>}
 </>}
 {tab==='palettes'&&<>
  <div className="field-action"><label className="field">{t("Палитры проекта")}<select aria-label={t("Выбрать палитру проекта")} value={palettes.some(p=>p.id===palette?.id)?palette!.id:''} onChange={e=>{const p=palettes.find(p=>p.id===e.target.value);setPalette(p?structuredClone(p):null);setError('');}}><option value="">{t("Выбрать")}</option>{palettes.map(p=><option value={p.id} key={p.id}>{p.title}</option>)}</select></label><StudioButton className="secondary" onClick={freshPalette} disabled={palettes.length>=PALETTE_LIMIT}><Plus size={15}/> {t("Новая палитра")}</StudioButton></div>
  {palette&&<section className="style-library-block"><label className="field">{t("Название палитры")}<input aria-label={t("Название палитры")} value={palette.title} onChange={e=>setPalette({...palette,title:e.target.value})}/></label>
   {palette.colors.map((c,i)=><div className="palette-edit-row" key={i}><label className="field">{t("Цвет {index}",{index:i+1})}<input type="color" aria-label={t("Цвет {index}",{index:i+1})} value={hex(c)} onChange={e=>setPalette({...palette,colors:palette.colors.map((v,j)=>j===i?rgba(e.target.value,v[3]):v)})}/></label><label className="field">{t("Альфа результата")}<input type="range" min="0" max="1" step=".05" aria-label={t("Альфа цвета {index}",{index:i+1})} value={c[3]} onChange={e=>setPalette({...palette,colors:palette.colors.map((v,j)=>j===i?[v[0],v[1],v[2],Number(e.target.value)]:v)})}/><output>{Math.round(c[3]*100)}%</output></label><StudioButton className="secondary" aria-label={t("Удалить цвет {index}",{index:i+1})} disabled={palette.colors.length<=1} onClick={()=>setPalette({...palette,colors:palette.colors.filter((_,j)=>j!==i)})}><Trash2 size={14}/></StudioButton></div>)}
   <StudioButton className="secondary" disabled={palette.colors.length>=PALETTE_COLOR_LIMIT} onClick={()=>setPalette({...palette,colors:[...palette.colors,[1,1,1,1]]})}><Plus size={15}/> {t("Добавить цвет")}</StudioButton>
   <StudioButton className="primary" disabled={!validResourceTitle(palette.title)} onClick={()=>action(()=>saveProjectPalette(draft,palette))}>{t("Сохранить палитру проекта")}</StudioButton>
   {palettes.some(p=>p.id===palette.id)&&<StudioButton className="text-button" onClick={()=>{if(action(()=>deleteProjectPalette(draft,palette.id)))setPalette(null);}}><Trash2 size={14}/> {t("Удалить палитру")}</StudioButton>}
  </section>}
 </>}
 {error&&<p role="alert" className="warning-text">{t(error)}</p>}
 <p className="small muted">{t("Изменения библиотеки сохраняются вместе с проектом. Палитры не перекрашивают слои автоматически.")}</p>
 </div>
 <footer className="structure-footer"><StudioButton className="primary" onClick={onClose}>{t("Закрыть")}</StudioButton></footer>
 </dialog>;
}
export function PaletteSwatches({palettes,style,onChange,point,line,polygon}:{palettes:ProjectPalette[];style:Style;onChange:(change:Partial<Style>)=>void;point:boolean;line:boolean;polygon:boolean}){
 const {t}=useTranslation(),[id,setId]=useState(palettes[0]?.id??''),[prop,setProp]=useState<PaletteProperty>('fill');
 const list:PaletteProperty[]=(['fill','stroke','point'] as const).filter(p=>(p==='fill'&&polygon||p==='stroke'&&(line||polygon)||p==='point'&&point)&&!style.expressions?.[p]);
 const property=list.includes(prop)?prop:list[0],palette=palettes.find(p=>p.id===id)??palettes[0];
 if(!palette||!property)return null;
 return <details className="inspector-section"><summary><Palette size={16}/> {t("Цвета из палитры проекта")}</summary><label className="field">{t("Палитры проекта")}<select aria-label={t("Палитра оформления")} value={palette.id} onChange={e=>setId(e.target.value)}>{palettes.map(p=><option key={p.id} value={p.id}>{p.title}</option>)}</select></label><label className="field">{t("Цвет свойства")}<select aria-label={t("Цвет свойства")} value={property} onChange={e=>setProp(e.target.value as PaletteProperty)}>{list.map(p=><option value={p} key={p}>{t({fill:'Заливка',stroke:'Контур',point:'Маркер'}[p])}</option>)}</select></label><div className="library-swatches">{palette.colors.map((c,i)=><button type="button" className="secondary palette-swatch" key={i} style={{background:colorCss(c)}} aria-label={t("Применить цвет {index}",{index:i+1})} title={hex(c)+' · '+Math.round(c[3]*100)+'%'} onClick={()=>onChange(applyPaletteSwatch(style,property,c))}/>)}</div></details>;
}
