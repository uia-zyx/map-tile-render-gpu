import {describe,it,expect} from 'vitest';
import {metaGroup,metatileUrl,metatileReason,MetatileGroupLoader} from './metatileDomain';
import type {Layer} from '../types';
const caps={enabled:true,spans:[1,2,4],renderers:['cpu'],single_expanded_pass:true,max_layers:32,cache_ttl_seconds:30};
const c={layers:['a'],priorities:[3],buffer:4};
const l:Layer={id:'a',title:'a',kind:'geojson',opacity:1,serverOpacity:1,visible:true,min_zoom:0,max_zoom:22,style:null,override:null};
describe('aligned metatile preview',()=>{
 it('uses the same XYZ scale and aligned group',()=>{
  expect(metaGroup(4,5,7,2)).toEqual({z:4,x:4,y:6,cx:1,cy:1});
  expect(metaGroup(4,7,7,4)).toEqual({z:4,x:4,y:4,cx:3,cy:3});
  expect(()=>metaGroup(0,0,0,2)).toThrow();
  expect(()=>metaGroup(4,-1,2,2)).toThrow();
  expect(metatileUrl(c,2,'/api/projects/alpha')).toContain('/api/projects/alpha/metatiles/{z}/{x}/{y}.png?');
  expect(new URLSearchParams(metatileUrl(c,2).split('?')[1]).get('renderer')).toBe('cpu');
 });
 it('requires explicit CPU and saved compatible visible style',()=>{
  expect(metatileReason(2,caps,'cpu',c,[l],4)).toBe('');
  expect(metatileReason(2,caps,'auto',c,[l],4)).not.toBe('');
  expect(metatileReason(2,caps,'cpu',{...c,preview:[{id:'a'}]},[l],4)).not.toBe('');
  expect(metatileReason(2,caps,'cpu',c,[l],4,true)).not.toBe('');
  expect(metatileReason(4,caps,'cpu',c,[l],1)).not.toBe('');
  const styled={...l,style:{fill:[0,0,0,0],stroke:[0,0,0,1],point:[0,0,0,1],radius:2,width:1,generalize:false,civil_symbols:true}} as Layer;
  expect(metatileReason(2,caps,'cpu',c,[styled],4)).not.toBe('');
  expect(metatileReason(2,caps,'cpu',c,[{...styled,min_zoom:6}],4)).toBe('');
  expect(metatileReason(1,null,'gpu',null,[styled],0)).toBe('');
 });
 it('deduplicates child requests, serializes distinct groups, expires and releases decoded images',async()=>{
  let now=0,active=0,peak=0;const loads:string[]=[],released:string[]=[];
  const loader=new MetatileGroupLoader('/metatiles/{z}/{x}/{y}.png',2,{
   async load(url,signal,size){expect(size).toBe(512);expect(signal.aborted).toBe(false);loads.push(url);active++;peak=Math.max(peak,active);await Promise.resolve();active--;return url;},
   async crop(image,cx,cy){return new Blob([image+':'+cx+','+cy]);},
   release(image){released.push(image);},now:()=>now
  },30,2);
  const a=new AbortController();
  const blobs=await Promise.all([loader.tile(4,4,6,a.signal),loader.tile(4,5,7,a.signal),loader.tile(4,6,6,a.signal)]);
  expect(loads).toEqual(['/metatiles/4/4/6.png','/metatiles/4/6/6.png']);
  expect(peak).toBe(1);
  expect(await blobs[1].text()).toBe('/metatiles/4/4/6.png:1,1');
  await loader.tile(4,5,6,a.signal);expect(loads).toHaveLength(2);
  now=31;await loader.tile(4,5,6,a.signal);expect(loads).toHaveLength(3);expect(released).toHaveLength(2);
  loader.clear();expect(released).toHaveLength(3);
  await loader.tile(4,5,6,a.signal);expect(loads).toHaveLength(4);
  loader.clear();
 });
 it('cancels a discarded group and never crops stale generation',async()=>{
  let releaseLoad:()=>void=()=>{};let cropped=0;const released:string[]=[];
  const loader=new MetatileGroupLoader('/{z}/{x}/{y}',2,{
   load:async(url)=>{await new Promise<void>(r=>{releaseLoad=r;});return url;},
   crop:async()=>{cropped++;return new Blob();},release:image=>released.push(image)
  });
  const a=new AbortController(),pending=loader.tile(4,4,6,a.signal);
  await Promise.resolve();
  loader.clear();releaseLoad();
  await expect(pending).rejects.toMatchObject({name:'AbortError'});
  expect(cropped).toBe(0);expect(released).toEqual(['/4/4/6']);
 });
 it('aborts the shared HTTP request only after the last visible child leaves',async()=>{
  const loads:AbortSignal[]=[];
  const loader=new MetatileGroupLoader<string>('/{z}/{x}/{y}',2,{
   load(url,signal){
    loads.push(signal);
    if(loads.length>1)return Promise.resolve(url);
    return new Promise((_,reject)=>signal.addEventListener('abort',()=>reject(new DOMException('Aborted','AbortError')),{once:true}));
   },
   crop:async image=>new Blob([image]),release:()=>{}
  });
  const a=new AbortController(),b=new AbortController();
  const first=loader.tile(4,4,6,a.signal),second=loader.tile(4,5,7,b.signal);
  await Promise.resolve();
  a.abort();await expect(first).rejects.toMatchObject({name:'AbortError'});
  expect(loads).toHaveLength(1);expect(loads[0].aborted).toBe(false);
  b.abort();await expect(second).rejects.toMatchObject({name:'AbortError'});
  expect(loads[0].aborted).toBe(true);
  expect(await (await loader.tile(4,6,6,new AbortController().signal)).text()).toBe('/4/6/6');
  expect(loads).toHaveLength(2);loader.clear();
 });
});
