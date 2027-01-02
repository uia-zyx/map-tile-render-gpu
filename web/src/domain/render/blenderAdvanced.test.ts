import {describe,it,expect} from 'vitest';
import {defaultBounces,updateBounce,blenderAdvancedQuery} from './blenderAdvanced';
describe('blender advanced query',()=>{
 it('passes no advanced values by default and clamps all bounce levels to new overall limit',()=>{
  expect(blenderAdvancedQuery(undefined,'cycles',64,false,'cpu')).toBeNull();
  expect(updateBounce(defaultBounces,'max',3)).toEqual({max:3,diffuse:3,glossy:3,transmission:3,transparent:3,volume:0});
 });
 it('serializes only renderer-appropriate settings and sample bound',()=>{
  const cfg={bounces:defaultBounces,adaptive:{enabled:true,threshold_milli:20,min_samples:16},eevee_raytracing:true};
  expect(JSON.parse(blenderAdvancedQuery(cfg,'cycles',8,false,'cpu')!)).toEqual({bounces:defaultBounces,adaptive:{enabled:true,threshold_milli:20,min_samples:8}});
  expect(JSON.parse(blenderAdvancedQuery(cfg,'eevee',8,false,'cpu')!)).toEqual({eevee_raytracing:true});
  expect(blenderAdvancedQuery(cfg,'raytrace',8,false,'cpu')).toBeNull();
 });
 it('only emits explicit supported denoiser and nadir focus',()=>{
  const cfg={denoiser:'optix',focus:{mode:'cloud',aperture_cm:10000}} as const;
  expect(blenderAdvancedQuery(cfg,'cycles',8,true,'cpu',0,false)).toBeNull();
  expect(JSON.parse(blenderAdvancedQuery(cfg,'cycles',8,true,'optix',0,true)!)).toEqual(cfg);
  expect(blenderAdvancedQuery(cfg,'cycles',8,false,'cpu',45,true)).toBeNull();
 });
});
