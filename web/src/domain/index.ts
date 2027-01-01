import {normalizePolygonFills,validPolygonFillStyle} from "./style/polygonFillDomain";
import {validRasterDisplay} from "./style/rasterDisplayDomain";
import {normalizeSymbolPasses,validSymbolPassStyle,hasSymbolPasses} from "./style/symbolPassDomain";
import {normalizeStyleExpressions,validExpressionStyle,normalizeFeatureFilter,fieldPath,fieldFormat} from "./style/styleExpressionDomain";
import {translate,getLanguage} from "../i18n";
import {normalizeBlendMode} from "./style/blendDomain";
import type {Bounds,ExportCaps,FontFace,Layer,Renderer,Rgba,Style,Template,TileRange,Generalization,FeatureZoom,PointDeclutter,BuildingAggregation,PointAssetStyle,LineOptions,RoadOptions,ScaleRange} from './types';
export const HALF=20037508.342789244,WORLD=HALF*2,MAX_ZOOM=22;
export const clamp=(n:number,min:number,max:number)=>Math.max(min,Math.min(max,n));
export const STYLE_KEY='map-tile-gpu.styles.v1';
export const DEFAULT_FONT:FontFace={font_family:'dejavu_sans',font_weight:'regular',font_slant:'normal'};
export const fontKey=(f:FontFace)=>[f.font_family,f.font_weight,f.font_slant].join('/');
export function normalizeFont(raw:unknown,defaults=true):FontFace|null{
 if(!raw||typeof raw!=='object')return null;
 const v=raw as Record<string,unknown>,f={font_family:v.font_family===undefined&&defaults?DEFAULT_FONT.font_family:v.font_family,font_weight:v.font_weight===undefined&&defaults?DEFAULT_FONT.font_weight:v.font_weight,font_slant:v.font_slant===undefined&&defaults?DEFAULT_FONT.font_slant:v.font_slant};
 const historical:Record<string,string>={historical_ch122:'bold/normal',historical_t132:'bold/normal',historical_p131:'regular/normal',historical_p152:'bold/normal',historical_d432:'bold/italic',historical_do431:'regular/italic',historical_d231:'regular/normal',historical_bm431:'regular/italic',historical_d431:'regular/italic'};
 if(typeof f.font_family==='string'&&Object.hasOwn(historical,f.font_family)&&historical[f.font_family]!==f.font_weight+'/'+f.font_slant)return null;
 return ['dejavu_sans','dejavu_serif','liberation_sans','liberation_serif','noto_sans','dejavu_sans_condensed','dejavu_serif_condensed','dejavu_sans_mono','liberation_mono','noto_serif','historical_ch122','historical_t132','historical_p131','historical_p152','historical_d432','historical_do431','historical_d231','historical_bm431','historical_d431'].includes(f.font_family as string)&&['regular','bold'].includes(f.font_weight as string)&&['normal','italic'].includes(f.font_slant as string)?f as FontFace:null;
}
export function availableFonts(raw:unknown):FontFace[]{
 if(!Array.isArray(raw))return [];const seen=new Set<string>();return raw.slice(0,49).flatMap(v=>{const f=normalizeFont(v,false);if(!f||seen.has(fontKey(f)))return [];seen.add(fontKey(f));return [f];});
}


export const defaultBuildingAggregation:BuildingAggregation={min_zoom:0,max_zoom:13,cell_px:1,gap_px:2,max_footprint_px:8,barrier_width_px:1.5,reference_latitude:0};
export const tileScaleDenominator=(zoom:number)=>WORLD/(256*2**zoom)/.00028;
export const validScaleRange=(r:ScaleRange)=>[r.min_scale_denominator,r.max_scale_denominator].every(v=>v==null||Number.isFinite(v)&&v>0)&&(r.min_scale_denominator==null||r.max_scale_denominator==null||r.min_scale_denominator<r.max_scale_denominator);
export const intersectScaleRanges=(a:ScaleRange,b:ScaleRange):ScaleRange=>({
 min_scale_denominator:a.min_scale_denominator==null?b.min_scale_denominator:b.min_scale_denominator==null?a.min_scale_denominator:Math.max(a.min_scale_denominator,b.min_scale_denominator),
 max_scale_denominator:a.max_scale_denominator==null?b.max_scale_denominator:b.max_scale_denominator==null?a.max_scale_denominator:Math.min(a.max_scale_denominator,b.max_scale_denominator),
});
export const wmsScaleDenominator=(b:Bounds,w:number,h:number)=>Math.sqrt((b[2]-b[0])/w)*Math.sqrt((b[3]-b[1])/h)/.00028;
export const scaleIncludes=(r:ScaleRange,n:number)=>{
 const above=(v:number)=>n-v>Number.EPSILON*8*Math.max(Math.abs(n),Math.abs(v));
 return (r.min_scale_denominator==null||above(r.min_scale_denominator))&&(r.max_scale_denominator==null||!above(r.max_scale_denominator));
};
export const formatScale=(n:number)=>'1:'+n.toLocaleString(getLanguage()==='en'?'en-US':'ru-RU',{maximumFractionDigits:3});
export function scaleRangeLabel(r:ScaleRange):string {
 if(!validScaleRange(r))return translate('Нет общего диапазона');
 const {min_scale_denominator:near,max_scale_denominator:far}=r;
 if(near==null&&far==null)return translate('На всех масштабах');
 if(near==null)return translate('Не дальше ')+formatScale(far!);
 if(far==null)return translate('Дальше ')+formatScale(near);
 return translate('Дальше ')+formatScale(near)+translate(' · не дальше ')+formatScale(far);
}
export const layerAtZoom=(l:Pick<Layer,'min_zoom'|'max_zoom'>&ScaleRange,z:number)=>z>=l.min_zoom&&z<=l.max_zoom&&scaleIncludes(l,tileScaleDenominator(z));
export const nominalScale=(zoom:number,latitude:number)=>WORLD/(256*2**zoom)*Math.cos(latitude*Math.PI/180)/.00028;
/** Matches geometry.rs::Style::aggregate, plus the studio layer's visibility gate.
 * This reports rule eligibility, never claims particular features were grouped. */
