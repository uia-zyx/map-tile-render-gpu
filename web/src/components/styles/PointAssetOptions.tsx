import {StudioButton} from "../layout/StudioGlassControls";
import {useTranslation} from '../../i18n';
import {useState} from 'react';
import {ImagePlus} from 'lucide-react';
import type {PointAssetStyle,Style} from '../../domain/types';
import {clamp,pointAssetPixels,pointAssetPreviewLayout,pointAssetSizeForPixels,clampPointAssetSize} from '../../domain';
import {SymbolAssetDialog} from './PatternOptions';
function PointAssetPreview({p,prefix}:{p:PointAssetStyle;prefix:string}){
 const {t,language}=useTranslation();
 const [natural,setNatural]=useState<[number,number]|null>(null),[failed,setFailed]=useState(false);
 const layout=natural?pointAssetPreviewLayout(p,...natural):null;
 return <div className="point-asset-preview"><div className="point-asset-preview-frame" style={{width:layout?.frameWidth??80,height:layout?.frameHeight??48}}>
  <img src={prefix+'/patterns/'+p.asset_id} alt={t("Точечный условный знак")} onLoad={e=>{setNatural([e.currentTarget.naturalWidth,e.currentTarget.naturalHeight]);setFailed(false);}} onError={()=>{setNatural(null);setFailed(true);}} style={layout?{width:layout.width,height:layout.height,left:layout.left,top:layout.top,transform:`rotate(${p.angle}deg)`,transformOrigin:layout.origin,opacity:p.opacity}:{width:1,height:1,visibility:'hidden'}}/>
 </div>{failed&&<p className="small muted" role="status">{t("Не удалось загрузить проверенное изображение.")}</p>}</div>;
}
export function PointAssetOptions({style,onChange,prefix=''}:{style:Style;onChange:(s:Partial<Style>)=>void;prefix?:string}){
 const {t,language}=useTranslation();
 const p=style.point_asset,[open,setOpen]=useState(false),[id,setId]=useState(''),[error,setError]=useState(''),[busy,setBusy]=useState(false);
 const replace=(asset_id:string,nominal_size_px?:number,anchor?:'center'|'bottom')=>onChange({point_asset:{size:nominal_size_px??20,unit:'px',dpi:96,anchor:anchor??'center',angle:0,opacity:1,...p,asset_id}});
 const change=(v:Partial<PointAssetStyle>)=>p&&onChange({point_asset:{...p,...v}});
 async function select(){if(!/^[a-f0-9]{64}$/.test(id)){setError('Введите ID из 64 шестнадцатеричных символов');return;}setBusy(true);setError('');try{const r=await fetch(prefix+'/patterns/'+id);if(!r.ok||!r.headers.get('content-type')?.includes('image/png'))throw Error('Символ в проекте не найден');replace(id);setId('');}catch(e){setError(e instanceof Error?e.message:'Ошибка проверки');}finally{setBusy(false);}}
 const factor=p?.unit==='mm'?25.4/p.dpi:1;
 return <div className="pattern-options"><StudioButton data-tool-help="point-asset" className="secondary wide" onClick={()=>setOpen(true)}><ImagePlus size={15}/> {p?(t("Заменить изображение")):(t("Загрузить / нарисовать условный знак"))}</StudioButton><div className="field-action"><input aria-label={t("ID существующего символа")} maxLength={64} placeholder={t("ID символа")} value={id} onChange={e=>setId(e.target.value.trim())}/><StudioButton className="secondary" disabled={busy||!id} onClick={select}>{t("Выбрать")}</StudioButton></div>{error&&<p className="small muted" role="status">{t(error)}</p>}
 {p&&<><PointAssetPreview key={prefix+'/'+p.asset_id} p={p} prefix={prefix}/>
 <div className="field-grid"><label className="field" data-tool-help="point-asset-size">{t("Единица размера")}<select value={p.unit} onChange={e=>{const unit=e.target.value as PointAssetStyle['unit'];change({unit,size:pointAssetSizeForPixels(pointAssetPixels(p),unit,p.dpi)});}}><option value="px">px</option><option value="mm">{t("мм (номинально)")}</option></select></label><label className="field" data-tool-help="point-asset-size">{t("Размер")}<input type="number" min={pointAssetSizeForPixels(2,p.unit,p.dpi)} max={pointAssetSizeForPixels(128,p.unit,p.dpi)} step={factor} value={p.size} onChange={e=>{if(e.target.value!==''&&Number.isFinite(Number(e.target.value)))change({size:clampPointAssetSize(Number(e.target.value),p.unit,p.dpi)});}}/></label>
 {p.unit==='mm'&&<label className="field" data-tool-help="point-asset-size">DPI<input type="number" min={48} max={1200} value={p.dpi} onChange={e=>{if(e.target.value!==''){const dpi=clamp(Number(e.target.value),48,1200);change({dpi,size:clampPointAssetSize(p.size,p.unit,dpi)});}}}/></label>}
 <label className="field" data-tool-help="point-anchor">{t("Привязка")}<select value={p.anchor} onChange={e=>change({anchor:e.target.value as PointAssetStyle['anchor']})}><option value="center">{t("Центр")}</option><option value="bottom">{t("Нижняя точка")}</option></select></label><label className="field" data-tool-help="point-asset-rotate">{t("Поворот, °")}<input type="number" min={0} max={360} value={p.angle} onChange={e=>{if(e.target.value!=='')change({angle:clamp(Number(e.target.value),0,360)});}}/></label><label className="field" data-tool-help="paint-opacity">{t("Непрозрачность")}<input type="number" min={0} max={1} step={.05} value={p.opacity} onChange={e=>{if(e.target.value!=='')change({opacity:clamp(Number(e.target.value),0,1)});}}/></label></div>
 <p className="small muted">{t("Длинная сторона {size} px на всех зумах XYZ. Поворот вокруг привязки. WMS может пересчитать размер. Превью в CSS px; мм по DPI номинальные. SVG преобразуется в PNG.",{size:Math.round(pointAssetPixels(p)*10)/10})}</p><StudioButton className="text-button" onClick={()=>onChange({point_asset:null})}>{t("Вернуть геометрический маркер")}</StudioButton></>}
 {open&&<SymbolAssetDialog prefix={prefix} libraryKind="point" close={()=>setOpen(false)} onAsset={a=>{replace(a.asset_id,a.nominal_size_px,a.anchor);setOpen(false);}}/>}
 </div>;
}

