import {describe,it,expect} from 'vitest';
import type {Layer} from './types';
import {sharedSelection,compositeTileUrl,applyWmsShared} from './sharedComposite';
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
 it('will not silently ignore style/opacity edits or too many layers',()=>{
  expect(sharedSelection([{...layer('a'),opacity:.5}],{},4).config).toBeNull();
  expect(sharedSelection([layer('a')],{},33).config).toBeNull();
  expect(sharedSelection(Array.from({length:9},(_,i)=>layer(String(i))),{},4).config).toBeNull();
  expect(sharedSelection([layer('a'),{...layer('b'),visible:false}],{},4).config?.layers).toEqual(['a']);
 });
});