export function buildingAggregationState(style:Style,zoom:number,layer:Pick<Layer,'min_zoom'|'max_zoom'|'visible'|'opacity'>&ScaleRange){
 const a=style.building_aggregation;
 if(!a)return 'none';
 if(!layer.visible||layer.opacity<=0)return 'hidden';
 if(!layerAtZoom(layer,zoom))return 'layer-zoom';
 if(!style.generalize)return 'generalize-off';
 if(style.fill[3]<=0)return 'transparent-fill';
 if(style.pattern||style.hatch||style.casing||style.dash||style.spatial_mask||(style.feature_fill&&(!a.separate_feature_fill||Object.keys(style.feature_fill.categories).length>8)))return 'complex-style';
 if(zoom<a.min_zoom||zoom>a.max_zoom)return 'rule-zoom';
 if(a.min_scale_denominator!=null&&nominalScale(zoom,a.reference_latitude)<a.min_scale_denominator)return 'denominator';
 return 'eligible';
}
export function buildingClosingGap(a:Pick<BuildingAggregation,'cell_px'|'gap_px'>):number{return 2*a.cell_px*Math.floor(a.gap_px/(2*a.cell_px));}
export const defaultLineOptions:LineOptions={cap:'round',join:'round',miter_limit:2,width_stops:[]};
export const defaultRoadOptions:RoadOptions={max_width_px:7,width_from_tags:true,arrows_min_zoom:18,bridge_extra_px:.8};
export function lineWidthFactor(o:LineOptions,z:number){const stops=o.width_stops;if(!stops.length)return 1;if(z<=stops[0][0])return stops[0][1];for(let i=1;i<stops.length;i++){const a=stops[i-1],b=stops[i];if(z<=b[0])return a[1]+(b[1]-a[1])*(z-a[0])/(b[0]-a[0]);}return stops[stops.length-1][1];}
export const defaultPointDeclutter:PointDeclutter={buffer_px:4,min_zoom:0,max_zoom:22};
export const defaultGeneralization:Generalization={max_zoom:13,line_tolerance_px:.5,min_polygon_bbox_px2:0,min_line_extent_px:0,point_cell_px:0,polygon_tolerance_px:0,aggregate_buildings:true};
export const pointAssetPixels=(p:{size:number;unit:'px'|'mm';dpi:number})=>p.unit==='mm'?p.size*p.dpi/25.4:p.size;
/** Convert nominal sizes at the exact 2/128 px endpoints with a tiny inward
 * relative margin in mm. It survives JS serialization and the server's JSON
 * floating-point parser without expanding the server's strict bounds. */
const POINT_ASSET_BOUND_MARGIN=1e-12;
export function pointAssetSizeForPixels(pixels:number,unit:PointAssetStyle['unit'],dpi:number){
 let px=clamp(pixels,2,128);
 const boundary=unit==='px'?2*POINT_ASSET_BOUND_MARGIN:POINT_ASSET_BOUND_MARGIN;
 if(px<=2*(1+boundary))px=unit==='px'?2:2*(1+POINT_ASSET_BOUND_MARGIN);
 else if(px>=128*(1-boundary))px=unit==='px'?128:128*(1-POINT_ASSET_BOUND_MARGIN);
 return unit==='px'?px:px*25.4/dpi;
}
export function clampPointAssetSize(size:number,unit:PointAssetStyle['unit'],dpi:number){
 const pixels=pointAssetPixels({size,unit,dpi});
 if(unit==='mm'&&(pixels<=2*(1+POINT_ASSET_BOUND_MARGIN)||pixels>=128*(1-POINT_ASSET_BOUND_MARGIN)))return pointAssetSizeForPixels(pixels,unit,dpi);
 return pixels>=2&&pixels<=128?size:pointAssetSizeForPixels(pixels,unit,dpi);
}
/** Same nominal aspect and anchor rotation as src/marker.rs::MarkerLayout.
 * The CSS preview uses a padded frame, never a max-size-only thumbnail. */
