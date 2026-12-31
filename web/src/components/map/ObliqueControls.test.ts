import {describe,expect,it} from 'vitest';
import {defaultObliqueCamera,obliqueParams} from './ObliqueControls';
describe('3D render settings',()=>{
 it('serializes only renderer settings, not live quality or disabled imagery',()=>{
  const q=obliqueParams({...defaultObliqueCamera,liveQuality:'high',imagery:'none'},['buildings','water']);
  expect(q.get('layers')).toBe('buildings,water');expect(q.has('liveQuality')).toBe(false);expect(q.has('imagery')).toBe(false);expect(q.has('quality')).toBe(false)
 });
 it('carries scene selection, physical camera approximation and motion without concatenation',()=>{
  const q=obliqueParams({...defaultObliqueCamera,quality:'high',imagery:'photo-1',imageryOpacity:60,imageryBlend:'multiply',sensor:'pan',gsdCm:70,motion:5,motionAngle:37},['building']);
  expect(Object.fromEntries(q)).toMatchObject({quality:'high',imagery:'photo-1',imagery_opacity:'60',imagery_blend:'multiply',gsd_cm:'70',motion:'5',motion_angle:'37'})
 });
});
