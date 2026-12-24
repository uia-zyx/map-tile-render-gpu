import {describe,it,expect} from 'vitest';
import {mergeProjectLayers,projectTree,projectMetadataRef} from './projectDomain';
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
 it('binds only the selected active project leaf and keeps inherited filter provenance',()=>{
  const base:Layer={id:'same',title:'Leaf',kind:'postgis',style,override:null,visible:true,opacity:1,min_zoom:0,max_zoom:22,source_id:'city',table_id:'roads'};
  const groupFilter={op:'eq',column:'id',value:'group'},leafFilter={op:'ne',column:'id',value:'leaf'};
  const d:ProjectDraft={title:'p',sources:[{id:'alias',kind:'catalog',source_id:'city',table_id:'roads'}],nodes:[{kind:'group',id:'g',title:'Group',filter:groupFilter,children:[{kind:'group',id:'nested',title:'Nested',children:[{kind:'layer',id:'same',title:'Leaf',source_id:'alias',filter:leafFilter,style,visible:true,opacity:1,min_zoom:0,max_zoom:22}]}]}]};
  expect(projectMetadataRef(d,base)).toEqual({source_id:'city',table_id:'roads',filters:[{title:'Group',filter:groupFilter},{title:'Leaf',filter:leafFilter}],configured:false});
  expect(projectMetadataRef(d,{...base,table_id:'other'})).toBeNull();
  expect(projectMetadataRef(d,{...base,id:'other'})).toBeNull();
  expect(projectMetadataRef(d,{...base,source_id:undefined})).toBeNull();
  expect(projectMetadataRef(null,base)).toBeNull();
  expect(projectMetadataRef({...d,sources:[{id:'alias',kind:'asset',path:'data/local.geojson'}]},base)).toBeNull();
  expect(projectMetadataRef({...d,sources:[{id:'alias',kind:'configured',layer_id:'operator'}]},base)?.configured).toBe(true);
 });

});