export function pointAssetPreviewLayout(p:Pick<PointAssetStyle,'size'|'unit'|'dpi'|'anchor'|'angle'>,sw:number,sh:number){
 const size=pointAssetPixels(p);
 if(!Number.isFinite(size)||size<2||size>128||!Number.isFinite(p.angle)||![sw,sh].every(v=>Number.isInteger(v)&&v>0&&v<=256))return null;
 const scale=size/Math.max(sw,sh),width=sw*scale,height=sh*scale,offsetY=p.anchor==='bottom'?-height:-height/2;
 const rad=p.angle*Math.PI/180,cos=Math.cos(rad),sin=Math.sin(rad);
 const corners=[[-width/2,offsetY],[width/2,offsetY],[-width/2,offsetY+height],[width/2,offsetY+height]].map(([x,y])=>[cos*x-sin*y,sin*x+cos*y]);
 const x0=Math.min(...corners.map(v=>v[0])),x1=Math.max(...corners.map(v=>v[0])),y0=Math.min(...corners.map(v=>v[1])),y1=Math.max(...corners.map(v=>v[1]));
 const frameWidth=Math.max(80,x1-x0+12),frameHeight=Math.max(48,y1-y0+12),anchorX=(frameWidth-(x1-x0))/2-x0,anchorY=(frameHeight-(y1-y0))/2-y0;
 return {width,height,frameWidth,frameHeight,left:anchorX-width/2,top:anchorY+offsetY,anchorX,anchorY,origin:p.anchor==='bottom'?'50% 100%':'50% 50%'};
}
/** Match native LabelStyle's UTF-8 bytes, Unicode scalar and control limits. */
export function validLabelFields(label:Pick<NonNullable<Style['label']>,'field'|'suffix'|'priority_field'|'field_format'|'json_path'|'extra_lines'|'background'|'offset_px'|'angle_deg'|'size_field'|'angle_field'>&{placement?:unknown;line_layout?:unknown;max_turn_deg?:unknown}):boolean{
 const safe=(v:string)=>!/[\u0000-\u001f\u007f-\u009f\uD800-\uDFFF]/u.test(v);
 const field=(v:unknown)=>typeof v==='string'&&v.trim().length>0&&new TextEncoder().encode(v).length<=128&&safe(v);
 const suffix=(v:unknown)=>typeof v==='string'&&Array.from(v).length<=16&&safe(v);
 const bounded=(v:unknown,min:number,max:number)=>typeof v==='number'&&Number.isFinite(v)&&v>=min&&v<=max;
 const rgba=(v:unknown)=>Array.isArray(v)&&v.length===4&&v.every(n=>bounded(n,0,1));
 const line=(v:unknown)=>{if(!v||typeof v!=='object')return false;const l=v as Record<string,unknown>;return field(l.field)&&(l.suffix===undefined||suffix(l.suffix))&&(l.field_format===undefined?l.json_path===undefined:fieldFormat(l.field_format)&&fieldPath(l.field)&&(l.json_path===undefined||fieldPath(l.json_path)));};
 const extra=label.extra_lines;
 const bg=label.background;
 return (label.field_format===undefined?label.json_path===undefined:fieldFormat(label.field_format)&&fieldPath(label.field)&&(label.json_path===undefined||fieldPath(label.json_path)))&&field(label.field)&&suffix(label.suffix)&&(label.priority_field===undefined||label.priority_field===null||field(label.priority_field))
 &&(extra===undefined||Array.isArray(extra)&&extra.length<=2&&extra.every(line))
 &&(bg===undefined||!!bg&&typeof bg==='object'&&rgba(bg.color)&&bounded(bg.padding,0,8))
 &&(label.offset_px===undefined||Array.isArray(label.offset_px)&&label.offset_px.length===2&&label.offset_px.every(v=>bounded(v,-32,32)))
 &&(label.angle_deg===undefined||bounded(label.angle_deg,-180,180))
 &&(label.size_field===undefined||fieldPath(label.size_field))
 &&(label.angle_field===undefined||fieldPath(label.angle_field))
 &&(label.line_layout===undefined||label.line_layout==='tangent'||label.line_layout==='follow_curve')
 &&(label.max_turn_deg===undefined||bounded(label.max_turn_deg,5,60))
 &&(label.line_layout==='follow_curve'?label.placement==='line'&&!(extra?.length)&&bg===undefined&&!(label.angle_deg??0)&&label.angle_field===undefined:label.max_turn_deg===undefined);
}
export function normalizeStyle(raw:unknown):Style|null{
 if(!raw||typeof raw!=='object')return null;
 const o=raw as Record<string,unknown>,rgba=(v:unknown):v is Rgba=>Array.isArray(v)&&v.length===4&&v.every(n=>typeof n==='number'&&Number.isFinite(n)&&n>=0&&n<=1),size=(v:unknown):v is number=>typeof v==='number'&&Number.isFinite(v)&&v>=0&&v<=64;
 if(!rgba(o.fill)||!rgba(o.stroke)||!rgba(o.point)||!size(o.width)||!size(o.radius)||typeof o.generalize!=='boolean')return null;
 const value:Style={fill:[...o.fill],stroke:[...o.stroke],point:[...o.point],width:o.width,radius:o.radius,generalize:o.generalize};
 if(o.scene3d===null)value.scene3d=null;
 else if(o.scene3d!==undefined){const v=o.scene3d as NonNullable<Style['scene3d']>;const field=(s:unknown):s is string=>typeof s==='string'&&s.length>0&&s.length<=128&&/^[\p{L}\p{N}_:.-]+$/u.test(s);const b=(n:unknown,min:number,max:number)=>typeof n==='number'&&Number.isFinite(n)&&n>=min&&n<=max;
  if(typeof v!=='object'||Array.isArray(v)||Object.keys(v).some(k=>!['role','source_detail','height_field','levels_field','level_height_m','fixed_height_m','fallback_height_m','color','material','assets','building_appearance','road_appearance'].includes(k))||!['auto','ground','building','tree','omit'].includes(v.role)||v.source_detail!==undefined&&typeof v.source_detail!=='boolean'||!field(v.height_field)||!field(v.levels_field)||!b(v.level_height_m,1,8)||!b(v.fallback_height_m,.5,300)||v.fixed_height_m!=null&&!b(v.fixed_height_m,.5,300)||v.color!=null&&(!Array.isArray(v.color)||v.color.length!==3||!v.color.every(n=>Number.isInteger(n)&&n>=0&&n<=255)))return null;if(v.material!=null){const m=v.material;
   if(typeof m!=='object'||Array.isArray(m)||Object.keys(m).some(k=>!['kind','roughness','metallic','ao','normal_strength','displacement_m','emissive'].includes(k))||!['neutral','water','grass','ground','masonry','asphalt','unlit'].includes(m.kind)||!b(m.roughness,0,1)||!b(m.metallic,0,1)||!b(m.ao,0,1)||!b(m.normal_strength,0,4)||m.displacement_m!==0||!Array.isArray(m.emissive)||m.emissive.length!==3||!m.emissive.every(n=>b(n,0,4)))return null;
  }if(v.assets!=null){const a=v.assets;const vegetation=['forest_mix','oak','pine','broadleaf','bush','grass','meadow_mix'];
   if(typeof a!=='object'||Array.isArray(a)||Object.keys(a).some(k=>!['asset','placement','spacing_m','height_m','seed','min_zoom','detail_zoom'].includes(k))||![...vegetation,'house_a','house_b','sedan','van','streetlight'].includes(a.asset)||!['points','scatter'].includes(a.placement)||a.placement==='scatter'&&!vegetation.includes(a.asset)||!b(a.spacing_m,2,200)||!b(a.height_m,.1,100)||!Number.isInteger(a.seed)||!b(a.seed,0,4294967295)||!Number.isInteger(a.min_zoom)||!b(a.min_zoom,10,22)||!Number.isInteger(a.detail_zoom)||!b(a.detail_zoom,a.min_zoom,22))return null;
  }if(v.building_appearance!=null){const a=v.building_appearance;
   if(typeof a!=='object'||Array.isArray(a)||Object.keys(a).some(k=>!['seed','variation','roof_shape','roof_texture','facade_windows','detail_zoom','roof_material','wall_material','texture_scale','surface_texture'].includes(k))||!Number.isInteger(a.seed)||!b(a.seed,0,4294967295)||!b(a.variation,0,1)||!['auto','flat','gabled','hipped','shed'].includes(a.roof_shape)||typeof a.roof_texture!=='boolean'||typeof a.facade_windows!=='boolean'||!Number.isInteger(a.detail_zoom)||!b(a.detail_zoom,14,22)||a.roof_material!==undefined&&!['auto','tiles','metal','copper','concrete','bitumen','stone','vegetation','brick','stucco','wood','glass'].includes(a.roof_material)||a.wall_material!==undefined&&!['auto','tiles','metal','copper','concrete','bitumen','stone','vegetation','brick','stucco','wood','glass'].includes(a.wall_material)||a.texture_scale!==undefined&&!b(a.texture_scale,.25,4)||a.surface_texture!==undefined&&typeof a.surface_texture!=='boolean')return null;
  }if(v.road_appearance!=null){const r=v.road_appearance;
   if(typeof r!=='object'||Array.isArray(r)||Object.keys(r).some(k=>!['width_field','lanes_field','class_field','fixed_width_m','fallback_width_m','lane_width_m','markings','marking_min_zoom','illustrative_vehicles_per_km'].includes(k))||!field(r.width_field)||!field(r.lanes_field)||!field(r.class_field)||r.fixed_width_m!=null&&!b(r.fixed_width_m,.5,60)||r.fallback_width_m!=null&&!b(r.fallback_width_m,.5,60)||!b(r.lane_width_m,2,4.5)||!['none','tagged','illustrative'].includes(r.markings)||!Number.isInteger(r.marking_min_zoom)||!b(r.marking_min_zoom,16,22)||r.illustrative_vehicles_per_km!=null&&!b(r.illustrative_vehicles_per_km,0,30))return null;
  }value.scene3d={...v,...(v.road_appearance?{road_appearance:{...v.road_appearance}}:{}),...(v.color?{color:[...v.color]}:{}),...(v.material?{material:{...v.material,emissive:[...v.material.emissive]}}:{}),...(v.assets?{assets:{...v.assets}}:{}),...(v.building_appearance?{building_appearance:{...v.building_appearance}}:{})};
 }
 if(o.point_outline===null)value.point_outline=null;
 else if(o.point_outline!==undefined){const o2=o.point_outline as NonNullable<Style['point_outline']>;if(!o2||typeof o2!=='object'||Array.isArray(o2)||Object.keys(o2).some(k=>!['color','width'].includes(k))||!rgba(o2.color)||!Number.isFinite(o2.width)||o2.width<0||o2.width>4)return null;value.point_outline={color:[...o2.color],width:o2.width};}
 if(o.spatial_mask===null)value.spatial_mask=null;
 else if(o.spatial_mask!==undefined){
  const m=o.spatial_mask as NonNullable<Style['spatial_mask']>;
  const text=(s:unknown):s is string=>typeof s==='string'&&s.length>0&&new TextEncoder().encode(s).length<=128&&!/[\u0000-\u001f\u007f-\u009f]/.test(s);
  const object=(v:unknown,keys:string[])=>!!v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).every(k=>keys.includes(k));
  if(!object(m,['sources','invert','inside_stroke','inside_fill'])||m.invert!==undefined&&typeof m.invert!=='boolean'||!Array.isArray(m.sources)||m.sources.length<1||m.sources.length>4||!m.sources.some(s=>s&&(!s.operation||s.operation==='include'))||(!m.inside_fill&&!m.inside_stroke)||m.inside_fill!=null&&!rgba(m.inside_fill)||m.inside_stroke!=null&&!rgba(m.inside_stroke))return null;
  const sources=[];
  for(const raw of m.sources){
   if(!object(raw,['layer_id','operation','filter','buffer_m','min_zoom','max_zoom']))return null;
   const s={...raw,operation:raw.operation??'include',buffer_m:raw.buffer_m??0,min_zoom:raw.min_zoom??0,max_zoom:raw.max_zoom??22};
   if(typeof s.layer_id!=='string'||!/^[A-Za-z0-9_-]{1,80}$/.test(s.layer_id)||!['include','exclude'].includes(s.operation)||!Number.isFinite(s.buffer_m)||s.buffer_m<0||s.buffer_m>100||!Number.isInteger(s.min_zoom)||!Number.isInteger(s.max_zoom)||s.min_zoom<0||s.min_zoom>s.max_zoom||s.max_zoom>22)return null;
   const f=s.filter;if(f!=null&&(!object(f,['field','op','values'])||!text(f.field)||!['in','not_in'].includes(f.op??'in')||!Array.isArray(f.values)||!f.values.length||f.values.length>64||!f.values.every(text)))return null;
   sources.push({...s,filter:f?{field:f.field,op:f.op??'in',values:[...f.values]}:null});
  }
  value.spatial_mask={sources,invert:m.invert??false,...(m.inside_stroke?{inside_stroke:[...m.inside_stroke] as Rgba}:{}),...(m.inside_fill?{inside_fill:[...m.inside_fill] as Rgba}:{})};
 }
 if(o.feature_fill===null)value.feature_fill=null;
 else if(o.feature_fill!==undefined){const f=o.feature_fill as NonNullable<Style['feature_fill']>;const key=(s:unknown):s is string=>typeof s==='string'&&s.length>0&&new TextEncoder().encode(s).length<=128&&!/[\u0000-\u001f\u007f-\u009f]/.test(s);if(!f||typeof f!=='object'||Array.isArray(f)||Object.keys(f).some(k=>!['field','categories'].includes(k))||!key(f.field)||!f.categories||typeof f.categories!=='object'||Array.isArray(f.categories)||Object.keys(f.categories).length>64||Object.entries(f.categories).some(([k,v])=>!key(k)||!rgba(v)))return null;value.feature_fill={field:f.field,categories:Object.fromEntries(Object.entries(f.categories).map(([k,v])=>[k,[...v] as Rgba]))};}
 if(o.building_aggregation===null)value.building_aggregation=null;
 else if(o.building_aggregation&&typeof o.building_aggregation==='object'&&!Array.isArray(o.building_aggregation)){
  const a={...defaultBuildingAggregation,...o.building_aggregation} as BuildingAggregation;
  const bounded=(n:number,min:number,max:number)=>Number.isFinite(n)&&n>=min&&n<=max;
  if(Object.keys(o.building_aggregation).every(k=>k in defaultBuildingAggregation||k==='min_scale_denominator'||k==='separate_feature_fill')&&(a.separate_feature_fill===undefined||typeof a.separate_feature_fill==='boolean')&&Number.isInteger(a.min_zoom)&&Number.isInteger(a.max_zoom)&&bounded(a.min_zoom,0,22)&&bounded(a.max_zoom,a.min_zoom,22)&&[.5,1,2].includes(a.cell_px)&&bounded(a.gap_px,0,4)&&bounded(a.max_footprint_px,2,16)&&bounded(a.barrier_width_px,0,8)&&bounded(a.reference_latitude,-85,85)&&(a.min_scale_denominator===undefined||a.min_scale_denominator===null||bounded(a.min_scale_denominator,100,500000000)))value.building_aggregation=a;
 }
 if(o.point_declutter===null)value.point_declutter=null;
 else if(o.point_declutter&&typeof o.point_declutter==='object'&&!Array.isArray(o.point_declutter)){
  const d={...defaultPointDeclutter,...o.point_declutter} as PointDeclutter;
  if(Object.keys(o.point_declutter).every(k=>['priority_field','buffer_px','min_zoom','max_zoom'].includes(k))&&Number.isFinite(d.buffer_px)&&d.buffer_px>=0&&d.buffer_px<=32&&Number.isInteger(d.min_zoom)&&Number.isInteger(d.max_zoom)&&d.min_zoom>=0&&d.max_zoom<=22&&d.min_zoom<=d.max_zoom&&(d.priority_field===undefined||d.priority_field===null||typeof d.priority_field==='string'&&d.priority_field.trim()&&new TextEncoder().encode(d.priority_field).length<=128&&!/[\u0000-\u001f\u007f-\u009f]/.test(d.priority_field)))value.point_declutter=d;
 }
 if(o.generalization===null)value.generalization=null;
 else if(o.generalization&&typeof o.generalization==='object'&&!Array.isArray(o.generalization)){
  const g={...defaultGeneralization,...o.generalization} as Generalization;
  const bounded=(n:number,max:number)=>Number.isFinite(n)&&n>=0&&n<=max;
  if(Object.keys(o.generalization).every(k=>k in defaultGeneralization)&&Number.isInteger(g.max_zoom)&&bounded(g.max_zoom,22)&&bounded(g.line_tolerance_px,3)&&bounded(g.min_polygon_bbox_px2,64)&&bounded(g.min_line_extent_px,16)&&bounded(g.point_cell_px,32)&&(g.point_cell_px===0||g.point_cell_px>=2)&&bounded(g.polygon_tolerance_px,2)&&typeof g.aggregate_buildings==='boolean')value.generalization=g;
 }
 if(o.feature_zoom===null)value.feature_zoom=null;
 else if(o.feature_zoom!==undefined){
  const f=o.feature_zoom as FeatureZoom;
  const field=(k:unknown):k is string=>typeof k==='string'&&k.length>0&&new TextEncoder().encode(k).length<=128&&!/[\u0000-\u001f\u007f-\u009f]/.test(k);
  const range=(r:unknown):r is [number,number]=>Array.isArray(r)&&r.length===2&&r.every(Number.isInteger)&&r[0]>=0&&r[0]<=r[1]&&r[1]<=22;
  if(!f||typeof f!=='object'||!field(f.field)||!range(f.default_range)||!f.categories||typeof f.categories!=='object'||Array.isArray(f.categories)||Object.keys(f.categories).length>64||Object.entries(f.categories).some(([k,r])=>!field(k)||!range(r)))return null;
  value.feature_zoom={field:f.field,default_range:[...f.default_range],categories:Object.fromEntries(Object.entries(f.categories).map(([k,r])=>[k,[...r]]))};
 }
 if(o.line_options===null)value.line_options=null;else if(o.line_options!==undefined){
  if(!o.line_options||typeof o.line_options!=='object'||Array.isArray(o.line_options)||Object.keys(o.line_options).some(k=>!(k in defaultLineOptions)&&k!=='dash_pattern'))return null;
  const r={...defaultLineOptions,...o.line_options} as LineOptions;
  if(!['butt','round','square'].includes(r.cap)||!['round','bevel','miter'].includes(r.join)||!Number.isFinite(r.miter_limit)||r.miter_limit<1||r.miter_limit>4||!Array.isArray(r.width_stops)||r.width_stops.length>12||r.width_stops.some((v,i)=>!Array.isArray(v)||v.length!==2||!Number.isInteger(v[0])||v[0]<0||v[0]>22||!Number.isFinite(v[1])||v[1]<.25||v[1]>2||i>0&&v[0]<=r.width_stops[i-1][0]))return null;
  const dash=r.dash_pattern;
  if(dash!=null&&(!dash||typeof dash!=='object'||Array.isArray(dash)||Object.keys(dash).some(k=>!['segments','offset'].includes(k))||!Array.isArray(dash.segments)||dash.segments.length<2||dash.segments.length>8||dash.segments.length%2!==0||!dash.segments.every(n=>Number.isFinite(n)&&n>=.5&&n<=256)||!Number.isFinite(dash.offset)||Math.abs(dash.offset)>2048))return null;
  value.line_options={...r,width_stops:r.width_stops.map(v=>[...v]),...(dash?{dash_pattern:{offset:dash.offset,segments:[...dash.segments]}}:{})};
 }
 if(o.road_options===null)value.road_options=null;else if(o.road_options!==undefined){
  if(!o.road_options||typeof o.road_options!=='object'||Array.isArray(o.road_options)||Object.keys(o.road_options).some(k=>!(k in defaultRoadOptions)))return null;
  const r={...defaultRoadOptions,...o.road_options} as RoadOptions;
  if(!Number.isFinite(r.max_width_px)||r.max_width_px<.5||r.max_width_px>18||typeof r.width_from_tags!=='boolean'||r.arrows_min_zoom!==null&&(!Number.isInteger(r.arrows_min_zoom)||r.arrows_min_zoom<0||r.arrows_min_zoom>22)||!Number.isFinite(r.bridge_extra_px)||r.bridge_extra_px<0||r.bridge_extra_px>3)return null;
  value.road_options=r;
 }
 for(const k of ['road_attributes','line_grade','civil_symbols_monochrome','civil_symbols_fallback','civil_symbols_historical'] as const){if(o[k]!==undefined){if(typeof o[k]!=='boolean')return null;if(o[k]===true)value[k]=true;}}
 if(o.dash===null)value.dash=null;
 else if(Array.isArray(o.dash)&&o.dash.length===2&&o.dash.every(n=>typeof n==='number'&&Number.isFinite(n)&&n>=.5&&n<=256))value.dash=[o.dash[0],o.dash[1]];
 if(o.label===null)value.label=null;
 else if(o.label&&typeof o.label==='object'){
  const l=o.label as unknown as NonNullable<Style['label']>;
  const f=normalizeFont(l);if(!f||((l.field_format!==undefined||l.json_path!==undefined)&&!validLabelFields(l)))return null;
  if(validLabelFields(l)&&rgba(l.color)&&rgba(l.halo)&&['auto','point','line','polygon'].includes(l.placement)&&Number.isFinite(l.size)&&l.size>=8&&l.size<=32&&Number.isFinite(l.halo_width)&&l.halo_width>=0&&l.halo_width<=3&&Number.isFinite(l.repeat_distance)&&(l.repeat_distance===0||l.repeat_distance>=96&&l.repeat_distance<=1024)&&Number.isInteger(l.min_zoom)&&Number.isInteger(l.max_zoom)&&l.min_zoom>=0&&l.max_zoom<=22&&l.min_zoom<=l.max_zoom)value.label={...(f.font_family!==DEFAULT_FONT.font_family?{font_family:f.font_family}:{}),...(f.font_weight!==DEFAULT_FONT.font_weight?{font_weight:f.font_weight}:{}),...(f.font_slant!==DEFAULT_FONT.font_slant?{font_slant:f.font_slant}:{}),field:l.field,...(l.field_format?{field_format:l.field_format}:{}),...(l.json_path?{json_path:l.json_path}:{}),...(l.extra_lines?.length?{extra_lines:l.extra_lines.map(x=>({field:x.field,...(x.field_format?{field_format:x.field_format}:{}),...(x.json_path?{json_path:x.json_path}:{}),...(x.suffix?{suffix:x.suffix}:{})}))}:{}),...(l.background?{background:{color:[...l.background.color],padding:l.background.padding}}:{}),...(l.offset_px?.some(v=>v!==0)?{offset_px:[...l.offset_px]}:{}),...(l.angle_deg?{angle_deg:l.angle_deg}:{}),...(l.size_field?{size_field:l.size_field}:{}),...(l.angle_field?{angle_field:l.angle_field}:{}),size:l.size,color:[...l.color],halo:[...l.halo],halo_width:l.halo_width,placement:l.placement,...(l.line_layout==='follow_curve'?{line_layout:l.line_layout,...(l.max_turn_deg!==undefined?{max_turn_deg:l.max_turn_deg}:{})}:{}),suffix:l.suffix,...(typeof l.priority_field==="string"&&l.priority_field.trim()?{priority_field:l.priority_field}:{}),repeat_distance:l.repeat_distance,min_zoom:l.min_zoom,max_zoom:l.max_zoom};
 }
 if(o.casing===null)value.casing=null;
 else if(o.casing&&typeof o.casing==='object'){const c=o.casing as NonNullable<Style['casing']>;if(rgba(c.color)&&size(c.width)&&c.width>=value.width)value.casing={color:[...c.color],width:c.width};}
 if(o.symbol===null)value.symbol=null;
 else if(o.symbol&&typeof o.symbol==='object'){
  const s=o.symbol as NonNullable<Style['symbol']>,shape=(v:unknown)=>typeof v==='string'&&['circle','square','triangle','diamond'].includes(v),range=(n:unknown,a:number,b:number)=>typeof n==='number'&&Number.isFinite(n)&&n>=a&&n<=b;
  if(Array.isArray(s)||Object.keys(s).some(k=>!['shape','anchor','components'].includes(k))||!shape(s.shape)||!['center','bottom'].includes(s.anchor))return null;
  if(s.components!==undefined&&(!Array.isArray(s.components)||s.components.length>8||s.components.some(c=>!c||typeof c!=='object'||Array.isArray(c)||Object.keys(c).some(k=>!['shape','radius','color','offset','angle'].includes(k))||!shape(c.shape)||!range(c.radius,1,32)||!rgba(c.color)||!Array.isArray(c.offset)||c.offset.length!==2||!c.offset.every(n=>range(n,-32,32))||!range(c.angle,0,360))))return null;
  value.symbol={shape:s.shape,anchor:s.anchor,...(s.components?.length?{components:s.components.map(c=>({...c,color:[...c.color],offset:[...c.offset]}))}:{})};
 }
 if(o.hatch===null)value.hatch=null;
 else if(o.hatch&&typeof o.hatch==='object'){const h=o.hatch as NonNullable<Style['hatch']>;if(rgba(h.color)&&Number.isFinite(h.spacing)&&h.spacing>=2&&h.spacing<=64&&Number.isFinite(h.width)&&h.width>=.5&&h.width<=8&&h.width<=h.spacing&&Number.isFinite(h.angle)&&h.angle>=0&&h.angle<=180)value.hatch={color:[...h.color],spacing:h.spacing,width:h.width,angle:h.angle};}
 if(o.civil_symbols!==undefined){if(typeof o.civil_symbols!=='boolean')return null;if(o.civil_symbols===true)value.civil_symbols=true;}
 if(o.civil_symbols===true&&o.point_asset)return null;
 if(value.civil_symbols_historical&&(!value.civil_symbols||!value.civil_symbols_monochrome||value.civil_symbols_fallback))return null;
 if(o.point_asset===null)value.point_asset=null;
 else if(o.point_asset&&typeof o.point_asset==='object'&&!Array.isArray(o.point_asset)){
  const p={size:20,unit:'px',dpi:96,anchor:'center',angle:0,opacity:1,...o.point_asset} as NonNullable<Style['point_asset']>,px=pointAssetPixels(p);
  if(Object.keys(o.point_asset).every(k=>['asset_id','size','unit','dpi','anchor','angle','opacity'].includes(k))&&typeof p.asset_id==='string'&&/^[0-9a-f]{64}$/.test(p.asset_id)&&['px','mm'].includes(p.unit)&&['center','bottom'].includes(p.anchor)&&Number.isFinite(p.dpi)&&p.dpi>=48&&p.dpi<=1200&&Number.isFinite(px)&&px>=2&&px<=128&&Number.isFinite(p.angle)&&p.angle>=0&&p.angle<=360&&Number.isFinite(p.opacity)&&p.opacity>=0&&p.opacity<=1)value.point_asset=p;
 }
 if(o.pattern===null)value.pattern=null;
 else if(o.pattern&&typeof o.pattern==='object'){const p=o.pattern as NonNullable<Style['pattern']>;if(typeof p.asset_id==='string'&&/^[0-9a-f]{64}$/.test(p.asset_id)&&Number.isFinite(p.size)&&p.size>=2&&p.size<=128&&Number.isFinite(p.gap)&&p.gap>=0&&p.gap<=128&&Number.isFinite(p.angle)&&p.angle>=0&&p.angle<=360&&Number.isFinite(p.opacity)&&p.opacity>=0&&p.opacity<=1)value.pattern={asset_id:p.asset_id,size:p.size,gap:p.gap,angle:p.angle,opacity:p.opacity};}
 if(value.pattern&&(value.feature_fill||value.spatial_mask))return null;
 if(o.feature_filter===null)value.feature_filter=null;else if(o.feature_filter!==undefined){const filter=normalizeFeatureFilter(o.feature_filter);if(!filter)return null;value.feature_filter=filter;}
 if(o.expressions===null)value.expressions=null;else if(o.expressions!==undefined){const expression=normalizeStyleExpressions(o.expressions);if(!expression)return null;value.expressions=expression;}
 if(o.symbol_passes===null)value.symbol_passes=null;else if(o.symbol_passes!==undefined){const passes=normalizeSymbolPasses(o.symbol_passes);if(!passes)return null;value.symbol_passes=passes;}
 if(o.polygon_fills===null)value.polygon_fills=null;else if(o.polygon_fills!==undefined){const fills=normalizePolygonFills(o.polygon_fills);if(!fills)return null;value.polygon_fills=fills;}
 if(value.symbol?.components?.length&&(value.expressions||value.point_asset||value.civil_symbols||value.point_outline))return null;
 if(value.line_options?.dash_pattern&&(value.dash||value.road_attributes))return null;
 if(!validExpressionStyle(value)||!validSymbolPassStyle(value)||!validPolygonFillStyle(value))return null;
 return value;
}
export function normalizeLayers(raw:unknown,previous:Layer[]):Layer[]{
 if(!Array.isArray(raw))throw Error('Сервер вернул непонятный список слоёв');
 const seen=new Set<string>(),prior=new Map(previous.map(l=>[l.id,l]));
 const next:Layer[]=raw.flatMap(o=>{
  if(!o||typeof o.id!=='string'||!o.id||seen.has(o.id)||typeof o.title!=='string')return [];
  seen.add(o.id);const p=prior.get(o.id),style=normalizeStyle(o.style),min=clamp(Number.isInteger(o.min_zoom)?o.min_zoom:0,0,MAX_ZOOM),max=clamp(Number.isInteger(o.max_zoom)?o.max_zoom:MAX_ZOOM,min,MAX_ZOOM);
  return [{localAdditionsEligible:o.local_additions_eligible===true,localAdditions:o.local_additions===true,mvtEligible:o.mvt_eligible===true,aggregateMvtEligible:o.aggregate_mvt_eligible===true,queryable:o.queryable===true,attributesQueryable:o.attributes_queryable===true,id:o.id,title:o.title,kind:typeof o.kind==='string'?o.kind:'unknown',visible:p?.visible??o.visible!==false,opacity:p?.opacity??clamp(Number.isFinite(o.opacity)?o.opacity:1,0,1),serverOpacity:clamp(Number.isFinite(o.opacity)?o.opacity:1,0,1),blend_mode:p?.blend_mode??normalizeBlendMode(o.blend_mode),serverBlendMode:normalizeBlendMode(o.blend_mode),min_zoom:min,max_zoom:max,serverMinZoom:min,serverMaxZoom:max,serverMinScale:Number.isFinite(o.min_scale_denominator)&&o.min_scale_denominator>0?o.min_scale_denominator:null,serverMaxScale:Number.isFinite(o.max_scale_denominator)&&o.max_scale_denominator>0?o.max_scale_denominator:null,min_scale_denominator:Number.isFinite(o.min_scale_denominator)&&o.min_scale_denominator>0?o.min_scale_denominator:undefined,max_scale_denominator:Number.isFinite(o.max_scale_denominator)&&o.max_scale_denominator>0?o.max_scale_denominator:undefined,style,override:style?p?.override??null:null,geometry_type:typeof o.geometry_type==='string'?o.geometry_type:undefined,raster_tile_native_size:o.raster_tile_native_size===256||o.raster_tile_native_size===512?o.raster_tile_native_size:undefined,vector_tile_layer:typeof o.vector_tile_layer==='string'?o.vector_tile_layer:undefined,vector_tile_fields:o.vector_tile_fields&&typeof o.vector_tile_fields==='object'&&!Array.isArray(o.vector_tile_fields)?Object.fromEntries(Object.entries(o.vector_tile_fields).filter(([k,v])=>k.length<=128&&typeof v==='string'&&['String','Number','Boolean'].includes(v))) as Record<string,string>:undefined,field_hints:Array.isArray(o.field_hints)?o.field_hints.slice(0,64).filter((f:unknown):f is {name:string;types:string[]}=>!!f&&typeof f==="object"&&typeof (f as {name?:unknown}).name==="string"&&Array.isArray((f as {types?:unknown}).types)):undefined,feature_count:Number.isSafeInteger(o.feature_count)&&o.feature_count>=0?o.feature_count:undefined,source_id:typeof o.source_id==='string'?o.source_id:undefined,table_id:typeof o.table_id==='string'?o.table_id:undefined,filter:o.filter,raster_display:o.raster_display&&validRasterDisplay(o.raster_display)?o.raster_display:undefined}];
 });
 const index=new Map(previous.map((l,i)=>[l.id,i]));return next.sort((a,b)=>(index.get(a.id)??1e9)-(index.get(b.id)??1e9));
}
export const kindLabel:Record<string,string>={geojson:'GeoJSON',vector:'Вектор GDAL',postgis:'PostGIS',clickhouse:'ClickHouse',geoparquet:'GeoParquet · DuckDB',raster:'Растр GDAL',hillshade:'Рельеф / DEM',unknown:'Неизвестный источник'};
export const hex=(v:Rgba)=>'#'+v.slice(0,3).map(n=>Math.round(n*255).toString(16).padStart(2,'0')).join('');
export const rgba=(v:string,a:number):Rgba=>[parseInt(v.slice(1,3),16)/255,parseInt(v.slice(3,5),16)/255,parseInt(v.slice(5,7),16)/255,a];
export function topoStyle(l:Layer):Style{
 const key=(l.id+' '+l.title+' '+l.kind).toLowerCase();
 let fill='#d7cfb1',stroke='#555143',point='#7b6751',width=1.3,fa=.8;
 if(/water|river|lake|гидр|вод|рек|озер/.test(key)){fill='#b7d6e5';stroke='#397caa';point=stroke;width=1.5;fa=.93}
 else if(/contour|relief|изолин|горизонтал|рельеф/.test(key)){fill='#d8bea0';stroke='#a47b51';point=stroke;width=.85;fa=0}
 else if(/forest|wood|park|лес|раститель|парк/.test(key)){fill='#bacc9d';stroke='#72905c';point=stroke;width=.7;fa=.9}
 else if(/build|settlement|house|здани|построй|населен|квартал/.test(key)){fill='#c5aa86';stroke='#5f5143';point=stroke;width=1.2;fa=.95}
 else if(/road|highway|street|дорог|улиц|шоссе/.test(key)){fill='#d9bb8f';stroke='#a8794b';point=stroke;width=2.2}
 return {fill:rgba(fill,fa),stroke:rgba(stroke,1),point:rgba(point,1),width,radius:3,generalize:true};
}
/** AI/topographic presets change the basic six fields only. Keep explicit
 * advanced symbology valid when the basic line width changes. */
