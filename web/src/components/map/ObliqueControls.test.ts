import {describe,expect,it} from 'vitest';
import {defaultObliqueCamera,obliqueParams} from './ObliqueControls';
describe('3D render settings',()=>{
 it('serializes only renderer settings, not live quality or disabled imagery',()=>{
  const q=obliqueParams({...defaultObliqueCamera,liveQuality:'high',imagery:'none'},['buildings','water']);
  expect(q.get('layers')).toBe('buildings,water');expect(q.has('liveQuality')).toBe(false);expect(q.has('imagery')).toBe(false);expect(q.has('quality')).toBe(false);expect(q.has('renderer')).toBe(false)
 });
 it('carries scene selection, physical camera approximation and motion without concatenation',()=>{
  const q=obliqueParams({...defaultObliqueCamera,quality:'high',imagery:'photo-1',imageryOpacity:60,imageryBlend:'multiply',sensor:'pan',gsdCm:70,motion:5,motionAngle:37},['building']);
  expect(Object.fromEntries(q)).toMatchObject({quality:'high',imagery:'photo-1',imagery_opacity:'60',imagery_blend:'multiply',gsd_cm:'70',motion:'5',motion_angle:'37'})
 });
 it('CPU raytrace forces incompatible raster lighting quality to zero while retaining shadow intensity',()=>{
  const q=obliqueParams({...defaultObliqueCamera,renderer:'raytrace',lightQuality:3,ao:95,shadow:42,shadowSoftness:6,ambient:72,rayRelief:180},['water']);
  expect(q.get('renderer')).toBe('raytrace');expect(q.get('light_quality')).toBe('0');expect(q.get('shadow')).toBe('42');expect(q.has('ao')).toBe(false);expect(q.get('shadow_softness')).toBe('6');expect(q.get('ambient')).toBe('72');expect(q.get('ray_relief')).toBe('180');
  const old=obliqueParams({...defaultObliqueCamera,renderer:'raster',lightQuality:3},[]);
  expect(old.has('renderer')).toBe(false);expect(old.get('light_quality')).toBe('3');
 });
 it('sends explicit cloud types only for active synthetic weather',()=>{
  const active=obliqueParams({...defaultObliqueCamera,weather:'cloudy',cloudType:'cirrus',weatherIntensity:70},[]);
  const clear=obliqueParams({...defaultObliqueCamera,weather:'clear',cloudType:'cirrus'},[]);
  expect(active.get('cloud_type')).toBe('cirrus');expect(clear.has('cloud_type')).toBe(false);
 });
 it('sends roof geometry relief only when explicitly selected',()=>{
  expect(obliqueParams({...defaultObliqueCamera,geometryReliefCm:20},[]).get('geometry_relief_cm')).toBe('20');
  expect(obliqueParams(defaultObliqueCamera,[]).has('geometry_relief_cm')).toBe(false);
 });
});
