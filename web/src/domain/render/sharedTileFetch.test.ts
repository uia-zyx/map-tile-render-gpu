import {describe,it,expect,vi} from 'vitest';
import {fetchSharedTile} from './sharedTileFetch';
const admission=(status:number,code:string,retryable=true,retryAfter='1')=>new Response(JSON.stringify({code,retryable}),{status,headers:{'content-type':'application/json','retry-after':retryAfter}});
const busy=()=>new Response(JSON.stringify({error:'shared renderer busy; retry'}),{status:503,headers:{'content-type':'application/json'}});
describe('bounded shared tile admission retry',()=>{
 it('retries exact busy response and preserves eventual PNG (including marked partial)',async()=>{
  const png=new Response('png',{headers:{'x-map-partial':'true'}}),fetch=vi.fn().mockImplementationOnce(busy).mockImplementationOnce(busy).mockResolvedValueOnce(png),pause=vi.fn().mockResolvedValue(undefined);
  expect(await fetchSharedTile(fetch,new AbortController().signal,()=>true,pause)).toBe(png);
  expect(fetch).toHaveBeenCalledTimes(3);expect(pause.mock.calls.map(c=>c[0])).toEqual([200,400]);
 });
 it('stops after two retries',async()=>{
  const fetch=vi.fn().mockImplementation(busy),pause=vi.fn().mockResolvedValue(undefined);
  expect((await fetchSharedTile(fetch,new AbortController().signal,()=>true,pause))?.status).toBe(503);
  expect(fetch).toHaveBeenCalledTimes(3);expect(pause.mock.calls.map(c=>c[0])).toEqual([200,400]);
 });
 it('respects bounded Retry-After for the two exact admission status codes',async()=>{
  const png=new Response('png');
  const fetch=vi.fn().mockResolvedValueOnce(admission(503,'render_queue_timeout'))
   .mockResolvedValueOnce(admission(429,'render_queue_full',true,'60')).mockResolvedValueOnce(png);
  const pause=vi.fn().mockResolvedValue(undefined);
  expect(await fetchSharedTile(fetch,new AbortController().signal,()=>true,pause)).toBe(png);
  expect(pause.mock.calls.map(c=>c[0])).toEqual([1000,2000]);
 });
 it('does not retry unrelated status or failure details, or partial PNG',async()=>{
  for(const response of [admission(503,'render_queue_timeout',false),admission(503,'render_queue_full'),admission(429,'render_queue_timeout'),admission(422,'cuda_raster_budget'),admission(503,'producer_page_missing_payload'),new Response(JSON.stringify({error:'source unavailable'}),{status:503}),new Response('bad query',{status:400}),new Response('partial',{headers:{'x-map-partial':'true'}})]){
   const fetch=vi.fn().mockResolvedValue(response),pause=vi.fn();expect(await fetchSharedTile(fetch,new AbortController().signal,()=>true,pause)).toBe(response);expect(fetch).toHaveBeenCalledTimes(1);expect(pause).not.toHaveBeenCalled();
  }
 });
 it('does not restart a cancelled or retired tile',async()=>{
  const abort=new AbortController(),fetch=vi.fn().mockImplementation(busy),pause=vi.fn(async()=>abort.abort());
  expect(await fetchSharedTile(fetch,abort.signal,()=>true,pause)).toBeUndefined();expect(fetch).toHaveBeenCalledTimes(1);
  let live=true;expect(await fetchSharedTile(fetch,new AbortController().signal,()=>live,async()=>{live=false})).toBeUndefined();expect(fetch).toHaveBeenCalledTimes(2);
 });
});
