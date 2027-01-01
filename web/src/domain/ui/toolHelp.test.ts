import {describe,expect,it} from 'vitest';
import {helpFor,helpPosition,toolHelp} from './toolHelp';
const components=import.meta.glob<string>(['../../components/**/*.tsx','../../app/**/*.tsx'],{query:'?raw',import:'default',eager:true});
describe('contextual tool help',()=>{
 it('provides paired, truthful examples for all registered names',()=>{
  for(const entry of Object.values(toolHelp)){for(const value of [entry.title,entry.description,entry.before,entry.after]){expect(value).toHaveLength(2);expect(value.every(v=>v.trim().length>0)).toBe(true);}expect(entry.before).not.toEqual(entry.after);}
  for(const source of Object.values(components))for(const m of source.matchAll(/data-tool-help="([^"]+)"/g))expect(helpFor(m[1]),m[1]).toBeDefined();
  expect(helpFor('constructor')).toBeUndefined();expect(helpFor('__proto__')).toBeUndefined();expect(helpFor(undefined)).toBeUndefined();
 });
 it('registers specific point, composition and label tool examples',()=>{
  const keys=['class-symbols','compact-signs','monochrome-symbols','fallback-symbol','point-outline','outline-width','layer-opacity','blend-preview','style-apply','label-offset','label-repeat'];
  for(const key of keys)expect(helpFor(key),key).toBeDefined();
  expect(new Set(keys.slice(0,6).map(key=>helpFor(key)?.visual)).size).toBe(6);
  for(const [path,source] of Object.entries(components))if(/(?:StyleEditor|CompositionOptions|GeneralizationOptions|PointDeclutterOptions)\.tsx$/.test(path))
   for(const m of source.matchAll(/\bhelp="([^"]+)"/g))expect(helpFor(m[1]),m[1]).toBeDefined();
 });
 it('keeps the overlay inside desktop, narrow touch, and landscape viewports',()=>{
  for(const [vw,vh] of [[1440,900],[390,844],[320,640],[768,430]]){
   const w=Math.min(304,vw-16),h=Math.min(256,vh-16);
   for(const a of [{left:0,right:30,top:0,bottom:32},{left:vw-30,right:vw,top:vh-32,bottom:vh},{left:vw/2-20,right:vw/2+20,top:vh/2-16,bottom:vh/2+16}]){
    const p=helpPosition(a,w,h,vw,vh);expect(p.left).toBeGreaterThanOrEqual(8);expect(p.top).toBeGreaterThanOrEqual(8);expect(p.left+w).toBeLessThanOrEqual(vw-8);expect(p.top+h).toBeLessThanOrEqual(vh-8);
   }
  }
 });
});

