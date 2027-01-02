import {useTranslation} from '../../i18n';
import {waterCoefficients,waterLabels,waterPresetNames,waterPresets,type WaterCoefficients,type WaterPreset,type WaterSettings} from './waterRender';

export function WaterRenderControls({water,imagery,tilt,engine,onChange}:{
 water?:WaterSettings;imagery:boolean;tilt:number;engine:'cycles'|'eevee';onChange:(water:WaterSettings|undefined)=>void;
}){
 const {t}=useTranslation();
 const values=water?waterCoefficients(water):undefined;
 const selected=water?.style??'source';
 const edit=(key:keyof WaterCoefficients,value:number)=>onChange({style:'custom',...(values??waterPresets.breeze),[key]:value});
 return <section className="scene-editor-content" aria-label={t('Оптические стили воды')}>
  <label className="field">{t('Стиль воды')}<select aria-label={t('Стиль воды')} value={selected} disabled={imagery} onChange={e=>{
   const style=e.target.value as WaterPreset|'source'|'custom';
   onChange(style==='source'?undefined:style==='custom'?{style:'custom',...(values??waterPresets.breeze)}:{style});
  }}>
   {(['source',...waterPresetNames,'custom'] as const).map(v=><option key={v} value={v}>{t(waterLabels[v])}</option>)}
  </select></label>
  {imagery?<small role="status">{t('Глобальные стили воды отключены при активном геопривязанном снимке, чтобы сохранить его реальные цвета. Отключите подложку для синтетической воды.')}</small>:<>
   {!water&&<small>{t('Цвет и параметры воды берутся из материалов каждого слоя. Выберите пресет для общего рендера; сохранённые материалы не изменятся.')}</small>}
   {values&&<>
    {([
      ['roughness','Шероховатость отражения воды',100,1,'%'],
      ['waves','Сила волн (оптический рельеф)',400,1,'%'],
      ['shelfM','Ширина оптического мелководья, м',2000,10,' м'],
      ['shallowMix','Интенсивность оттенка мелководья',100,1,'%'],
     ] as const).map(([key,title,max,step,suffix])=><label key={key} className="field">{t(title)} · {values[key]}{suffix}<input aria-label={t(title)} type="range" min="0" max={max} step={step} value={values[key]} onChange={e=>edit(key,Number(e.target.value))}/></label>)}
    <button className="secondary wide" type="button" onClick={()=>onChange(undefined)}>{t('Восстановить материалы слоёв')}</button>
   </>}
   <small>{t('Параметры применяются только к слоям материала «Вода» во всём кадре или тайле. Они не меняют геометрию, высоты и сохранённый проект; нормали волн и отражения синтетические.')}</small>
   <small>{t('Мелководье — оптический оттенок по расстоянию до контура, не измеренная глубина. Ноль отключает береговой градиент.')}</small>
   {tilt!==0&&<small>{t('Береговой градиент Blender рассчитывается при виде строго сверху (0°). Нормали волн и отражения работают и при наклоне.')}</small>}
   {engine==='eevee'&&<small>{t('Eevee использует приближённые отражения; для наиболее физичного отражения солнца выберите Cycles.')}</small>}
  </>}
 </section>;
}
