import {describe,it,expect} from 'vitest';
import {validRegionalRequest,attachOnlineImagery,onlineImageryCredit,newestSource,dateAvailable,type ImageryDates} from './onlineImagery';
import type {ProjectDraft} from '../types';
const date='2025-08-01',asset={path:'images/uploads/nasa-gibs-modis-terra-2025-08-01-a1b2c3d4e5f67890.tif',size_bytes:50000};
const project:ProjectDraft={title:'Map',sources:[],nodes:[]};
describe('online imagery',()=>{
 it('passes exact Mercator bounds and a calendar-checked date, rejects arbitrary URL/date and invalid bounds',()=>{
  expect(validRegionalRequest([5e6,5.3e6,5.1e6,5.4e6],date)).toEqual({date,bbox:[5e6,5.3e6,5.1e6,5.4e6]});
  expect(validRegionalRequest([0,0,1,1],'2025-02-29')).toBeNull();
  expect(validRegionalRequest([0,0,1,1],'2025-08-01&URL=http://localhost')).toBeNull();
  expect(validRegionalRequest([100,0,0,1],date)).toBeNull();
 });
 it('adds hidden physical raster only, reuses existing source and preserves normal layers',()=>{
  const a=attachOnlineImagery(project,asset,date);
  expect(a.draft.sources[0]).toMatchObject({kind:'asset',path:asset.path});
  expect(a.draft.nodes[0]).toMatchObject({kind:'layer',visible:false,title:'NASA GIBS · Terra MODIS · '+date});
  expect(attachOnlineImagery(a.draft,asset,date)).toEqual(a);
  expect(onlineImageryCredit(a.draft,a.layerId)).toContain(date);
  expect(onlineImageryCredit(a.draft,'none')).toBe('');
 });
 it('selects most recently published source then finer resolution, skips gaps and attaches each allowlisted provider',()=>{
  const mk=(id:ImageryDates['dataset']['id'],latest:string,nominal_m:number):ImageryDates=>({dataset:{id,title_ru:id,title_en:id,attribution:'NASA',source_url:'https://nasa.gov'},nominal_m,latest,dates:[latest],ranges:[{start:latest,end:latest}]});
  const terra=mk('nasa-gibs-modis-terra','2026-12-02',250),aqua=mk('nasa-gibs-modis-aqua','2027-01-02',250),noaa=mk('nasa-gibs-viirs-noaa20','2027-01-02',375);
  expect(newestSource([terra,noaa,aqua])).toBe(aqua);expect(dateAvailable(terra,'2026-12-30')).toBe(false);expect(dateAvailable(aqua,aqua.latest)).toBe(true);
  for(const s of [terra,noaa,aqua]){const next=attachOnlineImagery(project,{...asset,path:`images/uploads/${s.dataset.id}-${s.latest}-a1b2c3d4e5f67890.tif`},s.latest);expect(onlineImageryCredit(next.draft,next.layerId)).toContain(s.latest);}
 });
 it('does not trust arbitrary URLs or mismatched asset names/dates',()=>{
  for(const path of ['https://localhost/a.tif','images/uploads/nasa-gibs-modis-terra-2025-08-01-not-a-hash.tif','images/uploads/nasa-gibs-modis-terra-2025-08-02-a1b2c3d4e5f67890.tif']){
   expect(()=>attachOnlineImagery(project,{...asset,path},date)).toThrow('не подтвердил');
  }
 });
});
