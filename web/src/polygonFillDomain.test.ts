import {describe,it,expect} from 'vitest';
import {newPolygonFill,normalizePolygonFills,polygonFillBackground,validPolygonFillStyle} from './polygonFillDomain';
import {normalizeStyle,mergeBasicStyle} from './domain';
import type {Style,Rgba} from './types';
const base:Style={fill:[.1,.2,.3,1],stroke:[0,0,0,1],point:[0,0,0,0],width:1,radius:0,generalize:false};
describe('ordered polygon fills',()=>{
 it('round-trips an ordered solid, gradient and hatch stack',()=>{
  const fills=[newPolygonFill('solid',base.fill),newPolygonFill('linear',base.fill),newPolygonFill('hatch',base.fill)];
  const s={...base,polygon_fills:fills};
  expect(normalizeStyle(s)?.polygon_fills).toEqual(fills);
  expect(mergeBasicStyle(s,{...base,width:3}).polygon_fills).toEqual(fills);
  expect(polygonFillBackground(fills[1])).toContain('linear-gradient');
  expect(polygonFillBackground(fills[2])).toContain('repeating-linear-gradient');
 });
 it('rejects invalid bounds, alpha, unknown fields, and oversized stacks',()=>{
  const a=newPolygonFill('linear',base.fill);
  for(const rows of [[],Array(5).fill(a),[{...a,length_px:64}],[{...a,angle:361}],[{...a,start:[1,0,0,1.1]}],[{...a,extra:1}]])expect(normalizePolygonFills(rows)).toBeNull();
  const h=newPolygonFill('hatch',base.fill);
  expect(normalizePolygonFills([{...h,spacing:2,width:3}])).toBeNull();
 });
 it('rejects masks, expression stacks, categorical or legacy texture collisions',()=>{
  const s={...base,polygon_fills:[newPolygonFill('solid',base.fill)]};
  expect(validPolygonFillStyle(s)).toBe(true);
  expect(normalizeStyle({...s,feature_fill:{field:'kind',categories:{A:[1,1,1,1] as Rgba}}})).toBeNull();
  expect(normalizeStyle({...s,hatch:{color:[1,0,0,1],spacing:9,width:1,angle:45}})).toBeNull();
  expect(normalizeStyle({...s,expressions:{fill:{op:'literal',value:[1,0,0,1]}}})).toBeNull();
 });
});
