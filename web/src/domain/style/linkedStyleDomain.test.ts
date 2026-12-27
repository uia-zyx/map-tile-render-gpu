import {describe,it,expect} from 'vitest';
import {normalizeStyle} from '..';
import {createSharedStyle,linkLayerStyle,updateSharedStyle,disconnectLayerStyle,deleteSharedStyle,renameSharedStyle,linkedLayerIds,projectLeaf,sharedStyle,saveProjectPalette,deleteProjectPalette,applyPaletteSwatch} from './linkedStyleDomain';
import {duplicateNode} from '../project/projectEditDomain';
import type {ProjectDraft,ProjectNode,Rgba} from '../types';
const baseStyle=normalizeStyle({fill:[0,0,0,0],point:[0,0,1,1],stroke:[0,0,0,1],width:1,radius:5,generalize:false})!;
const leaf=(id:string):ProjectNode=>({kind:'layer',id,title:id,source_id:'src',style:structuredClone(baseStyle),visible:true,opacity:1,min_zoom:0,max_zoom:22});
const base:ProjectDraft={title:'Project',sources:[{kind:'asset',id:'src',path:'data/example.geojson'}],nodes:[leaf('one'),{kind:'group',id:'group',title:'Group',children:[leaf('two'),leaf('three')]}]};
const red:Rgba=[1,0,0,1];const updated={...baseStyle,point:red};
function linked(){return linkLayerStyle(linkLayerStyle(createSharedStyle(base,'common','Common',baseStyle),'one','common'),'two','common');}
describe('project-scoped named styles and palettes',()=>{
 it('changes only explicit links in nested groups and keeps independent sources intact',()=>{
  const d=linked(),next=updateSharedStyle(d,'common',updated);
  expect(linkedLayerIds(next,'common')).toEqual(['one','two']);
  expect(projectLeaf(next.nodes,'one')?.style.point).toEqual(red);
  expect(projectLeaf(next.nodes,'two')?.style).toEqual(sharedStyle(next,'one')?.style);
  expect(projectLeaf(next.nodes,'three')?.style).toEqual(baseStyle);
  expect(next.sources).toBe(base.sources);expect(projectLeaf(d.nodes,'one')?.style.point).toEqual(baseStyle.point);
  expect(renameSharedStyle(next,'common','Renamed').style_library?.[0].title).toBe('Renamed');
 });
 it('disconnect and duplicate keep copies; active definitions cannot be deleted',()=>{
  const d=updateSharedStyle(linked(),'common',updated), detached=disconnectLayerStyle(d,'two');
  expect(projectLeaf(detached.nodes,'two')?.style_ref).toBeUndefined();
  expect(projectLeaf(detached.nodes,'two')?.style.point).toEqual(red);
  expect(()=>deleteSharedStyle(detached,'common')).toThrow();
  expect(projectLeaf(duplicateNode(d.nodes,'one')!.nodes,'one-copy')?.style_ref).toBeUndefined();
  const removed=deleteSharedStyle(disconnectLayerStyle(detached,'one'),'common');
  expect(removed.style_library).toEqual([]);expect(projectLeaf(removed.nodes,'one')?.style.point).toEqual(red);
 });
 it('rejects unknown project definitions, duplicates, unsafe layer masks and invalid resource names',()=>{
  expect(()=>linkLayerStyle(base,'one','common')).toThrow();
  expect(()=>createSharedStyle(linked(),'common','Other',baseStyle)).toThrow();
  expect(()=>createSharedStyle(base,'../escape','Other',baseStyle)).toThrow();
  expect(()=>createSharedStyle(base,'mask','Mask',{...baseStyle,spatial_mask:{sources:[{layer_id:'two',operation:'include',buffer_m:0,min_zoom:0,max_zoom:22}],invert:false}})).toThrow();
  expect(()=>createSharedStyle(base,'name',' '.repeat(3),baseStyle)).toThrow();
 });
 it('palettes are isolated collections and deliberate alpha-preserving copies',()=>{
  const c:Rgba=[.2,.3,.4,.5],p=saveProjectPalette(base,{id:'palette',title:'Colors',colors:[c]});
  expect(p.nodes).toBe(base.nodes);expect(p.palettes?.[0].colors[0]).toEqual(c);
  const picked=applyPaletteSwatch(baseStyle,'point',c);expect(picked.point).toEqual(c);expect(baseStyle.point).not.toEqual(c);
  expect(deleteProjectPalette(p,'palette').nodes).toBe(base.nodes);
  expect(()=>saveProjectPalette(base,{id:'bad',title:'Bad',colors:[[2,0,0,1]]})).toThrow();
  expect(()=>saveProjectPalette(base,{id:'bad',title:'Bad',colors:Array(33).fill(c)})).toThrow();
  expect(()=>applyPaletteSwatch({...baseStyle,expressions:{point:{op:'literal',value:red}}},'point',c)).toThrow();
 });
});
