import {describe,it,expect} from 'vitest';
import {terrainDraft,terrainHome,isDemPath} from './projectTerrainDomain';
import {defaultHillshadeSettings} from '../style/hillshadeDomain';
import {assetKind,projectLayerIsHillshade,projectLayerIsRaster,validateProjectTree,defaultStyle} from './projectEditDomain';
import type {ProjectDraft} from '../types';
import type {UploadedAsset} from './projectEditDomain';
const dem={path:'images/dem/survey-0123456789abcdef.tif',size_bytes:1234};
const color:UploadedAsset={path:'images/uploads/relief-0123456789abcdef.tif',created:true,size_bytes:1234,metadata:{kind:'raster',width:41,height:41,bands:4,bounds_wgs84:[7.4,43.7,7.41,43.71]}};
const contours:UploadedAsset={path:'data/uploads/contours-0123456789abcdef.geojson',created:true,size_bytes:1234,metadata:{kind:'vector',feature_count:10,geometry_type:'LineString',crs:'EPSG:4326'}};
const existing:ProjectDraft={title:'Map',sources:[{id:'dem-source',kind:'asset',path:dem.path},{id:'places',kind:'configured',layer_id:'places'}],nodes:[{kind:'layer',id:'places',title:'Places',source_id:'places',style:defaultStyle(),visible:true,opacity:1,min_zoom:0,max_zoom:22}]};
const options={shade:true,shadeSettings:{...defaultHillshadeSettings(),mode:'regular' as const,azimuth:315,altitude:45},shadeBlend:'soft-light' as const,shadeOpacity:.65,under:true,labels:true,titles:{group:'Terrain',color:'Color',shade:'Shade',contours:'Contours'}};
describe('persistent project DEM terrain',()=>{
 it('reuses raw source and inserts color, dynamic hillshade, contours in render order without mutating existing map',()=>{
  const next=terrainDraft(existing,{dem,color,contours},options);expect(existing.nodes).toHaveLength(1);expect(next.sources.filter(x=>x.kind==='asset'&&x.path===dem.path)).toHaveLength(1);expect(next.nodes[1]).toEqual(existing.nodes[0]);
  const group=next.nodes[0];expect(group.kind).toBe('group');if(group.kind!=='group')throw Error('group required');expect(group.children.map(n=>n.title)).toEqual(['Color','Shade','Contours']);
  const shade=group.children[1],lines=group.children[2];if(shade.kind!=='layer'||lines.kind!=='layer')throw Error('layers required');
  expect(shade).toMatchObject({source_id:'dem-source',hillshade:{azimuth:315,blend:'grayscale'},opacity:.65,blend_mode:'soft-light'});expect(projectLayerIsHillshade(shade,next,null)).toBe(true);
  expect(lines.style.label).toMatchObject({field:'ELEV',placement:'line'});expect(validateProjectTree({...next,nodes:[group]},null)).toBeNull();
 });
 it('identifies only project DEM assets and supports hillshade-only output',()=>{
  expect(isDemPath(dem.path)).toBe(true);expect(assetKind(dem)).toBe('dem');expect(assetKind(color)).toBe('raster');expect(isDemPath('images/dem/../../x.tif')).toBe(false);expect(isDemPath(color.path)).toBe(false);
  expect(()=>terrainDraft(existing,{dem:color},options)).toThrow();expect(()=>terrainDraft(existing,{dem},{...options,shade:false})).toThrow();
  const next=terrainDraft(existing,{dem},{...options,under:false});expect(next.nodes[0]).toEqual(existing.nodes[0]);expect(next.sources).toEqual(existing.sources);
 });
 it('keeps shared elevation and ordinary imagery distinct without a 3D selection',()=>{
  const path='store:raster/terrain.tif';const node={kind:'layer' as const,id:'shade',title:'Shade',source_id:'height',style:defaultStyle(),visible:true,opacity:1,min_zoom:0,max_zoom:22};
  const draft:ProjectDraft={title:'Map',sources:[{kind:'asset',id:'height',path,elevation:{path,units:'metres',surface_kind:'dtm'}},{kind:'asset',id:'photo',path}],nodes:[]};
  expect(projectLayerIsHillshade(node,draft,null)).toBe(true);expect(projectLayerIsRaster(node,draft,null)).toBe(false);expect(projectLayerIsRaster({...node,source_id:'photo'},draft,null)).toBe(true);
 });
 it('validates geographic extent and returns bounded integer zoom',()=>{
  const view=terrainHome([7.4,43.7,7.41,43.71]);expect(view?.lon).toBeCloseTo(7.405);expect(view?.lat).toBeCloseTo(43.705);expect(Number.isInteger(view?.zoom)).toBe(true);expect(terrainHome([10,0,-10,5])).toBeUndefined();expect(terrainHome([0,40,1,90])).toBeUndefined();
 });
});
