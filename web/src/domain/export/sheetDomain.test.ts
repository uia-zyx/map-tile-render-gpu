import {describe,it,expect} from 'vitest';
import {buildSheetRequest,centerFromBounds,parseCenter,parseSheetCaps,parseSheetPlan,parseSheetProgress,pngDimensions,pngPrintResolution,validPdfFile,validSheetTitle} from './sheetDomain';
import type {Layer} from '../types';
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
 it('validates actual native export progress without inventing a percentage',()=>{
  expect(parseSheetCaps({...caps,job_progress:true})?.job_progress).toBe(true);
  expect(parseSheetCaps({...caps,job_progress:'true'})).toBeNull();
  const native={stage:'native',completed:30,total:575,cancelled:false};
  expect(parseSheetProgress(native,4096)).toEqual(native);
  expect(parseSheetProgress({...native,completed:576},4096)).toBeNull();
  expect(parseSheetProgress({...native,stage:'layout'},4096)).toBeNull();
  expect(parseSheetProgress({...native,stage:'layout',completed:575},4096)?.stage).toBe('layout');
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
 it('requires an advertised hybrid PDF capability and preserves PNG by default',()=>{
  expect(buildSheetRequest({...args,format:'pdf'}).request).toBeNull();
  expect(parseSheetCaps({...caps,formats:['pdf']})).toBeNull();
  expect(parseSheetCaps({...caps,formats:['png','zip']})).toBeNull();
  const pdfCaps=parseSheetCaps({...caps,formats:['png','pdf']})!;
  const request=buildSheetRequest({...args,caps:pdfCaps,format:'pdf',legendPage:true}).request!;
  expect(request.format).toBe('pdf');expect(request.legend_page).toBe(true);
  expect(buildSheetRequest({...args,caps:pdfCaps}).request?.format).toBeUndefined();
  const plan={template:'soviet',crs:'EPSG:28407',projection:'Пулково',scale:25000,dpi:300,pixels:10000,map_rect:[1000,1000,8000,8000],projected_bbox:[1,2,3,4],ground_width_m:16933.3,ground_height_m:16933.3,source_zoom:16,tile_count:64,warning:'',legend_layers:['Гидрография'],render_layers:['water']};
  expect(parseSheetPlan(plan,request,pdfCaps)).toBeNull();
  expect(parseSheetPlan({...plan,output_format:'pdf',legend_page:false},request,pdfCaps)).toBeNull();
  expect(parseSheetPlan({...plan,output_format:'pdf',legend_page:true},request,pdfCaps)).not.toBeNull();
  const enc=new TextEncoder();
  expect(validPdfFile(enc.encode('%PDF-1.7'),enc.encode('xref\n%%EOF\n'))).toBe(true);
  expect(validPdfFile(enc.encode('%PDF-1.7'),enc.encode('broken'))).toBe(false);
  expect(validPdfFile(enc.encode('<html>'),enc.encode('%%EOF'))).toBe(false);
 });
 it('requires server plan to match the requested size, scale and DPI',()=>{
  const req=buildSheetRequest(args).request!;
  const plan={template:'soviet',crs:'EPSG:28407',projection:'Пулково 1942 / Гаусс — Крюгер',scale:25000,dpi:300,pixels:10000,map_rect:[1000,1000,8000,8000],projected_bbox:[1,2,3,4],ground_width_m:16933.3,ground_height_m:16933.3,source_zoom:16,tile_count:64,warning:'',legend_layers:['Гидрография'],render_layers:['water']};
  expect(parseSheetPlan(plan,req,caps)).toEqual(plan);
  expect(parseSheetPlan({...plan,pixels:9999},req,caps)).toBeNull();
  expect(parseSheetPlan({...plan,crs:'unknown'},req,caps)).toBeNull();
  expect(parseSheetPlan({...plan,map_rect:[1000,1000,10000,8000]},req,caps)).toBeNull();
 });
 it('accepts derived DPI only for an advertised indexed series and exact chosen CRS',()=>{
  const seriesCaps=parseSheetCaps({...caps,series_modes:['auto','custom'],min_actual_dpi:36})!;
  const registry=[{crs:'EPSG:28407',family:'sk42' as const,zone:7,projection:'Пулково',axis_order:'north_east' as const,central_meridian:39,area:{west:36,south:0,east:42,north:80,name:'Зона 7'}}];
  const req=buildSheetRequest({...args,caps:seriesCaps,projectionFamily:'sk42',projectionCrs:'EPSG:28407',registry,series:'auto'}).request!;
  expect(req.series).toBe('auto');expect(req.crs).toBe('EPSG:28407');
  const plan={template:'soviet',crs:'EPSG:28407',projection:'Пулково',scale:25000,dpi:120,requested_dpi:300,pixels:10000,map_rect:[1000,1000,8000,8000],projected_bbox:[1,2,3,4],ground_width_m:40000,ground_height_m:40000,source_zoom:16,tile_count:64,warning:'',legend_layers:['Гидрография'],render_layers:['water'],series:'sk42_indexed',sheet_index:'N-37-X',geographic_bounds:[37,55,37.5,55.25]};
  expect(parseSheetPlan(plan,req,seriesCaps,registry)).toEqual(plan);
  expect(parseSheetPlan({...plan,dpi:35},req,seriesCaps,registry)).toBeNull();
  expect(parseSheetPlan({...plan,requested_dpi:299},req,seriesCaps,registry)).toBeNull();
  expect(parseSheetPlan({...plan,crs:'EPSG:28408'},req,seriesCaps,registry)).toBeNull();
  const custom=buildSheetRequest({...args,caps:seriesCaps,series:'custom'}).request!;
  expect(parseSheetPlan({...plan,series:'custom_metric',sheet_index:null},custom,seriesCaps)).toBeNull();
  expect(parseSheetPlan({...plan,dpi:300,series:'custom_metric',sheet_index:null},custom,seriesCaps)).not.toBeNull();
 });
 it('verifies original PNG dimensions from IHDR without a canvas or image scaling',()=>{
  const b=new Uint8Array(24);b.set([137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82]);const dv=new DataView(b.buffer);dv.setUint32(16,10000);dv.setUint32(20,10000);
  expect(pngDimensions(b)).toEqual([10000,10000]);
  expect(pngDimensions(new Uint8Array(24))).toBeNull();
  const header=new Uint8Array(54);header.set(b);const h=new DataView(header.buffer);h.setUint32(33,9);h.setUint32(37,0x70485973);h.setUint32(41,11811);h.setUint32(45,11811);h.setUint8(49,1);
  expect(pngPrintResolution(header)).toEqual([11811,11811]);expect(pngPrintResolution(b)).toBeNull();
 });
});