export function mergeBasicStyle(old:Style,next:Style):Style {
 if(hasSymbolPasses(old))return structuredClone(old);
 return {...old,...next,scene3d:old.scene3d,feature_filter:old.feature_filter,expressions:old.expressions,symbol_passes:old.symbol_passes,polygon_fills:old.polygon_fills,generalization:old.generalization,point_declutter:old.point_declutter,building_aggregation:old.building_aggregation,label:old.label,dash:old.dash,casing:old.casing?{...old.casing,width:Math.max(old.casing.width,next.width)}:old.casing,symbol:old.symbol,hatch:old.hatch,pattern:old.pattern,point_asset:old.point_asset,point_outline:old.point_outline,feature_fill:old.feature_fill,spatial_mask:old.spatial_mask,civil_symbols:old.civil_symbols,civil_symbols_monochrome:old.civil_symbols_monochrome,civil_symbols_fallback:old.civil_symbols_fallback,civil_symbols_historical:old.civil_symbols_historical,road_attributes:old.road_attributes,line_grade:old.line_grade,line_options:old.line_options,road_options:old.road_options,feature_zoom:old.feature_zoom};
}
// V2 stores portable templates once per browser origin and asset-dependent
// templates per project. One JSON write is atomic with respect to storage quota.
const TEMPLATE_STORE_KEY=STYLE_KEY+'.library.v2';
const portableTemplate=(t:Template)=>!t.style.spatial_mask&&!t.style.pattern&&!t.style.point_asset;
type TemplateStore={global:Template[];scoped:Record<string,Template[]>};
function parseTemplates(raw:unknown):Template[]{
 if(!Array.isArray(raw))return [];
 return raw.slice(0,100).flatMap(t=>{const style=normalizeStyle(t?.style);return style&&typeof t.name==='string'&&t.name.trim()?[{name:t.name.slice(0,80),style,...(['point','line','polygon','any'].includes(t.geometry)?{geometry:t.geometry}:{})}]:[]});
}
function storeTemplates():TemplateStore{
 const v=JSON.parse(localStorage.getItem(TEMPLATE_STORE_KEY)||'null');
 const scoped:Record<string,Template[]>=Object.create(null);
 if(v&&typeof v==='object'&&v.scoped&&typeof v.scoped==='object'&&!Array.isArray(v.scoped))for(const [k,val] of Object.entries(v.scoped))if(typeof k==='string'&&k.length<=100)scoped[k]=parseTemplates(val).filter(t=>!portableTemplate(t));
 return {global:parseTemplates(v?.global).filter(portableTemplate),scoped};
}
function scopedTemplates(store:TemplateStore,scope:string){
 if(Object.hasOwn(store.scoped,scope))return store.scoped[scope];
 return parseTemplates(JSON.parse(localStorage.getItem(STYLE_KEY+(scope?':'+scope:''))||'[]'));
}
export function readTemplates(scope=''):Template[]{try{
 const store=storeTemplates(),names=new Set<string>(),result:Template[]=[];
 for(const item of [...store.global,...scopedTemplates(store,scope)]){
  let name=item.name,i=2;
  while(names.has(name)){const end=' ('+i+++')';name=item.name.slice(0,80-end.length)+end;}names.add(name);result.push({...item,name});
 }
 return result;
 }catch{return [];}}
