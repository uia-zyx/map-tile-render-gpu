import {normalizeStyle} from './domain';
import type {ProjectDraft,ProjectNode,ProjectStyleDefinition,ProjectPalette,Style,Rgba} from './types';
type Leaf=Extract<ProjectNode,{kind:'layer'}>;
export const STYLE_LIBRARY_LIMIT=64,PALETTE_LIMIT=32,PALETTE_COLOR_LIMIT=32;
const validId=(id:string)=>/^[a-zA-Z0-9_-]{1,80}$/.test(id);
export function validResourceTitle(title:string){return !!title.trim()&&new TextEncoder().encode(title).length<=256&&!/[\u0000-\u001f\u007f-\u009f]/.test(title);}
export const validPaletteColor=(v:unknown):v is Rgba=>Array.isArray(v)&&v.length===4&&v.every(n=>typeof n==='number'&&Number.isFinite(n)&&n>=0&&n<=1);
function titleId(id:string,title:string){if(!validId(id)||!validResourceTitle(title))throw Error('Проверьте название и идентификатор.');}
function styleValue(style:Style){if(style.spatial_mask)throw Error('Общий стиль не поддерживает пространственную маску. Сначала отвяжите слой.');const clean=normalizeStyle(style);if(!clean)throw Error('Проверьте значения стиля');return structuredClone(clean);}
export function projectLeaf(nodes:ProjectNode[],id:string):Leaf|undefined{
 for(const n of nodes){if(n.kind==='layer'&&n.id===id)return n;if(n.kind==='group'){const hit=projectLeaf(n.children,id);if(hit)return hit;}}
}
function mapLeaves(nodes:ProjectNode[],fn:(n:Leaf)=>Leaf):ProjectNode[]{return nodes.map(n=>n.kind==='group'?{...n,children:mapLeaves(n.children,fn)}:fn(n));}
export function sharedStyle(draft:ProjectDraft,layerId:string):ProjectStyleDefinition|undefined{
 const id=projectLeaf(draft.nodes,layerId)?.style_ref;return draft.style_library?.find(s=>s.id===id);
}
export function linkedLayerIds(draft:ProjectDraft,styleId:string):string[]{
 const ids:string[]=[];function visit(nodes:ProjectNode[]){nodes.forEach(n=>{if(n.kind==='group')visit(n.children);else if(n.style_ref===styleId)ids.push(n.id);});}visit(draft.nodes);return ids;
}
function definition(draft:ProjectDraft,id:string){const s=draft.style_library?.find(s=>s.id===id);if(!s)throw Error('Общий стиль не найден в этом проекте.');return s;}
function layer(draft:ProjectDraft,id:string){const n=projectLeaf(draft.nodes,id);if(!n)throw Error('Слой не найден в проекте.');return n;}
export function createSharedStyle(draft:ProjectDraft,id:string,title:string,style:Style):ProjectDraft{
 titleId(id,title);const list=draft.style_library??[];if(list.length>=STYLE_LIBRARY_LIMIT||list.some(s=>s.id===id))throw Error('Лимит или повторный идентификатор общего стиля.');
 return {...draft,style_library:[...list,{id,title:title.trim(),style:styleValue(style)}]};
}
export function renameSharedStyle(draft:ProjectDraft,id:string,title:string):ProjectDraft{
 titleId(id,title);definition(draft,id);return {...draft,style_library:draft.style_library!.map(s=>s.id===id?{...s,title:title.trim()}:s)};
}
/** Link replaces the current leaf paint with an exact copy of the definition. */
export function linkLayerStyle(draft:ProjectDraft,layerId:string,styleId:string):ProjectDraft{
 layer(draft,layerId);const s=definition(draft,styleId);
 return {...draft,nodes:mapLeaves(draft.nodes,n=>n.id===layerId?{...n,style_ref:styleId,style:structuredClone(s.style)}:n)};
}
/** Explicitly change the definition and all linked snapshots in one document. */
export function updateSharedStyle(draft:ProjectDraft,id:string,style:Style):ProjectDraft{
 definition(draft,id);const clean=styleValue(style);
 return {...draft,style_library:draft.style_library!.map(s=>s.id===id?{...s,style:clean}:s),nodes:mapLeaves(draft.nodes,n=>n.style_ref===id?{...n,style:structuredClone(clean)}:n)};
}
/** Disconnect keeps a copy of the effective style; no source or library asset changes. */
export function disconnectLayerStyle(draft:ProjectDraft,layerId:string):ProjectDraft{
 const n=layer(draft,layerId);if(!n.style_ref)return draft;const s=definition(draft,n.style_ref);
 return {...draft,nodes:mapLeaves(draft.nodes,item=>{if(item.id!==layerId)return item;const {style_ref:_,...leaf}=item;return {...leaf,style:structuredClone(s.style)};})};
}
export function deleteSharedStyle(draft:ProjectDraft,id:string):ProjectDraft{
 definition(draft,id);if(linkedLayerIds(draft,id).length)throw Error('Сначала отвяжите все слои от этого стиля.');
 return {...draft,style_library:draft.style_library!.filter(s=>s.id!==id)};
}
export function saveProjectPalette(draft:ProjectDraft,palette:ProjectPalette):ProjectDraft{
 titleId(palette.id,palette.title);
 if(!Array.isArray(palette.colors)||!palette.colors.length||palette.colors.length>PALETTE_COLOR_LIMIT||!palette.colors.every(validPaletteColor))throw Error('Палитра должна содержать от 1 до 32 корректных цветов.');
 const list=draft.palettes??[],index=list.findIndex(p=>p.id===palette.id);
 if(index<0&&list.length>=PALETTE_LIMIT)throw Error('Достигнут лимит палитр проекта.');
 const value={id:palette.id,title:palette.title.trim(),colors:structuredClone(palette.colors)};
 return {...draft,palettes:index<0?[...list,value]:list.map((p,i)=>i===index?value:p)};
}
export function deleteProjectPalette(draft:ProjectDraft,id:string):ProjectDraft{
 if(!draft.palettes?.some(p=>p.id===id))throw Error('Палитра не найдена в этом проекте.');
 return {...draft,palettes:draft.palettes.filter(p=>p.id!==id)};
}
export type PaletteProperty='fill'|'stroke'|'point';
/** A swatch is copied only to the chosen base color; it is not a live link. */
export function applyPaletteSwatch(style:Style,p:PaletteProperty,color:Rgba):Style{
 if(!validPaletteColor(color)||style.expressions?.[p])throw Error('Для этого свойства используется выражение.');
 return {...style,[p]:structuredClone(color)};
}
