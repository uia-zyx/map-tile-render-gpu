import {afterEach,beforeEach,describe,expect,it,vi} from 'vitest';
import {viewportRenderSchedule} from './viewportRenderSchedule';
describe('viewport full-frame scheduler',()=>{
 beforeEach(()=>vi.useFakeTimers());
 afterEach(()=>vi.useRealTimers());
 function fixture(){
  let key='A',moving=false;
  const requests:{key:string;ctrl:AbortController;finish:()=>void}[]=[];
  const scheduler=viewportRenderSchedule(()=>({key,value:key}),(_value,key,ctrl)=>new Promise<void>(finish=>{requests.push({key,ctrl,finish});}),()=>moving);
  return {scheduler,requests,setKey:(v:string)=>{key=v;},setMoving:(v:boolean)=>{moving=v;},tick:()=>vi.advanceTimersByTimeAsync(250)};
 }
 it('does not abort or duplicate an identical expensive active frame on resize',async()=>{
  const f=fixture();f.scheduler.schedule();await f.tick();
  // MapLibre.resize emits stationary movestart, resize and moveend.
  expect(f.scheduler.moving()).toBe(false);
  f.scheduler.schedule();f.scheduler.schedule();await f.tick();
  expect(f.requests).toHaveLength(1);
  expect(f.requests[0].ctrl.signal.aborted).toBe(false);
  f.requests[0].finish();await Promise.resolve();
  f.scheduler.schedule();await f.tick();
  expect(f.requests).toHaveLength(1);
 });
 it('clears a pending camera request on movement before the debounce expires',async()=>{
  const f=fixture();f.scheduler.schedule();f.setMoving(true);f.scheduler.moving();await f.tick();
  expect(f.requests).toHaveLength(0);
  f.setMoving(false);f.setKey('B');f.scheduler.schedule();await f.tick();
  expect(f.requests.map(r=>r.key)).toEqual(['B']);
 });
 it('aborts only superseded active work and never lets stale completion clear the newer request',async()=>{
  const f=fixture();f.scheduler.schedule();await f.tick();
  f.setMoving(true);f.scheduler.moving();
  expect(f.requests[0].ctrl.signal.aborted).toBe(true);
  f.setMoving(false);f.setKey('B');f.scheduler.schedule();await f.tick();
  f.requests[0].finish();await Promise.resolve();
  expect(f.scheduler.current()).toBe(f.requests[1].ctrl);
  f.scheduler.dispose();expect(f.requests[1].ctrl.signal.aborted).toBe(true);
 });
 it('rerenders on an actual resize without losing the previous request before identity is checked',async()=>{
  const f=fixture();f.scheduler.schedule();await f.tick();
  f.setKey('C');f.scheduler.schedule();expect(f.requests[0].ctrl.signal.aborted).toBe(false);
  await f.tick();expect(f.requests[0].ctrl.signal.aborted).toBe(true);
  expect(f.requests.map(r=>r.key)).toEqual(['A','C']);
 });
});
