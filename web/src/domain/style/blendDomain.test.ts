import {describe,it,expect} from 'vitest';
import {blendChoices,normalizeBlendMode,isBlendMode} from './blendDomain';
import {normalizeLayers,normalizeStyle} from '..';
import {mergeProjectLayers} from '../project/projectDomain';
import type {ProjectDraft,Layer} from '../types';
describe('generic layer composition',()=>{
 it('exposes all source-over blend modes and rejects unknown values',()=>{
  expect(blendChoices.map(x=>x.value)).toEqual(['normal', 'multiply', 'screen', 'overlay', 'soft-light', 'darken', 'lighten', 'color-dodge', 'color-burn', 'hard-light', 'difference', 'exclusion', 'hue', 'saturation', 'color', 'luminosity']);
  expect(normalizeBlendMode('unknown')).toBe('normal');
  expect(isBlendMode('soft-light')).toBe(true);
  expect(isBlendMode(null)).toBe(false);
 });
 it('loads persisted blend and preserves a draft separate from the server value',()=>{
  const server=[{id:'shade',title:'Relief',kind:'hillshade',opacity:.8,blend_mode:'multiply'}];
  const initial=normalizeLayers(server,[]);expect(initial[0]).toMatchObject({blend_mode:'multiply',serverBlendMode:'multiply'});
  const next=normalizeLayers(server,[{...initial[0],blend_mode:'soft-light'}]);expect(next[0]).toMatchObject({blend_mode:'soft-light',serverBlendMode:'multiply'});
  expect(normalizeLayers([{id:'v',title:'Vector'}],[])[0]).toMatchObject({blend_mode:'normal',serverBlendMode:'normal'});
 });
 it('saves mix controls for raster, vector and hillshade without changing sources',()=>{
  const nodes= ['vector','raster','hillshade'].map(id=>({kind:'layer' as const,id,title:id,source_id:id,style:normalizeStyle({})!,visible:true,opacity:1,min_zoom:0,max_zoom:22}));
  const draft:ProjectDraft={title:'p',nodes,sources:nodes.map(n=>({kind:'configured',id:n.id,layer_id:n.id}))};
  const layers=nodes.map(n=>({id:n.id,title:n.title,kind:n.id,visible:true,opacity:.5,blend_mode:'overlay',min_zoom:0,max_zoom:22,style:n.style,override:null} as Layer));
  const result=mergeProjectLayers(draft,layers);
  expect(result.sources).toEqual(draft.sources);
  expect(result.nodes.map(n=>n.kind==='layer'?[n.blend_mode,n.opacity]:null)).toEqual([['overlay',.5],['overlay',.5],['overlay',.5]]);
 });
});
