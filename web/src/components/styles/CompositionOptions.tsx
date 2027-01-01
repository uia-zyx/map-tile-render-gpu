import {StudioPopover} from "../layout/StudioGlassControls";
import {useTranslation} from '../../i18n';
import {Layers3} from 'lucide-react';
import type {BlendMode} from '../../domain/types';
import {blendChoices,normalizeBlendMode} from '../../domain/style/blendDomain';
type Props={value?:BlendMode;opacity:number;disabled?:boolean;compact?:boolean;onChange:(patch:{blend_mode?:BlendMode;opacity?:number})=>void};
export function CompositionOptions(p:Props){
 const {t,language}=useTranslation();
 const value=normalizeBlendMode(p.value),choice=blendChoices.find(c=>c.value===value)!;
 const controls=<>
  <label className="field">{t("Режим смешивания")}<select data-tool-help="blend" aria-label={t("Режим смешивания")} value={value} disabled={p.disabled} onChange={e=>p.onChange({blend_mode:normalizeBlendMode(e.target.value)})}>{blendChoices.map(c=><option key={c.value} value={c.value}>{t(c.title)}</option>)}</select></label>
  <label className="field">{t("Непрозрачность слоя: {opacity}%",{opacity:Math.round(p.opacity*100)})}<input data-tool-help="layer-opacity" aria-label={t("Непрозрачность композиции")} type="range" min={0} max={1} step={.01} value={p.opacity} disabled={p.disabled} onChange={e=>p.onChange({opacity:e.target.valueAsNumber})}/></label>
  <StudioPopover help="blend-preview" label={t("Предпросмотр смешивания")}><div className="composition-sample" aria-hidden="true"><div className="composition-sample-source" style={{mixBlendMode:value,opacity:p.opacity}}/></div><p className="small muted">{t(choice.description)}</p><small className="muted">{t("Действует в едином PNG.")}</small></StudioPopover>
 </>;
 return p.compact?<details className="inspector-section composition-options compact-inspector-section" aria-label={t("Композиция слоя")}><summary data-tool-help="blend"><Layers3 size={16}/><span>{t("Композиция")}</span><small>{t(choice.title)} · {Math.round(p.opacity*100)}%</small></summary>{controls}</details>:<section className="inspector-section composition-options" aria-label={t("Композиция слоя")}><div className="section-title"><Layers3 size={16}/> {t("Композиция")}</div>{controls}</section>;
}

