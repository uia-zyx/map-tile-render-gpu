import {describe,it,expect} from 'vitest';
import {applySensorPreset,cameraTilts,cameraDirections,cameraTiltRange,cameraBearingRange,cameraLookBearing,cameraAzimuthForBearing,parseCameraAngle,groundPixelAtZoom,sensorPresets} from './CameraShootingControls';
import {defaultObliqueCamera,obliqueParams} from './ObliqueControls';
describe('camera and imaging settings',()=>{
 it('supports every validated degree and keeps named quick presets',()=>{
  expect([...cameraTilts]).toEqual([0,30,45,60]);expect([...cameraDirections]).toEqual([0,45,90,135,180,225,270,315]);
  expect(cameraTiltRange).toEqual({min:0,max:60,step:1});expect(cameraBearingRange).toEqual({min:0,max:359,step:1});
  for(const [tilt,bearing] of [[0,0],[12,37],[37,123],[60,359]]){
   const azimuth=cameraAzimuthForBearing(bearing);
   const q=obliqueParams({...defaultObliqueCamera,tilt,azimuth},[]);
   expect(q.get('tilt')).toBe(String(tilt));expect(q.get('azimuth')).toBe(String(azimuth));expect(cameraLookBearing(azimuth)).toBe(bearing);
  }
  expect(cameraAzimuthForBearing(0)).toBe(180);expect(cameraAzimuthForBearing(90)).toBe(270);
  expect(parseCameraAngle('37',0,60)).toBe(37);expect(parseCameraAngle('359',0,359)).toBe(359);
  for(const value of ['', 'NaN','-1','60.5','61','1e1'])expect(parseCameraAngle(value,0,60)).toBe(null);
  expect(parseCameraAngle('360',0,359)).toBe(null);
 });
 it('profile edits touch only sensor controls, never geometry, camera, weather, device or render quality',()=>{
  const base={...defaultObliqueCamera,renderer:'cycles' as const,blenderSamples:128,blenderDevice:'cuda',quality:'high' as const,tilt:60,azimuth:315,weather:'fog' as const,season:'winter' as const};
  for(const k of Object.keys(sensorPresets) as (keyof typeof sensorPresets)[]){
   const updated=applySensorPreset(base,k);
   for(const [key,value] of Object.entries(base))if(!Object.hasOwn(sensorPresets[k],key))expect(updated[key as keyof typeof updated]).toBe(value);
   const p=obliqueParams(updated,['forest','buildings']);expect(p.get('sensor')).toBe(sensorPresets[k].sensor);expect(p.get('gsd_cm')).toBe(String(sensorPresets[k].gsdCm));expect(p.get('blender_samples')).toBe('128');expect(p.get('layers')).toBe('forest,buildings');
  }
 });
 it('dark night film chooses moonless night with strong synthetic grain, preserving weather and camera',()=>{
  const base={...defaultObliqueCamera,renderer:'cycles' as const,blenderLight:'moonlight' as const,sunAzimuth:45,sunElevation:30,sunStrength:150,artificialLight:70,weather:'fog' as const,season:'winter' as const,tilt:37,azimuth:123};
  const c=applySensorPreset(base,'nightFilm');const q=obliqueParams(c,[]);
  expect(q.get('lighting')).toBe('night');expect(q.has('blender_light')).toBe(false);expect(q.has('sun_azimuth')).toBe(false);
  expect(q.get('noise_kind')).toBe('1');expect(q.get('noise')).toBe('20');expect(q.get('haze')).toBe('0');
  expect(q.get('exposure')).toBe('-80');expect(q.get('shadows')).toBe('-40');expect(q.get('gamma')).toBe('85');
  expect(q.get('season')).toBe('winter');expect(q.get('weather')).toBe('fog');expect(q.get('tilt')).toBe('37');expect(q.get('azimuth')).toBe('123');
  expect(q.get('renderer')).toBe('cycles');expect(q.get('artificial_light')).toBe('70');
 });
 it('reference pixel step halves per zoom and scales with latitude',()=>{
  expect(groundPixelAtZoom(17,0)).toBeCloseTo(1.1943,3);
  expect(groundPixelAtZoom(18,0)).toBeCloseTo(groundPixelAtZoom(17,0)/2,8);
  expect(groundPixelAtZoom(17,60)).toBeCloseTo(groundPixelAtZoom(17,0)/2,8);
 });
 it('custom GSD and strong exposure output the exact API field values',()=>{
  const q=obliqueParams({...defaultObliqueCamera,gsdCm:83,contrast:135,exposure:-55,saturation:62,motion:7,motionAngle:192,noiseKind:3,noise:17,gsdLatitude:43.1,gamma:145,shadows:-34,highlights:38},[]);
  expect(Object.fromEntries(q)).toMatchObject({gsd_cm:'83',contrast:'135',exposure:'-55',saturation:'62',motion:'7',motion_angle:'192',noise_kind:'3',noise:'17',gsd_latitude:'43.1',gamma:'145',shadows:'-34',highlights:'38'});
 });
});
