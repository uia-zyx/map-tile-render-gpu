import {describe,it,expect} from 'vitest';
import {firstSymbolPass,normalizeSymbolPasses,validSymbolPassStyle} from './symbolPassDomain';
import {normalizeStyle,mergeBasicStyle} from './domain';
import type {Style} from './types';
const base:Style={fill:[.1,.2,.3,1],stroke:[0,0,0,1],width:12,radius:0,point:[0,0,0,0],generalize:false,dash:[6,4]};
describe('ordered symbol passes',()=>{
 it('copies base appearance, retains ordered paint and preserves old values for disabling passes',()=>{
  const a=firstSymbolPass(base,'Base'),b={...a,title:'Center',width:4};
  const style={...base,symbol_passes:[a,b]};
  expect(normalizeStyle(style)?.symbol_passes).toEqual([a,b]);
  expect(normalizeStyle(style)?.dash).toEqual(base.dash);
  expect(mergeBasicStyle(style,{...base,width:1})).toEqual(style);
 });
 it('rejects invalid limits, nested expressions and incompatible geometry features',()=>{
  const a=firstSymbolPass(base,'Base');
  for(const rows of [[],Array(9).fill(a),[{...a,width:65}],[{...a,min_zoom:12,max_zoom:8}],[{...a,mode:'none'}],[{...a,conditions:[{input:{kind:'field',field:'a..b'},op:'eq',value:'x'}]}],[{...a,expressions:{}}]])expect(normalizeSymbolPasses(rows)).toBeNull();
  expect(validSymbolPassStyle({...base,symbol_passes:[a],hatch:{color:[0,0,0,1],spacing:8,width:1,angle:0}})).toBe(false);
  expect(normalizeStyle({...base,symbol_passes:[]})).toBeNull();
 });
});
