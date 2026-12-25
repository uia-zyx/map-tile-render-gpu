import {describe,it,expect} from 'vitest';
import {buildSheetRequest,centerFromBounds,parseCenter,parseSheetCaps,parseSheetPlan,pngDimensions,pngPrintResolution,validSheetTitle} from './sheetDomain';
import type {Layer} from './types';
const caps=parseSheetCaps({available:true,format:'png',templates:[
 {id:'soviet',title:'Советский',scales:[25000,50000,100000,200000],description:'Пулково'},
 {id:'european',title:'Европейский',scales:[25000,50000,100000],description:'ETRS89'},
 {id:'american',title:'Американский',scales:[24000],description:'USGS 7,5′'}
],min_pixels:1000,max_pixels:10000,min_dpi:96,max_dpi:600,max_layers:96,max_active_layers:32,orders:[{id:'saved',title:'Проект',description:'Сохранить порядок'},{id:'civil',title:'Гражданский',description:'Гидрография первой'}],max_tiles:4096,max_seconds:1800,max_concurrent:1})!;
const layer:Layer={id:'water',title:'Гидрография',kind:'geojson',visible:true,opacity:1,serverOpacity:1,min_zoom:0,max_zoom:22,style:null,override:null};
const shared={layers:['water'],priorities:[0],buffer:4};
const args={caps,template:'soviet' as const,center:[37.6,55.75] as [number,number],pixels:10000,scale:25000,dpi:300,title:'Пример',layers:[layer],renderer:'auto' as const,single:true,shared,order:'saved' as const};
describe('cartographic sheets',()=>{
 it('uses only advertised sheet capabilities and rejects invalid limits',()=>{
  expect(caps.templates.map(t=>t.id)).toEqual(['soviet','european','american']);
  expect(parseSheetCaps({...caps,available:false})).toBeNull();
  expect(parseSheetCaps({...caps,max_pixels:10001})).toBeNull();
  expect(parseSheetCaps({...caps,templates:[{id:'american',title:'USGS',scales:[],description:''}]})).toBeNull();
 });
 it('derives WGS84 center from selected EPSG3857 bounds without changing the map projection',()=>{
  expect(centerFromBounds([-10,-10,10,10])).toEqual([0,0]);
  expect(centerFromBounds([1,1,0,0])).toBeNull();
  expect(parseCenter('37.6','55.75')).toEqual([37.6,55.75]);
  expect(parseCenter('','0')).toBeNull();expect(parseCenter('181','0')).toBeNull();
 });
 it('builds exact ordered native request and refuses stale drafts or unsupported scales',()=>{
  const ready=buildSheetRequest(args);
  expect(ready.reason).toBe('');
  expect(ready.request).toEqual({template:'soviet',center:[37.6,55.75],pixels:10000,scale:25000,dpi:300,layers:['water'],order:'saved',title:'Пример',priorities:[0],buffer:4});
  expect(buildSheetRequest({...args,template:'american'}).request).toBeNull();
  expect(buildSheetRequest({...args,order:'civil'}).request?.order).toBe('civil');
  expect(buildSheetRequest({...args,center:[0,90]}).request).toBeNull();
  expect(buildSheetRequest({...args,renderer:'cpu'}).request?.renderer).toBe('cpu');
  expect(buildSheetRequest({...args,pixels:10001}).request).toBeNull();
  expect(buildSheetRequest({...args,single:false}).request).toBeNull();
  expect(buildSheetRequest({...args,shared:{...shared,preview:[{id:'water',opacity:.8}]}}).request).toBeNull();
  expect(validSheetTitle('a'.repeat(121))).toBe(false);
  expect(validSheetTitle('Тула')).toBe(true);
 });
 it('requires server plan to match the requested size, scale and DPI',()=>{
  const req=buildSheetRequest(args).request!;
  const plan={template:'soviet',crs:'EPSG:28407',projection:'Пулково 1942 / Гаусс — Крюгер',scale:25000,dpi:300,pixels:10000,map_rect:[1000,1000,8000,8000],projected_bbox:[1,2,3,4],ground_width_m:16933.3,ground_height_m:16933.3,source_zoom:16,tile_count:64,warning:'',legend_layers:['Гидрография'],render_layers:['water']};
  expect(parseSheetPlan(plan,req,caps)).toEqual(plan);
  expect(parseSheetPlan({...plan,pixels:9999},req,caps)).toBeNull();
  expect(parseSheetPlan({...plan,crs:'unknown'},req,caps)).toBeNull();
  expect(parseSheetPlan({...plan,map_rect:[1000,1000,10000,8000]},req,caps)).toBeNull();
 });
 it('verifies original PNG dimensions from IHDR without a canvas or image scaling',()=>{
  const b=new Uint8Array(24);b.set([137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82]);const dv=new DataView(b.buffer);dv.setUint32(16,10000);dv.setUint32(20,10000);
  expect(pngDimensions(b)).toEqual([10000,10000]);
  expect(pngDimensions(new Uint8Array(24))).toBeNull();
  const header=new Uint8Array(54);header.set(b);const h=new DataView(header.buffer);h.setUint32(33,9);h.setUint32(37,0x70485973);h.setUint32(41,11811);h.setUint32(45,11811);h.setUint8(49,1);
  expect(pngPrintResolution(header)).toEqual([11811,11811]);expect(pngPrintResolution(b)).toBeNull();
 });
});
