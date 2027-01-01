import {describe,it,expect,vi} from 'vitest';
import {sceneTile,sceneView} from './LiveScene';
import {liveSourceZoomLimit,fetchLiveModel} from './liveSceneSource';
describe('live 3D source area navigation',()=>{
 it('uses the entire server supported XYZ range, clamping only outside it',()=>{
  expect(sceneTile({lon:7.4293,lat:43.738,zoom:22}).z).toBe(22);expect(sceneTile({lon:7.4293,lat:43.738,zoom:0}).z).toBe(11);expect(sceneTile({lon:7.4293,lat:43.738,zoom:16})).toEqual({z:16,x:34120,y:23896});
 });
 it('uses the parent XYZ region for clipped sources without mutating the requested view',()=>{
  const desired=sceneView({z:21,x:1315002,y:768582});
  expect(sceneTile(desired,14)).toEqual({z:14,x:10273,y:6004});
  expect(sceneTile(desired,14).z).toBe(14);
  expect(sceneTile(desired)).toEqual({z:21,x:1315002,y:768582});
  expect(desired.zoom).toBe(21);
 });
 it('only caps clipped active sources, never direct SQL or visible complete layers',()=>{
  const c={selected:true,available:true,maxzoom:14,live3d_volume_source_ids:['full'],live3d_clipped_source_ids:['clipped']};
  expect(liveSourceZoomLimit(c,['clipped'],false)).toBe(14);
  expect(liveSourceZoomLimit(c,['clipped','full'],false)).toBeUndefined();
  expect(liveSourceZoomLimit(c,['clipped','paper'],false)).toBe(14);
  expect(liveSourceZoomLimit(c,['paper'],false)).toBeUndefined();
  expect(liveSourceZoomLimit(c,['clipped'],true)).toBeUndefined();
  expect(liveSourceZoomLimit({...c,available:false},['clipped'],false)).toBeUndefined();
  expect(liveSourceZoomLimit({selected:true,available:true,maxzoom:14},['clipped'],false)).toBeUndefined();
 });
 it('reports the actual tile geographic center and roundtrips across zoom and wrapping',()=>{
  for(const z of [11,14,18,22])for(const x of [0,2**z-1,Math.floor(2**z*.54)])for(const y of [0,2**z-1,Math.floor(2**z*.34)]){const tile={z,x,y};const v=sceneView(tile);expect(sceneTile(v)).toEqual(tile)}
 });
});

describe('bounded Live 3D admission retry',()=>{
 const busy=()=>new Response(JSON.stringify({code:'render_queue_timeout',retryable:true,error:'Queue timed out'}),{status:503});
 it('retries only typed queue admission and stops after three attempts',async()=>{
  const send=vi.fn().mockImplementation(async()=>busy());
  const waiting=vi.fn(),wait=vi.fn(async(_ms:number,_signal:AbortSignal)=>{});
  await expect(fetchLiveModel('/scene',new AbortController().signal,waiting,send,wait)).rejects.toThrow('queue-busy');
  expect(send).toHaveBeenCalledTimes(3);expect(waiting).toHaveBeenCalledTimes(2);
  expect(wait.mock.calls.map(args=>args[0])).toEqual([400,800]);
 });
 it('recovers after a typed busy response but never retries source failures',async()=>{
  const send=vi.fn().mockResolvedValueOnce(busy()).mockResolvedValueOnce(new Response('glTF'));
  await expect(fetchLiveModel('/scene',new AbortController().signal,()=>{},send,async()=>{})).resolves.toMatchObject({ok:true});
  expect(send).toHaveBeenCalledTimes(2);
  const invalid=vi.fn().mockResolvedValue(new Response(JSON.stringify({code:'tegola_coverage',retryable:true,error:'Source coverage invalid'}),{status:503}));
  await expect(fetchLiveModel('/scene',new AbortController().signal,()=>{},invalid,async()=>{})).rejects.toThrow('Source coverage invalid');
  expect(invalid).toHaveBeenCalledTimes(1);
 });
 it('aborts the delay when navigating away, without another request',async()=>{
  const controller=new AbortController(),send=vi.fn().mockImplementation(async()=>busy());
  const result=fetchLiveModel('/scene',controller.signal,()=>controller.abort(),send);
  await expect(result).rejects.toMatchObject({name:'AbortError'});
  expect(send).toHaveBeenCalledTimes(1);
 });
});
