import {describe,it,expect} from 'vitest';
import {effectiveScaleRange,addNode,defaultStyle,flatNodes,moveNode,nodeBinding,stripUnscopedAssets,validateProjectTree,layerZoomBounds,validLayerZoom,updateNode,assetKind,assetTitle,uploadLimit,parseGeoPackageCatalog,isGeoPackage,suggestedSourceId} from './projectEditDomain';
import type {ProjectDraft,ProjectNode} from './types';
describe('project structure',()=>{
 const leaf:ProjectNode={kind:'layer',id:'road',title:'Дороги',source_id:'roads',style:defaultStyle(),visible:true,opacity:1,min_zoom:0,max_zoom:22};
 const group:ProjectNode={kind:'group',id:'transport',title:'Транспорт',children:[{kind:'group',id:'sub',title:'Подгруппа',children:[leaf]}]};
 const draft:ProjectDraft={title:'Карта',sources:[{id:'roads',kind:'catalog',source_id:'public-gis',table_id:'roads'}],nodes:[group]};
 it('preserves hierarchy, prevents cycles and validates typed filter scope',()=>{
  expect(moveNode(draft.nodes,'transport','sub')).toEqual(draft.nodes);
  expect(flatNodes(moveNode(draft.nodes,'road',null)).find(f=>f.node.id==='road')?.parent).toBeNull();
  expect(nodeBinding(group,draft,null)).toEqual({source_id:'public-gis',table_id:'roads'});
  const bad={...draft,nodes:addNode(draft.nodes,'sub',{...leaf,id:'local',source_id:'missing'})};
  expect(validateProjectTree(bad,null)).toContain('отсутствующий');
  expect(validateProjectTree(draft,null)).toBeNull();
  const safe=stripUnscopedAssets({...defaultStyle(),pattern:{asset_id:'a'.repeat(64),size:18,gap:5,angle:0,opacity:1},point_asset:{asset_id:'b'.repeat(64),size:16,unit:'px',dpi:96,anchor:'center',angle:0,opacity:1}});
  expect(safe).not.toHaveProperty('pattern');expect(safe).not.toHaveProperty('point_asset');
 });
 it('intersects inherited/configured scale bounds without widening source or reviving disjoint ranges',()=>{
  const bounded={...leaf,min_scale_denominator:10000};
  const d:ProjectDraft={title:'Карта',sources:[{id:'roads',kind:'configured',layer_id:'base'}],nodes:[{kind:'group',id:'transport',title:'Транспорт',max_scale_denominator:20000,children:[bounded]}]};
  const inputs={configured:[{id:'base',title:'base',kind:'geojson',visible:true,opacity:1,min_zoom:0,max_zoom:22,min_scale_denominator:12000,max_scale_denominator:30000,style:defaultStyle(),override:null}],catalog:{sources:[],trees:[]}} as Parameters<typeof layerZoomBounds>[2];
  expect(effectiveScaleRange('road',d,inputs)).toEqual({min_scale_denominator:12000,max_scale_denominator:20000});
  expect(validateProjectTree(d,inputs)).toBeNull();
  const disjoint={...d,nodes:updateNode(d.nodes,'transport',n=>({...n,max_scale_denominator:8000}))};
  expect(effectiveScaleRange('road',disjoint,inputs)).toEqual({min_scale_denominator:12000,max_scale_denominator:8000});
  expect(validateProjectTree(disjoint,inputs)).toBeNull(); // valid individual ranges, never visible
  expect(validateProjectTree({...d,nodes:updateNode(d.nodes,'road',n=>({...n,min_scale_denominator:-1}))},inputs)).toContain('Масштабы должны');
 });
 it('narrows configured-source layer zooms inclusively and preserves unrelated tree/styles',()=>{
  if(leaf.kind!=='layer')throw Error('fixture');
  const restricted={...leaf,min_zoom:5,max_zoom:12};
  const sibling={...restricted,id:'sibling'};
  const d:ProjectDraft={title:'Карта',sources:[{id:'roads',kind:'configured',layer_id:'base'}],nodes:[{kind:'group',id:'transport',title:'Транспорт',children:[restricted,sibling]}]};
  const inputs={configured:[{id:'base',title:'base',kind:'geojson',visible:true,opacity:1,min_zoom:5,max_zoom:12,style:defaultStyle(),override:null}],catalog:{sources:[],trees:[]}} as Parameters<typeof layerZoomBounds>[2];
  const bounds=layerZoomBounds(restricted,d,inputs);expect(bounds).toEqual([5,12]);
  for(const [min_zoom,max_zoom] of [[5,5],[5,12],[12,12],[9,10]])expect(validLayerZoom({...restricted,min_zoom,max_zoom},bounds)).toBe(true);
  for(const [min_zoom,max_zoom] of [[4,12],[5,13],[10,9],[5.5,12],[-1,22],[5,23]])expect(validLayerZoom({...restricted,min_zoom,max_zoom},bounds)).toBe(false);
  const updated={...d,nodes:updateNode(d.nodes,'road',n=>n.kind==='layer'?{...n,min_zoom:9,max_zoom:10}:n)};
  expect(validateProjectTree(updated,inputs)).toBeNull();
  expect(flatNodes(updated.nodes).find(f=>f.node.id==='road')?.node).toEqual({...restricted,min_zoom:9,max_zoom:10});
  expect(flatNodes(updated.nodes).find(f=>f.node.id==='sibling')?.node).toEqual(sibling);
  expect(validateProjectTree({...d,nodes:updateNode(d.nodes,'road',n=>n.kind==='layer'?{...n,min_zoom:4}:n)},inputs)).toContain('Масштабы слоя');
 });

});

