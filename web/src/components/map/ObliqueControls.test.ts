import {describe,expect,it} from 'vitest';
import {defaultObliqueCamera,obliqueParams,blenderSampleCount} from './ObliqueControls';
describe('3D render settings',()=>{
 it('serializes only renderer settings, not live quality or disabled imagery',()=>{
  const q=obliqueParams({...defaultObliqueCamera,liveQuality:'high',imagery:'none'},['buildings','water']);
  expect(q.get('layers')).toBe('buildings,water');expect(q.has('liveQuality')).toBe(false);expect(q.has('imagery')).toBe(false);expect(q.has('quality')).toBe(false);expect(q.get('renderer')).toBe('raster')
 });
 it('carries scene selection, physical camera approximation and motion without concatenation',()=>{
  const q=obliqueParams({...defaultObliqueCamera,quality:'high',imagery:'photo-1',imageryOpacity:60,imageryBlend:'multiply',sensor:'pan',gsdCm:70,motion:5,motionAngle:37},['building']);
  expect(Object.fromEntries(q)).toMatchObject({quality:'high',imagery:'photo-1',imagery_opacity:'60',imagery_blend:'multiply',gsd_cm:'70',motion:'5',motion_angle:'37'})
 });
 it('CPU raytrace forces incompatible raster lighting quality to zero while retaining shadow intensity',()=>{
  const q=obliqueParams({...defaultObliqueCamera,renderer:'raytrace',lightQuality:3,ao:95,shadow:42,shadowSoftness:6,ambient:72,rayRelief:180},['water']);
  expect(q.get('renderer')).toBe('raytrace');expect(q.get('light_quality')).toBe('0');expect(q.get('shadow')).toBe('42');expect(q.has('ao')).toBe(false);expect(q.get('shadow_softness')).toBe('6');expect(q.get('ambient')).toBe('72');expect(q.get('ray_relief')).toBe('180');
  const old=obliqueParams({...defaultObliqueCamera,renderer:'raster',lightQuality:3},[]);
  expect(old.get('renderer')).toBe('raster');expect(old.get('light_quality')).toBe('3');
 });
 it('sends explicit cloud types only for active synthetic weather',()=>{
  const active=obliqueParams({...defaultObliqueCamera,weather:'cloudy',cloudType:'cirrus',weatherIntensity:70},[]);
  const clear=obliqueParams({...defaultObliqueCamera,weather:'clear',cloudType:'cirrus'},[]);
  expect(active.get('cloud_type')).toBe('cirrus');expect(clear.has('cloud_type')).toBe(false);
 });
 it('sends independent Blender fog height, visibility and phase only in active weather',()=>{
  const c={...defaultObliqueCamera,renderer:'cycles' as const,weather:'fog' as const,weatherIntensity:85,fogHeightM:35,fogVisibilityM:80,weatherAnisotropy:65};
  expect(Object.fromEntries(obliqueParams(c,[]))).toMatchObject({fog_height_m:'35',fog_visibility_m:'80',weather_anisotropy:'65'});
  expect(obliqueParams({...c,weather:'clear'},[]).has('fog_height_m')).toBe(false);
  expect(obliqueParams({...c,renderer:'raster'},[]).has('fog_height_m')).toBe(false);
 });
 it('ordinary XYZ Blender carries optical, seasonal, weather and explicit hardware settings but no native AO control',()=>{
  const q=obliqueParams({...defaultObliqueCamera,renderer:'cycles',blenderDevice:'cuda',blenderSamples:32,blenderDenoise:true,weather:'snow',season:'winter',sensor:'mono',ao:90},['buildings']);
  expect(Object.fromEntries(q)).toMatchObject({renderer:'cycles',blender_device:'cuda',blender_samples:'32',blender_denoise:'true',weather:'snow',season:'winter',sensor:'mono'});
  expect(q.has('ao')).toBe(false);expect(q.has('light_quality')).toBe(false);
  const eevee=obliqueParams({...defaultObliqueCamera,renderer:'eevee',blenderDevice:'cuda',blenderDenoise:true},[]);
  expect(eevee.get('renderer')).toBe('eevee');expect(eevee.has('blender_device')).toBe(false);expect(eevee.has('blender_denoise')).toBe(false);
 });
 it('defaults to higher Blender sampling while preserving explicit values and performance mode',()=>{
  const base={...defaultObliqueCamera,renderer:'cycles' as const};
  for(const [quality,samples] of [['auto',64],['performance',4],['high',128]] as const){
   const c={...base,quality};expect(blenderSampleCount(c)).toBe(samples);expect(obliqueParams(c,[]).get('blender_samples')).toBe(String(samples));
  }
  expect(obliqueParams({...base,blenderSamples:4096},[]).get('blender_samples')).toBe('4096');
  expect(obliqueParams({...base,blenderSamples:4,quality:'high'},[]).get('blender_samples')).toBe('4');
  expect(obliqueParams(defaultObliqueCamera,[]).has('blender_samples')).toBe(false);
 });
 it('sends explicit Blender lighting and sun controls only to Blender',()=>{
  const base={...defaultObliqueCamera,renderer:'cycles' as const,lighting:'night' as const,blenderLight:'moonlight' as const,sunAzimuth:90,sunElevation:18,sunStrength:75,artificialLight:0};
  expect(Object.fromEntries(obliqueParams(base,[]))).toMatchObject({blender_light:'moonlight',sun_azimuth:'90',sun_elevation:'18',sun_strength:'75',artificial_light:'0'});
  const native=obliqueParams({...base,renderer:'raster'},[]);
  for(const key of ['blender_light','sun_azimuth','sun_elevation','sun_strength','artificial_light'])expect(native.has(key)).toBe(false);
 });
 it('sends roof geometry relief only when explicitly selected',()=>{
  expect(obliqueParams({...defaultObliqueCamera,geometryReliefCm:20},[]).get('geometry_relief_cm')).toBe('20');
  expect(obliqueParams(defaultObliqueCamera,[]).has('geometry_relief_cm')).toBe(false);
 });
 it('serializes global water presets and custom settings only in projected synthetic Blender',()=>{
  const base={...defaultObliqueCamera,renderer:'cycles' as const,water:{style:'wind' as const}};
  expect(obliqueParams(base,[]).get('water_style')).toBe('wind');
  expect(obliqueParams({...base,renderer:'eevee'},[]).get('water_style')).toBe('wind');
  expect(obliqueParams({...base,renderer:'raster'},[]).has('water_style')).toBe(false);
  expect(obliqueParams({...base,imagery:'auto'},[]).has('water_style')).toBe(false);
  expect(obliqueParams({...base,water:undefined},[]).has('water_style')).toBe(false);
  const c={...base,water:{style:'custom' as const,roughness:0,waves:400,shelfM:0,shallowMix:100}};
  expect(Object.fromEntries(obliqueParams(c,[]))).toMatchObject({water_style:'custom',water_roughness:'0',water_waves:'400',water_shelf_m:'0',water_shallow_mix:'100'});
  expect(obliqueParams(base,[]).has('water_waves')).toBe(false);
 });
});
