import {afterEach,beforeEach,describe,expect,it,vi} from 'vitest';
import {directionalTiles,DirectionalPrefetch,tileTemplateUrl,type PrefetchTile,type PrefetchView} from './directionalPrefetch';
const H=20037508.342789244,S=2*H/256;
function view(x:number,y:number,z=8):PrefetchView{
 const center=[-H+x*S,H-y*S];
 return {z,center,extent:[center[0]-1.4*S,center[1]-1.4*S,center[0]+1.4*S,center[1]+1.4*S]};
}
describe('bounded directional saved tile prefetch',()=>{
 beforeEach(()=>vi.useFakeTimers());afterEach(()=>vi.useRealTimers());
 it('selects only the adjacent leading strip, center-first, at most four, never wraps',()=>{
  const east=directionalTiles(view(20,20),view(21,20));expect(east).toHaveLength(4);expect(east.every(t=>t[1]===23)).toBe(true);
  expect(east[0]).toEqual([8,23,20]);
  const south=directionalTiles(view(20,20),view(20,21));expect(south.every(t=>t[2]===23)).toBe(true);
  expect(directionalTiles(view(254,20),view(255,20))).toEqual([]);
  expect(directionalTiles(view(20,20),view(20.01,20))).toEqual([]);
  expect(directionalTiles(view(20,20),view(21,20,9))).toEqual([]);
  expect(tileTemplateUrl('/composite/{z}/{x}/{y}.png?x=1',east[0])).toBe('/composite/8/23/20.png?x=1');
 });
 it('waits for visible completion and idle, then makes at most four serial requests',async()=>{
  let ready=false;const request=vi.fn(async()=>true),p=new DirectionalPrefetch({ready:()=>ready,request});
  p.reset(view(20,20));p.moved(view(21,20));
  await vi.advanceTimersByTimeAsync(2000);expect(request).not.toHaveBeenCalled();
  ready=true;p.visibleDone([8,21,20],true);
  await vi.advanceTimersByTimeAsync(499);expect(request).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);expect(request).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(3000);expect(request).toHaveBeenCalledTimes(4);
  p.dispose();
 });
 it('cancels on visible start or new motion, never resumes canceled batch without a settled view',async()=>{
  let signal:AbortSignal|undefined,done:(v:boolean)=>void=()=>{};
  const request=vi.fn((_tile:PrefetchTile,s:AbortSignal)=>{signal=s;return new Promise<boolean>(r=>{done=r;});});
  const p=new DirectionalPrefetch({ready:()=>true,request});p.reset(view(20,20));p.visibleDone([8,20,20],true);
  p.moved(view(21,20));await vi.advanceTimersByTimeAsync(500);expect(request).toHaveBeenCalledTimes(1);
  p.visibleStarted();expect(signal?.aborted).toBe(true);done(true);
  p.pause();await vi.advanceTimersByTimeAsync(4000);expect(request).toHaveBeenCalledTimes(1);
  p.reset(view(21,20));p.moved(view(22,20));await vi.advanceTimersByTimeAsync(2000);expect(request).toHaveBeenCalledTimes(1);
  p.dispose();
 });
 it('halts current batch on speculative failure and disables generation on visible partial/error',async()=>{
  const request=vi.fn(async()=>false),p=new DirectionalPrefetch({ready:()=>true,request});
  p.reset(view(20,20));p.visibleDone([8,20,20],true);p.moved(view(21,20));
  await vi.advanceTimersByTimeAsync(3000);expect(request).toHaveBeenCalledTimes(1);
  p.failVisible();p.moved(view(22,20));await vi.advanceTimersByTimeAsync(3000);expect(request).toHaveBeenCalledTimes(1);
  p.dispose();
 });
 it('deduplicates visible tiles and recently completed speculative tiles on the same saved generation',async()=>{
  const request=vi.fn(async(_tile:PrefetchTile,_signal:AbortSignal)=>true),p=new DirectionalPrefetch({ready:()=>true,request});
  p.reset(view(20,20));p.visibleDone([8,23,20],true);p.moved(view(21,20));
  await vi.advanceTimersByTimeAsync(3000);expect(request).toHaveBeenCalledTimes(3);
  expect(request.mock.calls.some(c=>Array.isArray(c[0])&&c[0].join('/')==='8/23/20')).toBe(false);
  p.moved(view(20,20));p.pause();p.moved(view(21,20));await vi.advanceTimersByTimeAsync(2000);
  expect(request).toHaveBeenCalledTimes(3);p.dispose();
 });
});
