import {describe,it,expect} from 'vitest';
import {parseProjectionRegistry,geographicBounds,projectedWmsRequest,parseProjectedWmsPlan,familyProjections} from './projectionDomain';
import {parseWmsLimits,WMS_LEGACY_LIMITS,type WmsLimits} from './domain';
const registry=parseProjectionRegistry({projections:[
 {crs:'EPSG:28407',family:'sk42',zone:7,projection:'Pulkovo 1942 / Gauss-Kruger zone 7',axis_order:'north_east',central_meridian:39,area:{west:36,south:35,east:42,north:80,name:'Zone 7'}},
 {crs:'EPSG:28431',family:'sk42',zone:31,projection:'Antimeridian zone',axis_order:'north_east',central_meridian:183,area:{west:177,south:45,east:-177,north:80,name:'Antimeridian'}},
 {crs:'EPSG:32637',family:'utm_wgs84',zone:37,projection:'UTM 37N',axis_order:'east_north',central_meridian:39,area:{west:36,south:0,east:42,north:84,name:'Northern hemisphere'}}
]});
const limits:WmsLimits=parseWmsLimits({available:true,max_dim:10000,max_pixels:100000000,max_tiles:4096,max_layer_tiles:65536,max_layers:32,small_max_dim:2048,small_max_layer_tiles:128,max_seconds:1800,crs:['EPSG:3857','EPSG:28407'],versions:['1.1.1','1.3.0'],large_native_resolution:true,format:'image/png'})!;
const bbox:[number,number,number,number]=[4182000,7497000,4190000,7503000];
describe('projected WMS contract',()=>{
 it('uses the server registry including a zone spanning the antimeridian',()=>{
  expect(registry).toHaveLength(3);expect(familyProjections(registry,'sk42').map(p=>p.zone)).toEqual([7,31]);
  expect(parseProjectionRegistry({projections:[{...registry[0],crs:'not epsg'}]})).toEqual([]);
  expect(geographicBounds([-10,-10,10,10])?.map(v=>Math.sign(v))).toEqual([-1,-1,1,1]);
 });
 it('creates exact region plan and requires a valid manual zone or family',()=>{
  expect(projectedWmsRequest(bbox,10000,10000,'1.3.0','sk42','',registry,limits)).toEqual({bbox,bbox_crs:'EPSG:3857',width:10000,height:10000,version:'1.3.0',layer_count:1,family:'sk42'});
  expect(projectedWmsRequest(bbox,512,512,'1.1.1','sk42','EPSG:28407',registry,limits)?.target_crs).toBe('EPSG:28407');
  expect(projectedWmsRequest(bbox,512,512,'1.1.1','sk42','EPSG:32637',registry,limits)).toBeNull();
  expect(projectedWmsRequest(bbox,512,512,'1.1.1','sk42','',registry,WMS_LEGACY_LIMITS)).toBeNull();
 });
 it('checks exact server XY bounds and WMS1.3 axis order independently',()=>{
  const req=projectedWmsRequest(bbox,512,512,'1.3.0','sk42','EPSG:28407',registry,limits)!;
  const plan={crs:'EPSG:28407',projection:'Pulkovo 1942',zone:7,axis_order:'north_east',projected_bbox:[7400000,6000000,7410000,6010000],wms_bbox:[6000000,7400000,6010000,7410000],source_zoom:14,tile_count:16,scale_denominator:100000,warning:''};
  expect(parseProjectedWmsPlan(plan,req,registry,limits)).toEqual(plan);
  expect(parseProjectedWmsPlan({...plan,wms_bbox:plan.projected_bbox},req,registry,limits)).toBeNull();
  expect(parseProjectedWmsPlan({...plan,wms_bbox:plan.projected_bbox},{...req,version:'1.1.1'},registry,limits)).not.toBeNull();
  expect(parseProjectedWmsPlan({...plan,crs:'EPSG:28431'},req,registry,limits)).toBeNull();
 });
});
