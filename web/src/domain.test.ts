import {describe,it,expect} from 'vitest';
import {exportPart,tileCount,tileRange,HALF,normalizeLayers,normalizeStyle,validBounds,mergeBasicStyle} from './domain';
const style={fill:[.1,.2,.3,.4],stroke:[0,0,0,1],point:[1,0,0,1],width:1,radius:3,generalize:true};
describe('cartographic client invariants',()=>{
 it('partitions full-world z14 without enumerating tiles',()=>{const r=tileRange([-HALF,-HALF,HALF,HALF],14);expect(tileCount(r)).toBe(16384**2);const first=exportPart(r,4,4096,0),last=exportPart(r,4,4096,first.parts-1);expect(first.parts).toBe(262144);expect(tileCount(last.range)*4).toBeLessThanOrEqual(4096);expect(last.range.x_max).toBe(16383);expect(last.range.y_max).toBe(16383);});
 it('rejects invalid extent and enumerates exact tile cover',()=>{expect(validBounds([1,0,0,2])).toBe(false);expect(validBounds([-HALF-1,0,0,2])).toBe(false);expect(tileRange([-HALF,0,0,HALF],1)).toEqual({x_min:0,x_max:0,y_min:0,y_max:0});});
 it('normalizes geometry metadata and never invents remote feature counts',()=>{const result=normalizeLayers([{id:'a',title:'A',kind:'geojson',style,geometry_type:'Point',feature_count:0},{id:'b',title:'B',kind:'postgis',style,feature_count:-1}],[]);expect(result[0].geometry_type).toBe('Point');expect(result[0].feature_count).toBe(0);expect(result[1].feature_count).toBeUndefined();});
 it('refresh preserves user order and visibility',()=>{const raw=[{id:'a',title:'A',kind:'vector',style},{id:'b',title:'B',kind:'raster',opacity:1}];const first=normalizeLayers(raw,[]);const second=normalizeLayers(raw,[{...first[1],visible:false},first[0]]);expect(second.map(x=>[x.id,x.visible])).toEqual([['b',false],['a',true]]);});
 it('validates base styles and preserves supported extensions',()=>{expect(normalizeStyle({...style,width:100})).toBeNull();expect(normalizeStyle({...style,dash:[4,3]})?.dash).toEqual([4,3]);expect(normalizeStyle({...style,dash:[0,3]})?.dash).toBeUndefined();});
 it('validates actual compound/symbol/hatch options and preserves them for basic style proposals',()=>{
  const base=normalizeStyle({...style,casing:{color:[0,0,0,1],width:3},symbol:{shape:'diamond',anchor:'bottom'},hatch:{color:[.3,.3,.3,1],spacing:8,width:1,angle:45}})!;
  expect(base.symbol?.shape).toBe('diamond');expect(base.hatch?.spacing).toBe(8);expect(base.casing?.width).toBe(3);
  const merged=mergeBasicStyle(base,{...base,width:5});expect(merged.casing?.width).toBe(5);expect(merged.symbol?.anchor).toBe('bottom');
  expect(normalizeStyle({...style,casing:{color:[0,0,0,1],width:.5}})?.casing).toBeUndefined();
  expect(normalizeStyle({...style,symbol:{shape:'star',anchor:'center'}})?.symbol).toBeUndefined();
  expect(normalizeStyle({...style,hatch:{color:[0,0,0,1],spacing:2,width:4,angle:90}})?.hatch).toBeUndefined();
 });
});
