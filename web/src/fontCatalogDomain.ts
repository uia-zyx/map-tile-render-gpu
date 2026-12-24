import type {FontFace} from './types';
import {fontKey,normalizeFont} from './domain';
const names:Record<FontFace['font_family'],string>={
 dejavu_sans:'DejaVu Sans',dejavu_serif:'DejaVu Serif',liberation_sans:'Liberation Sans',
 liberation_serif:'Liberation Serif',noto_sans:'Noto Sans',dejavu_sans_condensed:'DejaVu Sans Condensed',
 dejavu_serif_condensed:'DejaVu Serif Condensed',dejavu_sans_mono:'DejaVu Sans Mono',liberation_mono:'Liberation Mono',noto_serif:'Noto Serif'
};
export const categoryLabels={sans:'Без засечек',serif:'С засечками',condensed:'Узкий',mono:'Моноширинный'} as const;
export type FontCategory=keyof typeof categoryLabels;
export type FontCatalogEntry={face:FontFace;family_name:string;category:FontCategory;package:string;license:string;scripts:['Latn','Cyrl']};
export function fontDisplayName(f:FontFace){return names[f.font_family]+' · '+(f.font_weight==='bold'?'Полужирный':'Обычный')+(f.font_slant==='italic'?' · Курсив':'');}
export function normalizeFontCatalog(value:unknown,available:FontFace[]):FontCatalogEntry[]{
 if(!Array.isArray(value))return [];
 const allowed=new Set(available.map(fontKey)),seen=new Set<string>();const entries:FontCatalogEntry[]=[];
 const text=(v:unknown):v is string=>typeof v==='string'&&v.length>0&&v.length<=160;
 for(const raw of value.slice(0,40)){
  if(!raw||typeof raw!=='object')continue;
  const e=raw as Record<string,unknown>,face=normalizeFont(e.face,false);if(!face)continue;
  const key=fontKey(face);
  if(!allowed.has(key)||seen.has(key)||e.family_name!==names[face.font_family]||typeof e.category!=='string'||!Object.hasOwn(categoryLabels,e.category)||!text(e.package)||!text(e.license)||!Array.isArray(e.scripts)||e.scripts.length!==2||!e.scripts.includes('Latn')||!e.scripts.includes('Cyrl'))continue;
  seen.add(key);entries.push({face,family_name:names[face.font_family],category:e.category as FontCategory,package:e.package,license:e.license,scripts:['Latn','Cyrl']});
 }
 return entries;
}
export function filterFontCatalog(entries:FontCatalogEntry[],query:string,category:FontCategory|'all',weight:FontFace['font_weight']|'all',slant:FontFace['font_slant']|'all'){
 const tokens=query.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean);
 return entries.filter(e=>{
  if(category!=='all'&&e.category!==category||weight!=='all'&&e.face.font_weight!==weight||slant!=='all'&&e.face.font_slant!==slant)return false;
  const words=[fontDisplayName(e.face),categoryLabels[e.category],e.face.font_weight,e.face.font_slant,'Latin Cyrillic Латиница Кириллица',e.license,e.package].join(' ').toLocaleLowerCase();
  return tokens.every(t=>words.includes(t));
 });
}
export function fontPreviewUrl(face:FontFace){return '/fonts/preview?'+new URLSearchParams(face).toString();}
