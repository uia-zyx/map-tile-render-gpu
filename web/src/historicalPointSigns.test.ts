import {describe,it,expect} from 'vitest';
import {normalizeStyle,mergeBasicStyle} from './domain';
import type {Style} from './types';
const base:Style={fill:[0,0,0,0],stroke:[0,0,0,0],point:[0,0,0,0],width:0,radius:0,generalize:false};
describe('explicit compact geometric sign profile',()=>{
 it('persists strict automatic mode and preserves it when basic paint changes',()=>{
  const marked={...base,civil_symbols:true,civil_symbols_monochrome:true,civil_symbols_historical:true,point_outline:{color:[1,1,1,1] as [number,number,number,number],width:.8}};
  const s=normalizeStyle(marked)!;expect(s.civil_symbols_historical).toBe(true);
  expect(mergeBasicStyle(s,base).civil_symbols_historical).toBe(true);
  expect(normalizeStyle({...marked,civil_symbols_fallback:true})).toBeNull();
  expect(normalizeStyle({...marked,civil_symbols_monochrome:false})).toBeNull();
  expect(normalizeStyle({...marked,civil_symbols:false})).toBeNull();
  expect(normalizeStyle(base)?.civil_symbols_historical).toBeUndefined();
 });
});