describe('project file library',()=>{
 it('exposes only supported project datasets and limits, preserving reusable IDs',()=>{
  expect(assetKind({path:'data/uploads/parks-1234567890abcdef.geojson',size_bytes:100})).toBe('vector');
  expect(assetKind({path:'images/uploads/photo-1234567890abcdef.tif',size_bytes:100})).toBe('raster');
  expect(assetKind({path:'images/photo.png',size_bytes:100})).toBeNull();
  expect(assetKind({path:'config/source.geojson',size_bytes:100})).toBeNull();
  expect(assetKind({path:'data/too-big.geojson',size_bytes:8*1024*1024+1})).toBeNull();
  expect(uploadLimit('map.TIFF')).toBe(32*1024*1024);
  expect(uploadLimit('map.zip')).toBe(0);
  expect(assetTitle({path:'images/uploads/photo-1234567890abcdef.tif',size_bytes:100})).toContain('photo.tif · Снимок');
  expect(suggestedSourceId('data/uploads/parks-1234567890abcdef.geojson',[{kind:'asset',id:'parks',path:'data/parks.geojson'}])).toBe('parks_2');
 });
});

describe('GeoPackage inspect result',()=>{
 it('permits a bounded container and normalized GeoJSON only',()=>{
  expect(isGeoPackage('layers.GPKG')).toBe(true);
  expect(uploadLimit('layers.gpkg')).toBe(32*1024*1024);
  expect(assetKind({path:'data/uploads/layers.gpkg',size_bytes:100})).toBeNull();
 });
 it('keeps real layer names and refuses malformed/duplicate lists',()=>{
  const l={name:'Парки 3857',geometry_type:'POLYGON',source_epsg:3857};
  expect(parseGeoPackageCatalog({layers:[l],unsupported_layers:1}).layers[0]).toEqual(l);
  for(const value of [null,{layers:[],unsupported_layers:0},{layers:[l,l],unsupported_layers:0},{layers:[{...l,source_epsg:0}],unsupported_layers:0},{layers:[l],unsupported_layers:64}])
   expect(()=>parseGeoPackageCatalog(value)).toThrow();
 });
});
