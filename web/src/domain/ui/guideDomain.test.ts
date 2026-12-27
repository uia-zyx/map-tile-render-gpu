/// <reference types="vite/client" />
import docs from '../../../docs.html?raw';
import docsEn from '../../../docs.en.html?raw';
import {formatTranslation} from '../../i18n';
import {describe,expect,it} from 'vitest';
import {GUIDE_LESSONS,guideAction,guideDocsHref,readGuideGoal,searchGuide} from './guideDomain';

describe('studio guide',()=>{
 it('offers every real workflow with a unique ID and a concrete sequence',()=>{
  expect(new Set(GUIDE_LESSONS.map(lesson=>lesson.id)).size).toBe(GUIDE_LESSONS.length);
  expect(GUIDE_LESSONS.map(lesson=>lesson.id)).toEqual(['projects','data','layers','style','drawing','terrain','modes','export','legend','ai']);
  for(const lesson of GUIDE_LESSONS)expect(lesson.steps.length).toBeGreaterThanOrEqual(3);
 });
 it('searches Russian and technical terms with case, whitespace and ё normalization',()=>{
  expect(searchGuide('')).toEqual(GUIDE_LESSONS);
  expect(searchGuide('ЗАГРУЗИТЬ   GeoJSON').some(lesson=>lesson.id==='data')).toBe(true);
  expect(searchGuide('слоев').some(lesson=>lesson.id==='layers')).toBe(true);
  expect(searchGuide('SVG').some(lesson=>lesson.id==='drawing')).toBe(true);
  expect(searchGuide('вершины').map(lesson=>lesson.id)).toEqual(['drawing']);
  expect(searchGuide('manifest.json').map(lesson=>lesson.id)).toEqual(['export']);
  expect(searchGuide('несуществующая функция xyzxyz')).toEqual([]);
 });
 it('only accepts known guide links, preserving project in docs URL',()=>{
  expect(readGuideGoal('?project=regional-example&guide=terrain')).toBe('terrain');
  expect(readGuideGoal('?guide=__proto__')).toBeNull();
  expect(readGuideGoal('?guide=https%3A%2F%2Fexample.com')).toBeNull();
  expect(readGuideGoal('?project=regional-example')).toBeNull();
  expect(guideDocsHref('regional-style')).toBe('/docs?project=regional-style');
  expect(guideDocsHref('status')).toBe('/docs');
  expect(guideDocsHref('x&guide=ai')).toBe('/docs');
 });
 it('routes contextual actions without trying to save a project or edit an unsupported layer',()=>{
  const ready={hasProject:true,hasLayer:true,hasVector:true};
  const empty={hasProject:false,hasLayer:false,hasVector:false};
  const get=(id:string)=>GUIDE_LESSONS.find(lesson=>lesson.id===id)!;
  for(const lesson of GUIDE_LESSONS)expect(guideAction(lesson,ready).target).toBe(lesson.target);
  expect(guideAction(get('data'),empty)).toMatchObject({target:'projects',reason:expect.any(String)});
  expect(guideAction(get('style'),empty)).toMatchObject({target:'layers',reason:expect.any(String)});
  expect(guideAction(get('drawing'),{...ready,hasVector:false})).toMatchObject({target:'layers',reason:expect.any(String)});
  expect(guideAction(get('export'),empty).target).toBe('export');
 });
});

it('keeps the existing documentation anchors and maps every quick link to a real guide topic',()=>{
 for(const id of ['start','api','sources','style','projects','export','ai','hillshade','terrain-preview','scale-denominator','limits'])expect(docs).toContain('id="'+id+'"');
 const targets=[...docs.matchAll(/class="guide-card" href="\/studio\?guide=([^"]+)"/g)].map(match=>match[1]);
 expect(targets).toEqual(GUIDE_LESSONS.map(lesson=>lesson.id));
 expect(docs).toContain('id="guide-search"');
 expect(docs).toContain('Документация движка');
});

it('localizes every guide step and searches both languages without mutating workflow IDs',()=>{
 const t=(key:string)=>formatTranslation(key,{},'en');
 const en=searchGuide('',t);
 expect(en.map(lesson=>lesson.id)).toEqual(GUIDE_LESSONS.map(lesson=>lesson.id));
 expect(en.map(lesson=>lesson.target)).toEqual(GUIDE_LESSONS.map(lesson=>lesson.target));
 for(const item of en){
  expect([item.title,item.description,item.keywords,...item.steps,item.note??''].join(' ')).not.toMatch(/[А-Яа-яЁё]/);
  const action=guideAction(item,{hasProject:true,hasLayer:true,hasVector:true});
  expect(t(action.label)).not.toMatch(/[А-Яа-яЁё]/);
 }
 expect(searchGuide('draw symbol',t).map(item=>item.id)).toContain('drawing');
 expect(searchGuide('выгрузить карту',t).map(item=>item.id)).toContain('export');
 expect(guideDocsHref('regional-style','en')).toBe('/docs?project=regional-style&lang=en');
 expect(guideDocsHref('status','en')).toBe('/docs?lang=en');
 expect(docsEn).toContain('<html lang="en">');
 for(const id of ['start','api','sources','style','projects','export','ai','hillshade','terrain-preview','scale-denominator','limits'])expect(docsEn).toContain('id="'+id+'"');
 const targets=[...docsEn.matchAll(/class="guide-card" href="\/studio\?guide=([^"]+)"/g)].map(match=>match[1]);
 expect(targets).toEqual(GUIDE_LESSONS.map(lesson=>lesson.id));
});
