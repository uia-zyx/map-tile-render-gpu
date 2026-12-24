import {Layers3} from 'lucide-react';
import type {BlendMode} from '../types';
import {blendChoices,normalizeBlendMode} from '../blendDomain';
type Props={value?:BlendMode;opacity:number;disabled?:boolean;onChange:(patch:{blend_mode?:BlendMode;opacity?:number})=>void};
export function CompositionOptions(p:Props){
 const value=normalizeBlendMode(p.value),choice=blendChoices.find(c=>c.value===value)!;
 return <section className="inspector-section composition-options" aria-label="Композиция слоя">
  <div className="section-title"><Layers3 size={16}/> Композиция</div>
  <label className="field">Режим смешивания<select aria-label="Режим смешивания" value={value} disabled={p.disabled} onChange={e=>p.onChange({blend_mode:normalizeBlendMode(e.target.value)})}>{blendChoices.map(c=><option key={c.value} value={c.value}>{c.title}</option>)}</select></label>
  <div className="composition-sample" aria-hidden="true"><div className="composition-sample-source" style={{mixBlendMode:value,opacity:p.opacity}}/></div>
  <p className="small muted">{choice.description}</p>
  <label className="field">Непрозрачность слоя: {Math.round(p.opacity*100)}%<input aria-label="Непрозрачность композиции" type="range" min={0} max={1} step={.01} value={p.opacity} disabled={p.disabled} onChange={e=>p.onChange({opacity:e.target.valueAsNumber})}/></label>
  <p className="small muted">Смешивание с нижними слоями действует на итоговый серверный PNG. Отдельные PNG не содержат подложку. В едином рендере изменения видны сразу. Сохраните параметры в проекте для WMS и ZIP.</p>
 </section>;
}
