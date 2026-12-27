import {describe,it,expect} from 'vitest';
import {mvtLayerEligible,mvtTileUrl,vectorPreviewPlan,vectorZoomWindow} from './vectorPreviewDomain';
import {tileScaleDenominator} from '..';
import {defaultStyle} from '../project/projectEditDomain';
import type {Layer} from '../types';
const base:Layer={id:'a',title:'A',kind:'postgis',visible:true,opacity:1,serverOpacity:1,min_zoom:0,max_zoom:22,mvtEligible:true,style:defaultStyle(),override:null};
describe('explicit client MVT preview',()=>{
 it('uses only server-saved eligible geometry; advanced styles use explicit PNG fallback',()=>{
  const masked={...base,id:'mask',mvtEligible:false};const raster={...base,id:'relief',kind:'hillshade',style:null,mvtEligible:false};
  const p=vectorPreviewPlan([masked,base,raster,{...base,id:'hidden',visible:false},{...base,id:'zero',opacity:0}],true,14);
  expect(p.reason).toBe('');expect(p.visible.map(l=>l.id)).toEqual(['mask','a','relief']);expect(p.vectors.map(l=>l.id)).toEqual(['a']);expect(p.rasters.map(l=>l.id)).toEqual(['mask','relief']);
  expect(mvtLayerEligible({...base,override:defaultStyle()})).toBe(false);expect(mvtLayerEligible({...base,kind:'raster'})).toBe(false);
  expect(mvtTileUrl('layer xyz','/api/projects/m')).toBe('/api/projects/m/mvt/layer%20xyz/{z}/{x}/{y}.pbf');
 });
 it('blocks unsupported blend, style drafts, disabled server and no eligible geometry instead of silently switching modes',()=>{
  expect(vectorPreviewPlan([base],false).reason).toContain('выключены');expect(vectorPreviewPlan([{...base,override:defaultStyle()}],true).reason).toContain('Сохраните');
  expect(vectorPreviewPlan([base,{...base,id:'b',blend_mode:'multiply'}],true).reason).toContain('смешивания');
  expect(vectorPreviewPlan([{...base,mvtEligible:false}],true).reason).toContain('Нет совместимых');
  const many=Array.from({length:17},(_,i)=>({...base,id:'a'+i}));expect(vectorPreviewPlan(many,true,10).reason).toContain('максимум 16');expect(vectorPreviewPlan(many,true).reason).toBe('');
 });
 it('honors server effective scale/zoom gate, allows only one nearest zoom window with no overzoom',()=>{
  const l={...base,min_zoom:5,max_zoom:7,min_scale_denominator:tileScaleDenominator(7),max_scale_denominator:tileScaleDenominator(5)};
  expect(vectorPreviewPlan([l],true,5).vectors.length).toBe(1);expect(vectorPreviewPlan([l],true,6).vectors.length).toBe(1);expect(vectorPreviewPlan([l],true,7).vectors.length).toBe(0);expect(vectorPreviewPlan([l],true,8).vectors.length).toBe(0);
  const a=vectorZoomWindow(6),b=vectorZoomWindow(7);expect(a.maxZoom).toBeLessThan(b.minZoom);expect(a.z).toBe(6);expect(vectorZoomWindow(99).z).toBe(22);
 });
});
