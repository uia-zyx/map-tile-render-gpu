import {describe,it,expect} from 'vitest';
import {defaultLineOptions,normalizeStyle,mergeBasicStyle} from './domain';
import type {Style,SymbolStyle} from './types';
const base:Style={fill:[0,0,0,0],stroke:[0,0,0,1],point:[0,0,0,0],width:3,radius:0,generalize:false};
const symbol:SymbolStyle={shape:'circle',anchor:'center',components:[{shape:'square',radius:12,color:[1,0,0,1],offset:[0,0],angle:45},{shape:'circle',radius:4,color:[0,0,1,.5],offset:[8,-2],angle:0}]};
describe('ordered geometric point components and dash phase',()=>{
 it('roundtrips components and offsets and preserves them through ordinary basic style changes',()=>{
  const s=normalizeStyle({...base,symbol})!;
  expect(s.symbol).toEqual(symbol);expect(mergeBasicStyle(s,{...base,width:5}).symbol).toEqual(symbol);
  expect(normalizeStyle({...base,symbol:{shape:'square',anchor:'bottom'}})?.symbol).toEqual({shape:'square',anchor:'bottom'});
  expect(normalizeStyle({...base,symbol:{...symbol,components:[...symbol.components!,{...symbol.components![0],offset:[33,0]}]}})).toBeNull();
  expect(normalizeStyle({...base,symbol,point_outline:{color:[1,1,1,1],width:1}})).toBeNull();
  expect(normalizeStyle({...base,symbol:{...symbol,components:Array(9).fill(symbol.components![0])}})).toBeNull();
 });
 it('roundtrips bounded alternating dash patterns, rejects odd count, road modes and legacy dash conflicts',()=>{
  const line_options={...defaultLineOptions,dash_pattern:{segments:[8,4,2,6],offset:-7}};
  expect(normalizeStyle({...base,line_options})?.line_options).toEqual(line_options);
  expect(normalizeStyle({...base,line_options,dash:[8,4]})).toBeNull();
  expect(normalizeStyle({...base,line_options,road_attributes:true})).toBeNull();
  expect(normalizeStyle({...base,line_options:{...line_options,dash_pattern:{segments:[8,4,2],offset:0}}})).toBeNull();
  expect(normalizeStyle({...base,line_options:{...line_options,dash_pattern:{segments:[0,4],offset:0}}})).toBeNull();
  expect(normalizeStyle({...base,line_options:{...line_options,dash_pattern:{segments:[2,4],offset:2049}}})).toBeNull();
 });
});
