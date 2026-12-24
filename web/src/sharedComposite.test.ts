import {describe,it,expect} from 'vitest';
import type {Layer} from './types';
import {sharedSelection,compositeTileUrl,applyWmsShared,possibleSharedOverlay,sharedLayerLimit,roadNetworkGroups} from './sharedComposite';
const layer=(id:string):Layer=>({id,title:id,kind:'geojson',opacity:1,serverOpacity:1,visible:true,min_zoom:0,max_zoom:22,style:null,override:null});
describe('shared composition',()=>{
 it('preserves paint order and explicit priority, uses scoped XYZ and same WMS order',()=>{
  const c=sharedSelection([layer('roads'),layer('names')],{roads:9},6).config!;
  expect(c).toEqual({layers:['roads','names'],priorities:[9,1],buffer:6});
  const url=compositeTileUrl(c,'cpu','/api/projects/monaco');
  expect(url.startsWith('/api/projects/monaco/composite/{z}/{x}/{y}.png?')).toBe(true);
  expect(new URLSearchParams(url.split('?')[1]).get('priorities')).toBe('9,1');
  const q=new URLSearchParams();applyWmsShared(q,c);
  expect(q.get('DECLUTTER')).toBe('shared');expect(q.get('PRIORITIES')).toBe('9,1');
 });
 it('uses advertised 32 source layers, keeps old 8 fallback and filters base priority controls',()=>{
  const all=Array.from({length:19},(_,i)=>layer(String(i)));
  expect(sharedSelection(all,{},4).config).toBeNull();
  expect(sharedSelection(all,{18:100},4,32).config?.priorities.at(-1)).toBe(100);
  expect(sharedSelection(Array.from({length:33},(_,i)=>layer(String(i))),{},4,32).config).toBeNull();
  expect(sharedLayerLimit(10000)).toBe(32);expect(sharedLayerLimit(NaN)).toBe(8);
  const style={fill:[0,0,0,0],stroke:[0,0,0,0],point:[0,0,0,1],radius:3,width:0,generalize:false} as const;
  const precise={...style,fill:[...style.fill],stroke:[...style.stroke],point:[...style.point]} as NonNullable<Layer['style']>;
  expect(possibleSharedOverlay({...layer('line'),style:precise,geometry_type:'LineString'})).toBe(false);
  expect(possibleSharedOverlay({...layer('point'),style:precise,geometry_type:'Point'})).toBe(true);
 });
 it('will not silently ignore style/opacity edits or too many layers',()=>{
  expect(sharedSelection([{...layer('a'),opacity:.5}],{},4).config).toBeNull();
  expect(sharedSelection([layer('a')],{},33).config).toBeNull();
  expect(sharedSelection(Array.from({length:9},(_,i)=>layer(String(i))),{},4).config).toBeNull();
  expect(sharedSelection([layer('a'),{...layer('b'),visible:false}],{},4).config?.layers).toEqual(['a']);
 });
 it('groups only adjacent saved opaque road layers and preserves intervening layers',()=>{
 const road=(id:string)=>({...layer(id),style:{fill:[0,0,0,0],stroke:[0,0,0,1],point:[0,0,0,0],width:1,radius:0,generalize:false,road_attributes:true}} as Layer);
 const a=road('a'),b=road('b'),c=road('c');
 expect(roadNetworkGroups([a,b,layer('water'),c]).map(x=>x.id)).toEqual(['@roads:a,b','water','c']);
 expect(roadNetworkGroups([a,{...b,override:b.style},c]).map(x=>x.id)).toEqual(['a','b','c']);
 });
});