export function saveTemplates(t:Template[],scope=""){try{
 if(t.length>200||new Set(t.map(v=>v.name)).size!==t.length)return false;
 const store=storeTemplates(),global=t.filter(portableTemplate),scoped=t.filter(v=>!portableTemplate(v));
 if(global.length>100||scoped.length>100)return false;
 store.global=global;store.scoped[scope]=scoped;
 localStorage.setItem(TEMPLATE_STORE_KEY,JSON.stringify(store));return true;
 }catch{return false;}}
export function tileUrl(l:Layer,renderer:Renderer,absolute=false,prefix=""){const q=new URLSearchParams();if(renderer!=='auto')q.set('renderer',renderer);if(l.override)q.set('style',JSON.stringify(l.override));return (absolute?location.origin:'')+prefix+'/tiles/'+encodeURIComponent(l.id)+'/{z}/{x}/{y}.png'+(q.size?'?'+q:'');}
export function validBounds(b:unknown):b is Bounds{return Array.isArray(b)&&b.length===4&&b.every(v=>Number.isFinite(v)&&v>=-HALF&&v<=HALF)&&b[0]<b[2]&&b[1]<b[3];}
export function clampBounds(b:number[]):Bounds|null{const v=b.map(n=>clamp(n,-HALF,HALF));return validBounds(v)?v:null;}
export function tileRange(b:Bounds,z:number):TileRange{const n=2**z,span=WORLD/n;return {x_min:clamp(Math.floor((b[0]+HALF)/span),0,n-1),x_max:clamp(Math.ceil((b[2]+HALF)/span)-1,0,n-1),y_min:clamp(Math.floor((HALF-b[3])/span),0,n-1),y_max:clamp(Math.ceil((HALF-b[1])/span)-1,0,n-1)};}
export const tileCount=(t:TileRange)=>(t.x_max-t.x_min+1)*(t.y_max-t.y_min+1);
/** WMS server limits (src/wms.rs), distinct from the limits on ZIP layer groups.
 * Estimate the source resolution selected by the server, not a render promise. */
