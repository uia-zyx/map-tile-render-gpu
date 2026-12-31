import {describe,it,expect} from 'vitest';
import {defaultObliqueCamera} from './ObliqueControls';
import {isScenePresets,presetCamera,presetUsable,type ScenePreset} from './scenePresets';
const p:ScenePreset={id:'dawn',title:'Dawn',title_ru:'Рассвет',description:'Example',description_ru:'Пример',project_style:'example-natural',mode:'both',available:true,experimental:false,requires_imagery:false,params:{lighting:'dawn',tilt:45,weather:'fog',weather_intensity:50,renderer:'raytrace',light_quality:3,shadow:80,gsd_cm:70,dem:'../x',layers:'secret',haze:900}};
const ctx={live:false,rayAvailable:true,lighting:['day','dawn'],imagery:false};
describe('ready example camera presets',()=>{
 it('validates bounded plain manifest structure and unique IDs',()=>{
  expect(isScenePresets({version:1,items:[p]})).toBe(true);
  expect(isScenePresets({version:1,items:[p,p]})).toBe(false);
  expect(isScenePresets({version:1,items:[{...p,params:{nested:{}}}]})).toBe(false);
 });
 it('only applies supported typed render settings, no source changes',()=>{
  const result=presetCamera(p,defaultObliqueCamera,ctx)!;
  expect(result).toMatchObject({lighting:'dawn',renderer:'raytrace',lightQuality:0,shadow:80,gsdCm:70,haze:defaultObliqueCamera.haze});
  expect(result).not.toHaveProperty('dem');expect(result).not.toHaveProperty('layers');
 });
 it('disables unavailable backend, lighting and imagery, Live rejects PNG RT',()=>{
  expect(presetUsable(p,{...ctx,rayAvailable:false})).toBe(false);
  expect(presetUsable(p,{...ctx,lighting:['day']})).toBe(false);
  expect(presetUsable({...p,requires_imagery:true},ctx)).toBe(false);
  expect(presetUsable(p,{...ctx,live:true})).toBe(false);
 });
 it('gates shafts, high-zoom relief and cloud profile metadata on runtime capabilities',()=>{
  const shafts={...p,requires_geometry_visibility:true};expect(presetUsable(shafts,ctx)).toBe(false);expect(presetUsable(shafts,{...ctx,volumeGeometryVisibility:true})).toBe(true);
  const relief={...p,min_zoom:19,max_zoom:22,recommended_zoom:20,params:{...p.params,geometry_relief_cm:15}};
  expect(presetUsable(relief,{...ctx,geometryRelief:true,zoom:17})).toBe(false);
  expect(presetCamera(relief,defaultObliqueCamera,{...ctx,geometryRelief:true,zoom:20})?.geometryReliefCm).toBe(15);
  const cloud={...p,params:{...p.params,cloud_type:'cirrus'}};
  expect(presetUsable(cloud,ctx)).toBe(false);
  expect(presetCamera(cloud,defaultObliqueCamera,{...ctx,cloudTypes:['cirrus']})?.cloudType).toBe('cirrus');
 });
});
