/** Original source-independent catalog of cartographic appearance recipes.
 * Only lightweight descriptors survive indexing; native Style is materialized by page. */
import type {Rgba,Style,SymbolShape} from '../types';
import {catalogTemplates,templateCategories,type TemplateCategory} from './styleTemplateCatalog';
import type {TemplatePreset,TemplateGeometry} from './styleTemplateDomain';

type Palette={id:string;ru:string;en:string;h:number;s:number;l:number;paper:string};
export const variantPalettes:readonly Palette[]=[
 {id:'paper',ru:'Бумага',en:'Paper',h:0,s:.82,l:.08,paper:'#f5f1e7'},
 {id:'atlas',ru:'Атлас',en:'Atlas',h:8,s:1.04,l:.01,paper:'#f3f5ef'},
 {id:'terrain',ru:'Рельеф',en:'Terrain',h:-12,s:.88,l:-.05,paper:'#efe9db'},
 {id:'survey',ru:'Съёмка',en:'Survey',h:20,s:.72,l:.02,paper:'#f8f6f1'},
 {id:'dusk',ru:'Сумерки',en:'Dusk',h:19,s:.78,l:-.16,paper:'#353b43'},
 {id:'night',ru:'Ночь',en:'Night',h:-8,s:.66,l:-.26,paper:'#282f39'},
 {id:'navy',ru:'Синий атлас',en:'Navy atlas',h:38,s:.85,l:-.18,paper:'#2a3545'},
 {id:'coastal',ru:'Побережье',en:'Coastal',h:28,s:.87,l:.08,paper:'#f0f7f5'},
 {id:'desert',ru:'Пустыня',en:'Desert',h:-32,s:.78,l:.08,paper:'#f3e8cd'},
 {id:'winter',ru:'Зима',en:'Winter',h:17,s:.50,l:.20,paper:'#f6f8fa'},
 {id:'spring',ru:'Весна',en:'Spring',h:-15,s:1.22,l:.12,paper:'#f5f7e9'},
 {id:'autumn',ru:'Осень',en:'Autumn',h:-40,s:1.16,l:-.04,paper:'#f5eadc'},
 {id:'muted',ru:'Приглушённая',en:'Muted',h:5,s:.42,l:.03,paper:'#f1efed'},
 {id:'contrast',ru:'Контраст',en:'High contrast',h:0,s:1.30,l:-.12,paper:'#f9f8f5'},
 {id:'ink',ru:'Тушь',en:'Ink',h:12,s:.10,l:-.13,paper:'#f8f4ec'},
 {id:'sepia',ru:'Сепия',en:'Sepia',h:-24,s:.37,l:.04,paper:'#eee4d0'},
 {id:'pastel',ru:'Пастель',en:'Pastel',h:15,s:.60,l:.26,paper:'#fcf8f3'},
 {id:'urban',ru:'Город',en:'Urban',h:45,s:.50,l:-.04,paper:'#eaeef0'},
 {id:'scientific',ru:'Научная',en:'Scientific',h:65,s:1.08,l:-.02,paper:'#f8f9fa'},
 {id:'earth',ru:'Земля',en:'Earth',h:-55,s:.68,l:-.08,paper:'#ece7d9'},
];
const shapes:SymbolShape[]=['circle','square','diamond','triangle'];
const shapeRu=['Круг','Квадрат','Ромб','Треугольник'],shapeEn=['Circle','Square','Diamond','Triangle'];
const weightRu=['Тонкий','Обычный','Средний','Широкий'],weightEn=['Fine','Regular','Medium','Wide'];
const lineRu=['Сплошной','Штрих','Точки','Длинный штрих'],lineEn=['Solid','Dash','Dots','Long dash'];
const areaRu=['Мягкая','Заливка','Контур','Узор'],areaEn=['Soft','Solid','Outline','Hatch'];
const weights=[.65,.90,1.18,1.5];
const cap=(x:number,min=0,max=1)=>Math.max(min,Math.min(max,x));
const rounded=(x:number)=>Math.round(x*100)/100;
function tone(c:Rgba,p:Palette):Rgba{
 const [r,g,b,a]=c,max=Math.max(r,g,b),min=Math.min(r,g,b),d=max-min,l=(max+min)/2;
 let h=0,s=0;
 if(d){s=d/(1-Math.abs(2*l-1)); h=max===r?(g-b)/d:max===g?(b-r)/d+2:(r-g)/d+4;h*=60;}
 const hue=((h+p.h)%360+360)%360,light=cap(l+p.l*(.55+.45*Math.sin(Math.PI*l))),sat=cap(s*p.s);
 const chroma=(1-Math.abs(2*light-1))*sat,x=chroma*(1-Math.abs((hue/60)%2-1)),m=light-chroma/2;
 const v=hue<60?[chroma,x,0]:hue<120?[x,chroma,0]:hue<180?[0,chroma,x]:hue<240?[0,x,chroma]:hue<300?[x,0,chroma]:[chroma,0,x];
 return [Math.round(cap(v[0]+m)*255)/255,Math.round(cap(v[1]+m)*255)/255,Math.round(cap(v[2]+m)*255)/255,a];
}
function paintFor(recipe:TemplatePreset,p:Palette,tech:number):Style{
 const s=recipe.style,k=tech%4,w=Math.floor(tech/4),scale=weights[w];
 const out:Style={fill:tone(s.fill,p),stroke:tone(s.stroke,p),point:tone(s.point,p),width:rounded(Math.max(.45,s.width*scale)),radius:rounded(Math.max(2,s.radius*scale)),generalize:true};
 if(recipe.geometry==='point'){
  out.symbol={shape:shapes[k],anchor:'center'};
 }else if(recipe.geometry==='line'){
  if(s.casing)out.casing={color:tone(s.casing.color,p),width:rounded(Math.max(out.width+.5,s.casing.width*scale))};
  if(k===1)out.dash=[rounded(4.5*scale),rounded(3*scale)];
  if(k===2)out.dash=[rounded(1.2*scale),rounded(2.4*scale)];
  if(k===3)out.dash=[rounded(9*scale),rounded(4*scale)];
 }else if(recipe.geometry==='polygon'){
  const alpha=k===0?.34:k===1?.92:k===2?0:.63;
  out.fill=[out.fill[0],out.fill[1],out.fill[2],alpha];
  if(k===3){
   const angles=[30,45,75,90],spacing=[5,7,9,12];
   out.hatch={color:tone(s.hatch?.color??s.stroke,p),spacing:spacing[w],width:.85,angle:angles[w]};
  }
 }
 return out;
}
/** Only visual fields which actually apply to the recipe geometry enter deduplication. */
export function visualPaintKey(s:Style,g:TemplateGeometry):string{
 if(g==='point')return JSON.stringify([g,s.point,s.radius,s.symbol?.shape??'circle',s.point_outline??null]);
 if(g==='line')return JSON.stringify([g,s.stroke,s.width,s.dash??null,s.casing??null]);
 return JSON.stringify([g,s.fill[3]===0?0:s.fill,s.stroke,s.width,s.hatch??null]);
}
const text=(s:string)=>s.toLocaleLowerCase().replace(/ё/g,'е');
export type TemplateVariant={id:string;recipe:number;palette:number;tech:number;geometry:TemplateGeometry;category:TemplateCategory;ru:string;en:string;search:string;paper:string;symbol:boolean;dash:boolean;casing:boolean;hatch:boolean};
// A known geometry never pays to index unrelated symbol families on first open.
// The visual key includes geometry, so deduplication remains exact across all families.
const indexes=new Map<TemplateGeometry,readonly TemplateVariant[]>();
let cached:readonly TemplateVariant[]|undefined;
function geometryIndex(geometry:Exclude<TemplateGeometry,'any'>):readonly TemplateVariant[]{
 const existing=indexes.get(geometry);if(existing)return existing;
 const used=new Set<string>(catalogTemplates.filter(x=>x.geometry===geometry).map(x=>visualPaintKey(x.style,x.geometry)));
 const list:TemplateVariant[]=[];
 for(let i=0;i<catalogTemplates.length;i++){const recipe=catalogTemplates[i];if(recipe.geometry!==geometry)continue;
  for(let pi=0;pi<variantPalettes.length;pi++){const palette=variantPalettes[pi];
   for(let tech=0;tech<16;tech++){
    const style=paintFor(recipe,palette,tech),key=visualPaintKey(style,recipe.geometry);if(used.has(key))continue;used.add(key);
    const k=tech%4,w=Math.floor(tech/4),ruTech=(recipe.geometry==='point'?shapeRu:recipe.geometry==='line'?lineRu:areaRu)[k],enTech=(recipe.geometry==='point'?shapeEn:recipe.geometry==='line'?lineEn:areaEn)[k];
    const ru=recipe.name+' · '+palette.ru+' · '+ruTech+' '+weightRu[w],en=(recipe.englishName??recipe.name)+' · '+palette.en+' · '+enTech+' '+weightEn[w];
    const id='variant-'+recipe.id+'-'+palette.id+'-'+tech;
    list.push({id,recipe:i,palette:pi,tech,ru,en,geometry:recipe.geometry,category:recipe.category,paper:palette.paper,search:text([ru,en,id,templateCategories[recipe.category],recipe.category,recipe.geometry].join(' ')),symbol:!!style.symbol,dash:!!style.dash,casing:!!style.casing,hatch:!!style.hatch});
   }
  }
 }
 const frozen=Object.freeze(list);indexes.set(geometry,frozen);return frozen;
}
export function getTemplateVariants():readonly TemplateVariant[]{
 if(cached)return cached;
 cached=Object.freeze((['point','line','polygon'] as const).flatMap(geometryIndex).sort((a,b)=>a.recipe-b.recipe||a.palette-b.palette||a.tech-b.tech));
 return cached;
}
export function materializeTemplateVariant(v:TemplateVariant):TemplatePreset{
 const recipe=catalogTemplates[v.recipe],p=variantPalettes[v.palette];
 return {id:v.id,name:v.ru,englishName:v.en,description:recipe.description,category:v.category,geometry:v.geometry,style:paintFor(recipe,p,v.tech)};
}
export type VariantFilter={geometry:TemplateGeometry;category:TemplateCategory|'all';palette:string;query:string;capabilities:{symbol:boolean;dash:boolean;casing:boolean;hatch:boolean}};
export function filterTemplateVariants(options:VariantFilter):TemplateVariant[]{
 const words=text(options.query.trim()).split(/\s+/).filter(Boolean);
 const index=options.geometry==='any'?getTemplateVariants():geometryIndex(options.geometry);
 return index.filter(v=>(options.category==='all'||options.category===v.category)
  &&(options.palette==='all'||variantPalettes[v.palette].id===options.palette)&&(!v.symbol||options.capabilities.symbol)&&(!v.dash||options.capabilities.dash)
  &&(!v.casing||options.capabilities.casing)&&(!v.hatch||options.capabilities.hatch)&&words.every(w=>v.search.includes(w)));
}