export const WMS_MAX_LAYERS=32,WMS_MAX_TILES=128,WMS_MAX_DIM=2048;
export type WmsLimits={max_dim:number;max_pixels:number;max_tiles:number;max_layer_tiles:number;max_layers:number;small_max_dim:number;small_max_layer_tiles:number;max_seconds:number;large_native_resolution:boolean};
export const WMS_LEGACY_LIMITS:WmsLimits={max_dim:WMS_MAX_DIM,max_pixels:WMS_MAX_DIM**2,max_tiles:WMS_MAX_TILES,max_layer_tiles:WMS_MAX_TILES,max_layers:WMS_MAX_LAYERS,small_max_dim:WMS_MAX_DIM,small_max_layer_tiles:WMS_MAX_TILES,max_seconds:0,large_native_resolution:false};
/** Only advertise large WMS when the corresponding scoped server advertises
 * its exact bounded capabilities; missing, disabled or malformed means legacy. */
export function parseWmsLimits(raw:unknown):WmsLimits|null{
 if(!raw||typeof raw!=='object'||Array.isArray(raw))return null;
 const v=raw as Record<string,unknown>,n=(x:unknown,a:number,b:number):x is number=>typeof x==='number'&&Number.isInteger(x)&&x>=a&&x<=b;
 if(v.available!==true||v.format!=='image/png'||v.large_native_resolution!==true||!Array.isArray(v.crs)||!v.crs.includes('EPSG:3857')||!Array.isArray(v.versions)||!v.versions.includes('1.1.1')||!n(v.max_dim,2048,10000)||!n(v.max_pixels,2048**2,100000000)||!n(v.max_tiles,128,4096)||!n(v.max_layer_tiles,128,65536)||!n(v.max_layers,1,32)||v.small_max_dim!==2048||!n(v.small_max_layer_tiles,1,128)||!n(v.max_seconds,1,1800))return null;
 return {max_dim:v.max_dim,max_pixels:v.max_pixels,max_tiles:v.max_tiles,max_layer_tiles:v.max_layer_tiles,max_layers:v.max_layers,small_max_dim:v.small_max_dim,small_max_layer_tiles:v.small_max_layer_tiles,max_seconds:v.max_seconds,large_native_resolution:true};
}
export function wmsSizeValid(width:number,height:number,limits:WmsLimits=WMS_LEGACY_LIMITS){
 return [width,height].every(v=>Number.isInteger(v)&&v>=1&&v<=limits.max_dim)&&width*height<=limits.max_pixels;
}
export type WmsPlan={zoom:number;requestedZoom:number;tiles:number;layerTiles:number;large?:true};
export function wmsPlan(b:Bounds|null,width:number,height:number,layerCount:number,limits:WmsLimits=WMS_LEGACY_LIMITS):WmsPlan|null{
 if(!validBounds(b)||!wmsSizeValid(width,height,limits)||!Number.isInteger(layerCount)||layerCount<1||layerCount>limits.max_layers)return null;
 const near=(v:number)=>Math.abs(v-Math.round(v))<=1e-8?Math.round(v):v;
 const resolution=Math.min((b[2]-b[0])/width,(b[3]-b[1])/height);
 const requestedZoom=clamp(Math.ceil(near(Math.log2(WORLD/(256*resolution)))),0,MAX_ZOOM);
 const large=Math.max(width,height)>limits.small_max_dim;
 if(large&&!limits.large_native_resolution)return null;
 for(let z=requestedZoom;z>=0;z--){
  const n=2**z,span=WORLD/n,margin=large?span/256:0;
  // Large native rendering requires a one-source-pixel margin for sampling.
  // Never lower its requested zoom: refuse a request beyond the work budget.
  const x0=clamp(Math.floor(near((Math.max(-HALF,b[0]-margin)+HALF)/span)),0,n-1),y0=clamp(Math.floor(near((HALF-Math.min(HALF,b[3]+margin))/span)),0,n-1);
  const x1=clamp(Math.max(x0,Math.ceil(near((Math.min(HALF,b[2]+margin)+HALF)/span))-1),0,n-1),y1=clamp(Math.max(y0,Math.ceil(near((HALF-Math.max(-HALF,b[1]-margin))/span))-1),0,n-1);
  const tiles=(x1-x0+1)*(y1-y0+1),layerTiles=tiles*layerCount;
  if(large)return tiles<=limits.max_tiles&&layerTiles<=limits.max_layer_tiles?{zoom:z,requestedZoom,tiles,layerTiles,large:true}:null;
  if(layerTiles<=limits.small_max_layer_tiles)return {zoom:z,requestedZoom,tiles,layerTiles};
 }
 return null;
}

