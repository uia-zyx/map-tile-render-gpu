import {describe,it,expect} from 'vitest';
import {inspectorUrl} from '../../components/map/ObjectInspector';
describe('object inspection requests',()=>{
 it('uses zero-based WMS 1.3 pixel and exactly the displayed projected resolution',()=>{
  const url=inspectorUrl('/api/projects/p',['a','b'],[10,20],4,true)!;const q=new URL(url,'http://localhost').searchParams;
  expect(q.get('BBOX')).toBe('8,18,12,22');expect(q.get('I')).toBe('0');expect(q.get('J')).toBe('0');expect(q.get('QUERY_LAYERS')).toBe('a,b');expect(q.get('DECLUTTER')).toBe('shared');
 });
 it('rejects invalid or oversized requests instead of guessing',()=>{
  expect(inspectorUrl('',[],[0,0],4,false)).toBeNull();expect(inspectorUrl('', ['a'],[Infinity,0],4,false)).toBeNull();expect(inspectorUrl('', ['a'],[0,0],0,false)).toBeNull();expect(inspectorUrl('',Array(33).fill('a'),[0,0],4,false)).toBeNull();
 });
});
