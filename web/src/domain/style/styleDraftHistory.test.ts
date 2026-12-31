import {describe,it,expect} from 'vitest';
import {styleDraftReducer,styleHistory} from './styleDraftHistory';
import type {Style} from '../types';
const base:Style={fill:[.1,.2,.3,1],stroke:[0,0,0,1],width:1,point:[0,0,0,0],radius:0,generalize:false,casing:{color:[1,1,1,1],width:2}};
describe('local style draft undo/redo',()=>{
 it('restores typed full snapshots, including auto-corrected casing and pass definitions',()=>{
  let h=styleHistory(base);
  h=styleDraftReducer(h,{kind:'change',change:{width:12}});expect(h.present?.casing?.width).toBe(12);
  h=styleDraftReducer(h,{kind:'undo'});expect(h.present).toEqual(base);
  h=styleDraftReducer(h,{kind:'redo'});expect(h.present?.width).toBe(12);
  h=styleDraftReducer(h,{kind:'undo'});h=styleDraftReducer(h,{kind:'change',change:{width:4}});expect(h.future).toEqual([]);
  expect(styleDraftReducer(h,{kind:'reset',style:base})).toEqual(styleHistory(base));
 });
 it('bounds local history and ignores equal edits',()=>{
  let h=styleHistory(base);expect(styleDraftReducer(h,{kind:'change',change:{width:1}})).toBe(h);
  for(let i=0;i<60;i++)h=styleDraftReducer(h,{kind:'change',change:{radius:i}});
  expect(h.past.length).toBe(32);
 });
});


it('keeps 3D extensions when applying a plain 2D template, but honors an explicit 3D replacement',()=>{
 const scene3d={role:'building' as const,fixed_height_m:25,fallback_height_m:10,height_field:'height',levels_field:'building:levels',level_height_m:3.2};
 const state=styleHistory({...base,scene3d});const changed=styleDraftReducer(state,{kind:'replace',style:{...base,width:3}});
 expect(changed.present?.scene3d).toEqual(scene3d);expect(changed.present?.width).toBe(3);
 expect(styleDraftReducer(changed,{kind:'replace',style:{...base,scene3d:null}}).present?.scene3d).toBeNull();
});