/** Admission and deadline failures are expected bounded server behaviour. */
export function wmsFailureMessage(status:number,body:string){
 if(status===503)return 'Сервер занят отрисовкой карты. Дождитесь окончания загрузки и повторите скачивание.';
 if(status===504)return 'Истекло время отрисовки. Уменьшите область, размер PNG или число слоёв и повторите.';
 const error=body.match(/<ServiceException(?:\s[^>]*)?>([\s\S]*?)<\/ServiceException>/i)?.[1]?.replace(/<[^>]+>/g,' ').replace(/\s+/g,' ').trim()??body;
 return `HTTP ${status} · ${error.slice(0,180)}`;
}

export function exportPart(range:TileRange,layerCount:number,maxTiles:number,index:number){
 const nx=range.x_max-range.x_min+1,ny=range.y_max-range.y_min+1,budget=Math.floor(maxTiles/layerCount);
 if(!Number.isFinite(budget)||budget<1)throw Error('Лимит экспорта меньше числа слоёв');
 const w=Math.min(nx,budget,Math.max(1,Math.floor(Math.sqrt(budget)))),h=Math.min(ny,Math.max(1,Math.floor(budget/w))),columns=Math.ceil(nx/w),rows=Math.ceil(ny/h),parts=columns*rows;
 const i=clamp(Math.floor(index),0,parts-1),x=range.x_min+(i%columns)*w,y=range.y_min+Math.floor(i/columns)*h;
 return {parts,range:{x_min:x,x_max:Math.min(range.x_max,x+w-1),y_min:y,y_max:Math.min(range.y_max,y+h-1)}};
}
export function validCaps(raw:unknown):raw is ExportCaps{if(!raw||typeof raw!=='object')return false;const r=raw as ExportCaps;return r.format==='zip'&&[r.max_tiles,r.max_layers,r.max_bytes,r.max_seconds,r.max_concurrent].every(n=>Number.isSafeInteger(n)&&n>0)&&(r.max_shared_layers===undefined||Number.isSafeInteger(r.max_shared_layers)&&r.max_shared_layers>0&&r.max_shared_layers<=32);}
export function download(blob:Blob,name:string){const url=URL.createObjectURL(blob),a=document.createElement('a');a.href=url;a.download=name;document.body.appendChild(a);a.click();a.remove();setTimeout(()=>URL.revokeObjectURL(url),2000);}
