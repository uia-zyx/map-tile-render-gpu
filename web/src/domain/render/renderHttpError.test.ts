import {describe,it,expect,vi} from 'vitest';
import {parseRenderFailure,renderFailureMessage,boundedErrorJson,renderHttpError} from './renderHttpError';
import {fetchSharedTile} from './sharedTileFetch';
import {formatTranslation} from '../../i18n';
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
 it('distinguishes real 3D work/memory failures from invalid requests',()=>{
  const cases=[
   [422,'mesh_resource_budget','mesh_build','3D mesh exceeds the available memory budget.'],
   [422,'dem_clip_work_budget','mesh_build','Terrain intersection work budget exceeded.'],
   [422,'raster_work_budget','cpu_raster','3D rasterization work budget exceeded.'],
   [422,'lighting_work_budget','geometry_lighting','3D lighting work budget exceeded.'],
   [503,'mesh_memory_unavailable','mesh_build','Insufficient free memory to build the 3D mesh.'],
  ] as const;
  for(const [status,code,stage,en] of cases){
   const f=parseRenderFailure(status,{code,stage,retryable:true,error:'private SQL'},null,layers);
   expect(f.code).toBe(code);expect(f.stage).toBe(stage);expect(f.retryable).toBe(status===503);
   expect(formatTranslation(renderFailureMessage(f),{},'en')).toBe(en);expect(JSON.stringify(f)).not.toContain('private');
  }
 });
 it('reports the complete physical forest capacity error without a silent flat fallback',()=>{
  const f=parseRenderFailure(503,{code:'forest_proxy_memory_exhausted',stage:'forest_instances',retryable:false,error:'private path'},null,layers);
  expect(f.code).toBe('forest_proxy_memory_exhausted');expect(f.stage).toBe('forest_instances');expect(f.retryable).toBe(false);
  expect(renderFailureMessage(f)).toMatch(/Объекты не были скрыты/);
  expect(formatTranslation(renderFailureMessage(f),{},'en')).toMatch(/No objects were silently hidden/);
  expect(JSON.stringify(f)).not.toContain('private');
 });
 it('identifies CUDA work limits and actual driver failures without exposing raw driver text',()=>{
  for(const [status,code,message] of [[422,'cuda_raster_budget',/лимит работы CUDA/],[422,'cuda_vertex_budget',/лимит вершин CUDA/],[503,'cuda_driver_error',/Ошибка драйвера CUDA/],[500,'cuda_driver_error',/Ошибка драйвера CUDA/]] as const){
   const failure=parseRenderFailure(status,{error:'/private/driver data',code,stage:'base_raster',retryable:false,request_id:17},'17',layers);
   expect(failure.code).toBe(code);expect(failure.stage).toBe('base_raster');expect(failure.retryable).toBe(false);expect(renderFailureMessage(failure)).toMatch(message);expect(JSON.stringify(failure)).not.toContain('private');
  }
 });
 it('localizes every CUDA diagnostic message in both supported languages',()=>{
  const cases=[['cuda_raster_budget','CUDA raster work limit exceeded. Zoom in or reduce layer complexity.'],['cuda_vertex_budget','CUDA vertex limit exceeded.'],['cuda_driver_error','CUDA driver error. Check the server log.']] as const;
  for(const [code,english] of cases){
   const failure=parseRenderFailure(422,{code,stage:'base_raster'},null,layers),message=renderFailureMessage(failure);
   expect(formatTranslation(message,{},'en')).toBe(english);
   expect(formatTranslation(message,{},'ru')).toBe(message);
  }
 });
 it('never retries typed source outage even if retryable or a hostile legacy message is supplied',async()=>{
  for(const [status,code] of [[503,'connection_unavailable'],[504,'query_timeout'],[422,'invalid_filter'],[500,'internal_error']] as const){
   const response=typed(status,{code,retryable:true,error:'shared renderer busy; retry'}),request=vi.fn().mockResolvedValue(response),pause=vi.fn();
   expect(await fetchSharedTile(request,new AbortController().signal,()=>true,pause)).toBe(response);expect(request).toHaveBeenCalledTimes(1);expect(pause).not.toHaveBeenCalled();
  }
 });
});
