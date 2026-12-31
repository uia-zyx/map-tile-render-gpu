import {describe,it,expect} from 'vitest';
import {getTemplateVariants,visualPaintKey,materializeTemplateVariant,filterTemplateVariants} from './styleTemplateVariants';
import {normalizeStyle} from '..';
import {exportTemplate,importTemplate} from './styleTemplateDomain';
const capabilities={symbol:true,dash:true,casing:true,hatch:true};
describe('generated appearance library',()=>{
 it('exposes over ten thousand native unique recipes without duplicate visible paint',()=>{
  const all=getTemplateVariants();
  expect(all.length).toBeGreaterThan(10000);expect(new Set(all.map(v=>v.id)).size).toBe(all.length);
  const keys=new Set<string>();
  for(const v of all){
   const p=materializeTemplateVariant(v),n=normalizeStyle(p.style);
   // Exercise every round trip, but avoid >50,000 matcher allocations
   // while the same CI runner is compiling/rendering other jobs.
   if(n===null)throw new Error('Invalid template: '+p.id);
   if(importTemplate(exportTemplate(p)!)===null)throw new Error('Invalid export/import: '+p.id);
   const key=visualPaintKey(p.style,p.geometry);if(keys.has(key))throw new Error('Duplicate visible paint: '+p.id);keys.add(key);
  }
  expect(keys.size).toBe(all.length);expect(getTemplateVariants()).toBe(all);
  console.info('TEMPLATE_VARIANTS_OK',all.length,'descriptors only');
 },20000);
 it('queries categories, palette, geometry, capabilities and both languages',()=>{
  const base={geometry:'line' as const,category:'transport' as const,palette:'atlas',capabilities,query:'road atlas'};
  expect(filterTemplateVariants(base).length).toBeGreaterThan(0);
  expect(filterTemplateVariants({...base,query:'дорога атлас'}).length).toBeGreaterThan(0);
  expect(filterTemplateVariants({...base,capabilities:{...capabilities,casing:false,dash:false}}).every(v=>!v.casing&&!v.dash)).toBe(true);
  expect(filterTemplateVariants({...base,query:'impossible-no-such-recipe'})).toEqual([]);
 });
});
