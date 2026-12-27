import {afterEach,beforeEach,describe,expect,it,vi} from 'vitest';
import {directionalTiles,intentTiles,DirectionalPrefetch,tileTemplateUrl,type PrefetchTile,type PrefetchView} from './directionalPrefetch';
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
 it('predicts four neighbor edges and one focal scale, prioritizes travel and clamps source zoom/world',()=>{
  const at=view(21.6,20.6),east=intentTiles(view(20.6,20.6),at);
  expect(east).toEqual([[8,23,20],[9,43,41],[8,21,22],[8,21,18],[8,19,20]]);
  expect(intentTiles(view(22.6,20.6),at)[0]).toEqual([8,19,20]);
  expect(intentTiles(view(21.6,19.6),at)[0]).toEqual([8,21,22]);
  expect(intentTiles(view(21.6,21.6),at)[0]).toEqual([8,21,18]);
  expect(intentTiles(view(21,20,9),at)[0][0]).toBe(9); // never below z8
  expect(intentTiles(view(21,20,15),view(21,20,14))[0][0]).toBe(13);
  expect(intentTiles(null,view(21,20,14))[0][0]).toBe(15);
  expect(intentTiles(null,view(21,20,14),14,14).every(t=>t[0]===14)).toBe(true);
  expect(intentTiles(null,view(255,20)).every(t=>t[1]<2**t[0])).toBe(true);
 });
 it('initial idle speculation waits for visible completion and does not overlap canceled fetches',async()=>{
  let done:(v:boolean)=>void=()=>{},signal:AbortSignal|undefined;
  const request=vi.fn((_tile:PrefetchTile,s:AbortSignal)=>{signal=s;return new Promise<boolean>(r=>done=r);});
  const p=new DirectionalPrefetch({ready:()=>true,request});p.reset(view(20,20));
  await vi.advanceTimersByTimeAsync(5000);expect(request).not.toHaveBeenCalled();
  p.visibleDone([8,20,20],true);await vi.advanceTimersByTimeAsync(1499);expect(request).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);expect(request).toHaveBeenCalledTimes(1);
  p.visibleStarted();expect(signal?.aborted).toBe(true);p.moved(view(21,20));p.visibleDone([8,21,20],true);
  await vi.advanceTimersByTimeAsync(1000);expect(request).toHaveBeenCalledTimes(1);
  done(false);await vi.advanceTimersByTimeAsync(500);expect(request).toHaveBeenCalledTimes(2);p.dispose();
 });
 it('waits for visible completion and idle, then makes at most five serial requests',async()=>{
  let ready=false;const request=vi.fn(async()=>true),p=new DirectionalPrefetch({ready:()=>ready,request});
  p.reset(view(20,20));p.moved(view(21,20));
  await vi.advanceTimersByTimeAsync(2000);expect(request).not.toHaveBeenCalled();
  ready=true;p.visibleDone([8,21,20],true);
  await vi.advanceTimersByTimeAsync(499);expect(request).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);expect(request).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(3000);expect(request).toHaveBeenCalledTimes(5);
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
  await vi.advanceTimersByTimeAsync(3000);expect(request).toHaveBeenCalledTimes(4);
  expect(request.mock.calls.some(c=>Array.isArray(c[0])&&c[0].join('/')==='8/23/20')).toBe(false);
  p.moved(view(21,20));await vi.advanceTimersByTimeAsync(2000);
  expect(request).toHaveBeenCalledTimes(4);p.dispose();
 });
});
