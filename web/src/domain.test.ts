import {describe,it,expect} from 'vitest';
import {availableFonts,normalizeFont,exportPart,tileCount,tileRange,HALF,normalizeLayers,normalizeStyle,validBounds,mergeBasicStyle,defaultGeneralization,defaultPointDeclutter,defaultBuildingAggregation,nominalScale,wmsPlan,wmsFailureMessage} from './domain';
const style={fill:[.1,.2,.3,.4],stroke:[0,0,0,1],point:[1,0,0,1],width:1,radius:3,generalize:true};
describe('cartographic client invariants',()=>{
 it('supports full Monaco WMS and estimates bounded server source zoom',()=>{
  const bbox:[number,number,number,number]=[826895.7719890364,5425041.6455121,827201.520102177,5425347.393625241];
  expect(wmsPlan(bbox,512,512,19)).toEqual({zoom:18,requestedZoom:18,tiles:4,layerTiles:76});
  expect(wmsPlan(bbox,512,512,32)).toEqual({zoom:18,requestedZoom:18,tiles:4,layerTiles:128});
  const reduced=wmsPlan(bbox,2048,2048,19)!;expect(reduced.requestedZoom).toBe(20);expect(reduced.zoom).toBeLessThan(reduced.requestedZoom);expect(reduced.layerTiles).toBeLessThanOrEqual(128);
  expect(wmsPlan([-HALF,-HALF,HALF,HALF],256,256,1)).toEqual({zoom:0,requestedZoom:0,tiles:1,layerTiles:1});
  for(const n of [0,33,1.5,NaN])expect(wmsPlan(bbox,512,512,n)).toBeNull();
  for(const n of [0,2049,1.5,Infinity])expect(wmsPlan(bbox,n,512,19)).toBeNull();
  expect(wmsPlan(null,512,512,19)).toBeNull();
 });
 it('explains bounded WMS admission and timeout without raw XML',()=>{
  const xml='<ServiceExceptionReport>WMS renderer busy; retry</ServiceExceptionReport>';
  expect(wmsFailureMessage(503,xml)).toContain('повторите скачивание');
  expect(wmsFailureMessage(503,xml)).not.toContain('ServiceExceptionReport');
  expect(wmsFailureMessage(504,xml)).toContain('Уменьшите область');
  expect(wmsFailureMessage(400,'x'.repeat(300))).toBe('HTTP 400 · '+'x'.repeat(180));
 });
 it('partitions full-world z14 without enumerating tiles',()=>{const r=tileRange([-HALF,-HALF,HALF,HALF],14);expect(tileCount(r)).toBe(16384**2);const first=exportPart(r,4,4096,0),last=exportPart(r,4,4096,first.parts-1);expect(first.parts).toBe(262144);expect(tileCount(last.range)*4).toBeLessThanOrEqual(4096);expect(last.range.x_max).toBe(16383);expect(last.range.y_max).toBe(16383);});
 it('rejects invalid extent and enumerates exact tile cover',()=>{expect(validBounds([1,0,0,2])).toBe(false);expect(validBounds([-HALF-1,0,0,2])).toBe(false);expect(tileRange([-HALF,0,0,HALF],1)).toEqual({x_min:0,x_max:0,y_min:0,y_max:0});});
 it('normalizes geometry metadata and never invents remote feature counts',()=>{const result=normalizeLayers([{id:'a',title:'A',kind:'geojson',style,geometry_type:'Point',feature_count:0},{id:'b',title:'B',kind:'postgis',style,feature_count:-1}],[]);expect(result[0].geometry_type).toBe('Point');expect(result[0].feature_count).toBe(0);expect(result[1].feature_count).toBeUndefined();});
 it('refresh preserves user order and visibility',()=>{const raw=[{id:'a',title:'A',kind:'vector',style},{id:'b',title:'B',kind:'raster',opacity:1}];const first=normalizeLayers(raw,[]);const second=normalizeLayers(raw,[{...first[1],visible:false},first[0]]);expect(second.map(x=>[x.id,x.visible])).toEqual([['b',false],['a',true]]);});
 it('validates base styles and preserves supported extensions',()=>{expect(normalizeStyle({...style,width:100})).toBeNull();expect(normalizeStyle({...style,dash:[4,3]})?.dash).toEqual([4,3]);expect(normalizeStyle({...style,dash:[0,3]})?.dash).toBeUndefined();});
 it('normalizes image point symbols and physical size bounds',()=>{
  const asset='a'.repeat(64),base=normalizeStyle({...style,point_asset:{asset_id:asset,size:8,unit:'mm',dpi:96,angle:37,anchor:'bottom'}})!;
  expect(base.point_asset?.unit).toBe('mm');expect(base.point_asset?.opacity).toBe(1);
  expect(normalizeStyle({...style,point_asset:{asset_id:'../unsafe'}})?.point_asset).toBeUndefined();
  expect(normalizeStyle({...style,point_asset:{asset_id:asset,size:80,unit:'mm',dpi:96}})?.point_asset).toBeUndefined();
  expect(mergeBasicStyle(base,normalizeStyle(style)!).point_asset).toEqual(base.point_asset);
 });
 it('normalizes explicit contour aggregation and fixed reference scale',()=>{
  const base=normalizeStyle({...style,building_aggregation:{reference_latitude:43.7384,min_scale_denominator:100000}})!;
  expect(base.building_aggregation).toEqual({...defaultBuildingAggregation,reference_latitude:43.7384,min_scale_denominator:100000});
  expect(nominalScale(12,43.7384)).toBeGreaterThan(95000);
  expect(nominalScale(12,43.7384)).toBeLessThan(100000);
  expect(normalizeStyle({...style,building_aggregation:{cell_px:1.5}})?.building_aggregation).toBeUndefined();
  expect(normalizeStyle({...style,building_aggregation:{reference_latitude:90}})?.building_aggregation).toBeUndefined();
  expect(mergeBasicStyle(base,normalizeStyle(style)!).building_aggregation).toEqual(base.building_aggregation);
 });
 it('normalizes and preserves priority and collision spacing',()=>{
  const base=normalizeStyle({...style,point_declutter:{priority_field:'importance',buffer_px:12}})!;
  expect(base.point_declutter).toEqual({...defaultPointDeclutter,priority_field:'importance',buffer_px:12});
  expect(normalizeStyle({...style,point_declutter:{buffer_px:33}})?.point_declutter).toBeUndefined();
  expect(normalizeStyle({...style,point_declutter:{min_zoom:18,max_zoom:12}})?.point_declutter).toBeUndefined();
  expect(normalizeStyle({...style,point_declutter:{priority_field:'\n'}})?.point_declutter).toBeUndefined();
  expect(mergeBasicStyle(base,normalizeStyle(style)!).point_declutter).toEqual(base.point_declutter);
 });
 it('normalizes and preserves scale-dependent generalization rules',()=>{
  const base=normalizeStyle({...style,generalization:{max_zoom:11,point_cell_px:12}})!;
  expect(base.generalization).toEqual({...defaultGeneralization,max_zoom:11,point_cell_px:12});
  expect(normalizeStyle({...style,generalization:{point_cell_px:1}})?.generalization).toBeUndefined();
  expect(normalizeStyle({...style,generalization:{max_zoom:23}})?.generalization).toBeUndefined();
  expect(normalizeStyle({...style,generalization:{foo:3}})?.generalization).toBeUndefined();
  expect(mergeBasicStyle(base,normalizeStyle(style)!).generalization).toEqual(base.generalization);
 });
 it('retains validated immutable fill patterns and rejects unsafe identifiers',()=>{
  const pattern={asset_id:'a'.repeat(64),size:18,gap:5,angle:37,opacity:.8};
  const n=normalizeStyle({...style,pattern})!;expect(n.pattern).toEqual(pattern);expect(mergeBasicStyle(n,{...n,width:2}).pattern).toEqual(pattern);
  expect(normalizeStyle({...style,pattern:{...pattern,asset_id:'../unsafe'}})?.pattern).toBeUndefined();expect(normalizeStyle({...style,pattern:{...pattern,size:999}})?.pattern).toBeUndefined();expect(normalizeStyle({...style,pattern:{...pattern,angle:Infinity}})?.pattern).toBeUndefined();
 });
 it('preserves actual allowlisted font face selections and rejects paths',()=>{
  const label={field:'name',size:14,color:[0,0,0,1],halo:[1,1,1,1],halo_width:1,placement:'auto',suffix:'',repeat_distance:256,min_zoom:0,max_zoom:22};
  const font={font_family:'liberation_serif',font_weight:'bold',font_slant:'italic'};
  expect(normalizeStyle({...style,label:{...label,...font}})?.label).toMatchObject(font);
  expect(normalizeStyle({...style,label})?.label).not.toHaveProperty('font_family');
  expect(normalizeStyle({...style,label:{...label,font_family:'/tmp/font.ttf'}})).toBeNull();
  expect(availableFonts([font,font,{font_family:'x'}])).toEqual([font]);
  expect(normalizeFont({})).toEqual({font_family:'dejavu_sans',font_weight:'regular',font_slant:'normal'});
 });
 it('validates actual compound/symbol/hatch options and preserves them for basic style proposals',()=>{
  const base=normalizeStyle({...style,casing:{color:[0,0,0,1],width:3},symbol:{shape:'diamond',anchor:'bottom'},hatch:{color:[.3,.3,.3,1],spacing:8,width:1,angle:45}})!;
  expect(base.symbol?.shape).toBe('diamond');expect(base.hatch?.spacing).toBe(8);expect(base.casing?.width).toBe(3);
  const merged=mergeBasicStyle(base,{...base,width:5});expect(merged.casing?.width).toBe(5);expect(merged.symbol?.anchor).toBe('bottom');
  expect(normalizeStyle({...style,casing:{color:[0,0,0,1],width:.5}})?.casing).toBeUndefined();
  expect(normalizeStyle({...style,symbol:{shape:'star',anchor:'center'}})?.symbol).toBeUndefined();
  expect(normalizeStyle({...style,hatch:{color:[0,0,0,1],spacing:2,width:4,angle:90}})?.hatch).toBeUndefined();
 });
});
