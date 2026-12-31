import type {Scene3DStyle,Style,PbrKind,PbrMaterial} from '../../domain/types';
import {useTranslation} from '../../i18n';
const materials:Record<PbrKind,[number,number,number,number]>={neutral:[.78,0,1,0],water:[.12,0,1,.32],grass:[.91,0,.82,.20],ground:[.90,0,.85,.43],masonry:[.78,0,.92,.32],asphalt:[.96,0,.95,.15],unlit:[.78,0,1,0]};
const preset=(kind:PbrKind):PbrMaterial=>{const [roughness,metallic,ao,normal_strength]=materials[kind];return{kind,roughness,metallic,ao,normal_strength,displacement_m:0,emissive:[0,0,0]}};
const base:Scene3DStyle={role:'auto',height_field:'height',levels_field:'building:levels',level_height_m:3.2,fallback_height_m:10};
export function Scene3DOptions({style,onChange}:{style:Style;onChange:(p:Partial<Style>)=>void}){
 const {t}=useTranslation(),s=style.scene3d??base;
 const change=(p:Partial<Scene3DStyle>)=>onChange({scene3d:{...s,...p}});
 const color=s.color?`#${s.color.map(v=>v.toString(16).padStart(2,'0')).join('')}`:'#ad9178';
 return <details className="style-block"><summary className="block-heading">{t('3D-объекты')}</summary>
 <label className="field">{t('Тип 3D-объекта')}<select value={s.role} onChange={e=>change({role:e.target.value as Scene3DStyle['role']})}>{([['auto','Авто по данным'],['ground','Плоская поверхность'],['building','3D-здание'],['tree','3D-дерево'],['omit','Скрыть в 3D']] as const).map(([v,n])=><option key={v} value={v}>{t(n)}</option>)}</select></label>
 {(s.role==='auto'||s.role==='building'||s.role==='tree')&&<><label className="field">{t('Поле высоты')}<input maxLength={128} value={s.height_field} onChange={e=>change({height_field:e.target.value})}/></label>
 <label className="field">{t('Поле этажности')}<input maxLength={128} value={s.levels_field} onChange={e=>change({levels_field:e.target.value})}/></label>
 <label className="field">{t('Высота этажа, м')}<input type="number" min="1" max="8" step="0.1" value={s.level_height_m} onChange={e=>change({level_height_m:Number(e.target.value)})}/></label>
 <label className="field">{t('Заданная высота, м')}<input type="number" min="0.5" max="300" step="0.5" value={s.fixed_height_m??''} onChange={e=>change({fixed_height_m:e.target.value===''?null:Number(e.target.value)})}/></label>
 <label className="field">{t('Оценка при отсутствии высоты')}<input type="number" min="0.5" max="300" step="0.5" value={s.fallback_height_m} onChange={e=>change({fallback_height_m:Number(e.target.value)})}/></label></>}
 <label className="checkbox-row"><input type="checkbox" checked={!!s.color} onChange={e=>change({color:e.target.checked?[173,145,120]:null})}/>{t('Использовать отдельный цвет')}</label>
 {s.color&&<label className="field">{t('Цвет 3D-объекта')}<input type="color" value={color} onChange={e=>{const rgb=e.target.value.match(/[0-9a-f]{2}/gi)!.map(v=>parseInt(v,16));change({color:[rgb[0],rgb[1],rgb[2]]})}}/></label>}
 <label className="field">{t('PBR-материал (GPU)')}<select value={s.material?.kind??'auto'} onChange={e=>change({material:e.target.value==='auto'?null:preset(e.target.value as PbrKind)})}>
 {([['auto','Автоматический материал'],['neutral','Нейтральный'],['water','Вода'],['grass','Трава'],['ground','Почва'],['masonry','Камень / фасад'],['asphalt','Асфальт'],['unlit','Без освещения']] as const).map(([v,n])=><option key={v} value={v}>{t(n)}</option>)}</select></label>
 {s.material&&<>{([['roughness','Шероховатость',1],['metallic','Металличность',1],['ao','Окклюзия',1],['normal_strength','Сила рельефа нормалей',4]] as const).map(([key,label,max])=><label className="field" key={key}>{t(label)}<input type="range" min="0" max={max} step="0.05" value={s.material![key]} onChange={e=>change({material:{...s.material!,[key]:Number(e.target.value)}})}/><output>{s.material![key].toFixed(2)}</output></label>)}
 <label className="field">{t('Свечение R / G / B')}<div style={{display:'flex',gap:4}}>{s.material.emissive.map((v,i)=><input key={i} style={{width:'33%'}} aria-label={t('Свечение')+' '+['R','G','B'][i]} type="number" min="0" max="4" step="0.05" value={v} onChange={e=>{const rgb=[...s.material!.emissive] as [number,number,number];rgb[i]=Math.max(0,Math.min(4,Number(e.target.value)));change({material:{...s.material!,emissive:rgb}})}}/>)}</div></label></>}
 <small className="muted">{t('PBR работает в GPU-режиме; смещение высоты требует сетки DEM.')}</small>
 <small className="muted">{t('Сохраните проект, чтобы изменить 3D-тайлы.')}</small></details>
}
