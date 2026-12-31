import {describe,it,expect} from 'vitest';
import {assetPlacements,defaultSceneAsset,sceneGeometryCapabilities,sceneRoles} from './scene3dDomain';
import {normalizeStyle} from '../../domain';
import type {BuildingAppearance,Scene3DStyle,Style} from '../../domain/types';
const style:Style={fill:[.1,.2,.3,1],stroke:[0,0,0,1],point:[.2,.3,.4,1],width:1,radius:1,generalize:false};
const scene:Scene3DStyle={role:'building',height_field:'height',levels_field:'building:levels',level_height_m:3.2,fallback_height_m:10};
const building:BuildingAppearance={seed:1,variation:.8,roof_shape:'auto',roof_texture:true,facade_windows:true,detail_zoom:18};
describe('V12 geometry-aware scene editor',()=>{
 it('limits known polygon and point layers to working roles/placements',()=>{
  const polygon=sceneGeometryCapabilities('MultiPolygon'),point=sceneGeometryCapabilities('MultiPoint'),line=sceneGeometryCapabilities('MultiLineString');
  expect(sceneRoles(polygon)).toEqual(['auto','ground','building','omit']);expect(sceneRoles(point)).toEqual(['auto','tree','omit']);expect(sceneRoles(line)).toEqual(['auto','ground','omit']);
  expect(defaultSceneAsset(point).placement).toBe('points');expect(defaultSceneAsset(polygon).placement).toBe('scatter');expect(assetPlacements(polygon,'oak','auto')).toEqual(['scatter']);expect(assetPlacements(polygon,'sedan','auto')).toEqual([]);expect(assetPlacements(point,'sedan','auto')).toEqual(['points']);expect(assetPlacements(line,'oak','auto')).toEqual([]);
 });
 it('unknown and mixed geometry retain all compatible choices without changing saved data',()=>{
  const g=sceneGeometryCapabilities('GeometryCollection');expect(g.known).toBe(false);expect(assetPlacements(g,'oak','auto')).toEqual(['points','scatter']);expect(assetPlacements(g,'oak','building')).toEqual(['points']);expect(defaultSceneAsset(g,'building').placement).toBe('points');expect(assetPlacements(g,'oak','omit')).toEqual([]);
 });
 it('roundtrips new authored building materials without touching existing 2D fields',()=>{
  const v:Style={...style,scene3d:{...scene,building_appearance:{...building,roof_material:'metal',wall_material:'stucco',texture_scale:2,surface_texture:false}}};
  expect(normalizeStyle(v)).toEqual(v);expect(normalizeStyle({...style,scene3d:{...scene,building_appearance:building}})).toEqual({...style,scene3d:{...scene,building_appearance:building}});
  expect(normalizeStyle({...style,scene3d:null})).toEqual({...style,scene3d:null});
  expect(normalizeStyle({...style,scene3d:{...scene,building_appearance:{...building,texture_scale:0.1}}})).toBeNull();
  expect(normalizeStyle({...style,scene3d:{...scene,building_appearance:{...building,roof_material:'unknown'}}})).toBeNull();
 });
});
