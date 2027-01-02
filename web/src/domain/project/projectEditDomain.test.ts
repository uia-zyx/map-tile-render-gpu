import {describe,it,expect} from 'vitest';
import {effectiveScaleRange,effectiveZoomRange,querySourceForParent,queryGroupTreeError,addNode,moveNodeRelative,duplicateNode,newNodeId,defaultStyle,flatNodes,moveNode,nodeBinding,stripUnscopedAssets,validateProjectTree,layerZoomBounds,validLayerZoom,updateNode,assetKind,assetTitle,uploadLimit,parseGeoPackageCatalog,suggestedSourceId} from './projectEditDomain';
import {datasetImportEndpoint,datasetValidationHint,projectLayerIsRaster} from './projectEditDomain';
import type {ProjectDraft,ProjectNode} from '../types';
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
 it('preserves explicit shared vector sublayers and native typed filters in unrelated edits',()=>{
  const selected={...leaf,filter:{op:'eq',column:'rank',value:1}};
  const shared:ProjectDraft={title:'Shared archive',sources:[{kind:'asset',id:'roads',path:'store:data/region.mbtiles',vector_layer:'roads'}],nodes:[selected]};
  expect(validateProjectTree(shared,null)).toBeNull();
  expect(projectLayerIsRaster(selected,shared,null)).toBe(false);
  const raster:ProjectDraft={...shared,sources:[{kind:'asset',id:'roads',path:'store:data/region.mbtiles'}]};
  expect(projectLayerIsRaster(selected,raster,null)).toBe(true);
  expect(validateProjectTree(raster,null)).toContain('PostGIS');
 });
 it('binds query groups even when empty, inherits aliases and rejects cross-source or nested query groups',()=>{
  const bound:ProjectNode={kind:'group',id:'query',title:'Query',query_source_id:'roads',children:[]};
  const empty={...draft,nodes:[bound]};
  expect(nodeBinding(bound,empty,null)).toEqual({source_id:'public-gis',table_id:'roads'});
  expect(validateProjectTree(empty,null)).toBeNull();
  const added=addNode(empty.nodes,'query',{kind:'group',id:'nested',title:'Nested',children:[leaf]});
  expect(querySourceForParent(added,'nested')).toBe('roads');
  expect(validateProjectTree({...empty,nodes:added},null)).toBeNull();
  const wrong=addNode(added,'nested',{...leaf,id:'wrong',source_id:'different'});
  expect(queryGroupTreeError(wrong)).toContain('источник');
  expect(queryGroupTreeError(addNode(added,'nested',{...bound,id:'second'}))).toContain('вкладывать');
  expect(queryGroupTreeError(moveNode(added,'road',null))).toBeNull();
 });
 it('moves nodes before/after/inside, preserving source and refusing cycles',()=>{
  const b:ProjectNode={kind:'group',id:'b',title:'B',children:[]};
  const nodes=[group,b];
  const moved=moveNodeRelative(nodes,'road','b','inside');
  expect(flatNodes(moved).find(n=>n.node.id==='road')?.parent).toBe('b');
  expect(flatNodes(moved).find(n=>n.node.id==='road')?.node).toEqual(leaf);
  expect(moveNodeRelative(nodes,'transport','sub','inside')).toBe(nodes);
  expect(moveNodeRelative(nodes,'road','road','before')).toBe(nodes);
  expect(moveNodeRelative(nodes,'transport','road','after')).toBe(nodes);
  expect(moveNodeRelative(nodes,'b','transport','before').map(n=>n.id)).toEqual(['b','transport']);
  expect(moveNodeRelative(nodes,'transport','b','after').map(n=>n.id)).toEqual(['b','transport']);
 });
 it('duplicates a subtree with unique IDs, same sources and remapped internal mask references',()=>{
  if(leaf.kind!=='layer')throw Error('fixture');
  const mask={...leaf,id:'mask'},masked={...leaf,id:'masked',style:{...leaf.style,spatial_mask:{sources:[{layer_id:'mask',operation:'include' as const,buffer_m:0,min_zoom:0,max_zoom:22}],invert:false}}};
  const nodes:ProjectNode[]=[{kind:'group',id:'pair',title:'Pair',children:[mask,masked]}];
  const copied=duplicateNode(nodes,'pair')!;
  expect(new Set(flatNodes(copied.nodes).map(n=>n.node.id)).size).toBe(6);
  const dup=flatNodes(copied.nodes).find(n=>n.node.id===copied.id)!.node;
  if(dup.kind!=='group')throw Error('fixture');
  expect(dup.children.map(n=>n.kind==='layer'&&n.source_id)).toEqual(['roads','roads']);
  const target=dup.children[1];if(target.kind!=='layer')throw Error('fixture');
  expect(target.style.spatial_mask?.sources[0].layer_id).toBe(dup.children[0].id);
  expect(masked.style.spatial_mask.sources[0].layer_id).toBe('mask');
  expect(newNodeId([{kind:'group',id:'group',title:'Group',children:[]}],'group')).toBe('group-2');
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
  expect(uploadLimit('map.zip')).toBe(32*1024*1024);
  expect(uploadLimit('map.fgb')).toBe(32*1024*1024);
  expect(uploadLimit('map.shp')).toBe(0);
  expect(uploadLimit('map.GPKG')).toBe(32*1024*1024);
  expect(uploadLimit('map.MBTILES')).toBe(32*1024*1024);
  expect(assetKind({path:'images/uploads/tiles-1234567890abcdef.mbtiles',size_bytes:100})).toBe('raster');
  expect(assetKind({path:'images/uploads/tiles.mbtiles',size_bytes:32*1024*1024+1})).toBeNull();
  expect(parseGeoPackageCatalog({layers:[{name:'parks',geometry_type:'POLYGON',source_epsg:3857}],unsupported_layers:0}).layers[0].name).toBe('parks');
  expect(()=>parseGeoPackageCatalog({layers:[{name:'parks',geometry_type:'POLYGON',source_epsg:0}],unsupported_layers:0})).toThrow();
  const fields=[{name:'rank',kind:'integer',native_type:'Integer',nullable:false}];
  expect(parseGeoPackageCatalog({layers:[{name:'parks',geometry_type:'POLYGON',source_epsg:3857,fields}],unsupported_layers:0}).layers[0].fields).toEqual(fields);
  expect(()=>parseGeoPackageCatalog({layers:[{name:'parks',geometry_type:'POLYGON',source_epsg:3857,fields:[...fields,...fields]}],unsupported_layers:0})).toThrow();
  expect(assetTitle({path:'images/uploads/photo-1234567890abcdef.tif',size_bytes:100})).toContain('photo.tif · Снимок');
  expect(suggestedSourceId('data/uploads/parks-1234567890abcdef.geojson',[{kind:'asset',id:'parks',path:'data/parks.geojson'}])).toBe('parks_2');
 });
 it('allows full dynamic source zooms only when advertised and intersects group ranges without rewriting leaves',()=>{
  const leaf:Extract<ProjectNode,{kind:'layer'}>={kind:'layer',id:'road',title:'Дороги',source_id:'roads',style:defaultStyle(),visible:true,opacity:1,min_zoom:0,max_zoom:22};
  const restricted={...leaf,min_zoom:15,max_zoom:22,min_scale_denominator:10000};
  const d:ProjectDraft={title:'Карта',sources:[{id:'roads',kind:'configured',layer_id:'base'}],nodes:[{kind:'group',id:'transport',title:'Транспорт',min_zoom:15,max_zoom:17,children:[restricted]}]};
  const fixed={configured:[{id:'base',title:'base',kind:'postgis',visible:true,opacity:1,min_zoom:15,max_zoom:22,min_scale_denominator:10000,style:defaultStyle(),override:null}],catalog:{sources:[],trees:[]}} as NonNullable<Parameters<typeof layerZoomBounds>[2]>;
  const editable={...fixed,configured:[{...fixed.configured[0],project_zoom_bounds:[0,22] as [number,number],project_zoom_editable:true}]};
  const widened={...d,nodes:updateNode(d.nodes,'road',n=>n.kind==='layer'?{...n,min_zoom:0,min_scale_denominator:undefined}:n)};
  expect(layerZoomBounds(restricted,d,fixed)).toEqual([15,22]);
  expect(layerZoomBounds(restricted,d,editable)).toEqual([0,22]);
  expect(validateProjectTree(widened,fixed)).toContain('Масштабы слоя');
  expect(validateProjectTree(widened,editable)).toBeNull();
  expect(effectiveScaleRange('road',widened,editable).min_scale_denominator).toBeUndefined();
  expect(effectiveZoomRange('road',widened)).toEqual([15,17]);
  const disjoint={...widened,nodes:updateNode(widened.nodes,'road',n=>n.kind==='layer'?{...n,min_zoom:19}:n)};
  expect(effectiveZoomRange('road',disjoint)).toEqual([19,17]);
  expect(validateProjectTree(disjoint,editable)).toBeNull();
  const invalid={...d,nodes:updateNode(d.nodes,'transport',n=>n.kind==='group'?{...n,min_zoom:18,max_zoom:17}:n)};
  expect(validateProjectTree(invalid,editable)).toContain('Масштабы группы');
 });

});

describe('explicit DEM library import',()=>{
 it('keeps ordinary TIFF imagery separate and encodes the explicit metre declaration',()=>{
  const prefix='/api/projects/p';
  expect(datasetImportEndpoint(prefix,'map.tif',null,false)).toBe(prefix+'/assets/import?name=map.tif');
  expect(datasetImportEndpoint(prefix,'my elevation&.tif',null,true)).toBe(prefix+'/terrain/dem/import?name=my%20elevation%26.tif&units=metres');
  expect(datasetImportEndpoint(prefix,'map.gpkg','layer 1',false)).toBe(prefix+'/assets/import?name=map.gpkg&layer=layer%201');
 });
 it('translates only known server diagnostics and never arbitrary backend messages',()=>{
  expect(datasetValidationHint('single numeric elevation band: use explicit DEM import and confirm metres')).toContain('Загрузить как модель высот');
  expect(datasetValidationHint('DEM must contain 3x3 to 1000000 cells; prepare smaller local raster')).toContain('1 000 000');
  for(const unknown of ['__proto__','constructor','/private/server/path: GDAL exception',null,{}])expect(datasetValidationHint(unknown)).toBeUndefined();
 });
});
