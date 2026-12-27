import {describe,it,expect,vi} from 'vitest';
import {parseRenderFailure,renderFailureMessage,boundedErrorJson,renderHttpError} from './renderHttpError';
import {fetchSharedTile} from './sharedTileFetch';
const layers=[{id:'roads',source_id:'regional',table_id:'line'},{id:'mask'}];
const row={layer_id:'roads',code:'query_timeout',source_alias:'regional',mask_source_id:'mask'};
const typed=(status:number,body:unknown,header='17')=>new Response(JSON.stringify(body),{status,headers:{'content-type':'application/json','x-map-request-id':header}});
describe('render HTTP failure contract',()=>{
 it('retains only allowlisted context, known layer, source, mask and matching request ID',()=>{
  const detail=parseRenderFailure(504,{error:"postgresql://password SELECT * FROM users",code:'query_timeout',stage:'source',layer_id:'roads',request_id:17,retryable:true,omitted_sources:[row,row]},'17',layers);
  expect(detail).toEqual({status:504,code:'query_timeout',stage:'source',layer_id:'roads',request_id:17,retryable:true,omitted_sources:[row]});
  expect(renderFailureMessage(detail)).toMatch(/Источник не ответил/);
 });
 it('rejects hostile, unknown, mismatched and out-of-bounds fields, including apparently valid but unknown IDs',()=>{
  const detail=parseRenderFailure(500,{error:'select password',code:'SELECT',stage:'private_directory',layer_id:'unknown',request_id:18,retryable:true,omitted_sources:[{...row,layer_id:'unknown'},{...row,source_alias:'password_secret',mask_source_id:'unknown'},{...row,code:'private_code'}]},'17',layers);
  expect(detail).toEqual({status:500,code:null,stage:null,layer_id:null,request_id:null,retryable:false,omitted_sources:[{...row,source_alias:null,mask_source_id:null}]});
  expect(JSON.stringify(detail)).not.toMatch(/password|private|unknown|SELECT/);
  expect(parseRenderFailure(422,{omitted_sources:Array(129).fill(row)},null,layers,'roads').omitted_sources).toEqual([]);
  expect(parseRenderFailure(422,{request_id:9007199254740992},null,layers,'roads').request_id).toBeNull();
 });
 it('has a safe old/server-invalid fallback; does not show raw response error, even with HTML or oversized JSON',async()=>{
  for(const response of [new Response('<html>SELECT secret</html>',{status:500}),typed(500,{error:'x'.repeat(70000)}),typed(500,{error:'SQL password'})]){
   const e=await renderHttpError(response,layers);expect(e.detail.code).toBeNull();expect(renderFailureMessage(e.detail)).toBe('Не удалось отрисовать тайл.');expect(e.message).toBe('Render request failed');
  }
  expect(await boundedErrorJson(new Response('x'.repeat(70000),{headers:{'content-type':'application/json'}}))).toBeNull();
 });
 it('never retries typed source outage even if retryable or a hostile legacy message is supplied',async()=>{
  for(const [status,code] of [[503,'connection_unavailable'],[504,'query_timeout'],[422,'invalid_filter'],[500,'internal_error']] as const){
   const response=typed(status,{code,retryable:true,error:'shared renderer busy; retry'}),request=vi.fn().mockResolvedValue(response),pause=vi.fn();
   expect(await fetchSharedTile(request,new AbortController().signal,()=>true,pause)).toBe(response);expect(request).toHaveBeenCalledTimes(1);expect(pause).not.toHaveBeenCalled();
  }
 });
});
