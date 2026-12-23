import {describe,it,expect} from 'vitest';
import {mergeProjectLayers,projectTree} from './projectDomain';
import {normalizeStyle,tileUrl} from './domain';
import type {ProjectDraft,Layer} from './types';
describe('project isolated UI',()=>{
 const style=normalizeStyle({})!;
 it('preserves filters/source aliases while saving active styles and group ordering',()=>{
  const d:ProjectDraft={title:'p',sources:[{id:'src',kind:'configured',layer_id:'old'}],nodes:[{kind:'group',id:'g',title:'G',filter:{op:'eq',column:'x',value:1},children:[{kind:'layer',id:'a',title:'A',source_id:'src',style,visible:true,opacity:1,min_zoom:0,max_zoom:20}]}]};
  const l:Layer={id:'a',title:'A',kind:'vector',style,override:{...style,width:5},visible:false,opacity:.2,min_zoom:0,max_zoom:20};
  const next=mergeProjectLayers(d,[l]);
  expect(next.sources).toEqual(d.sources);
  expect(next.nodes[0]).toMatchObject({filter:{op:'eq',column:'x',value:1},children:[{source_id:'src',style:{width:5},visible:false,opacity:.2}]});
  expect(projectTree(next.nodes)).toMatchObject([{kind:'group',children:[{kind:'layer',layer_id:'a'}]}]);
  expect(tileUrl(l,'auto',false,'/api/projects/one')).toContain('/api/projects/one/tiles/a/');
  expect(tileUrl(l,'auto',false,'/api/projects/two')).toContain('/api/projects/two/tiles/a/');
 });
});
