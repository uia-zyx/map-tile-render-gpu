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
