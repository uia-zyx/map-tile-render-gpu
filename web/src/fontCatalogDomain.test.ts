import {describe,it,expect} from 'vitest';
import {availableFonts,fontKey,normalizeFont} from './domain';
import {filterFontCatalog,fontDisplayName,fontPreviewUrl,normalizeFontCatalog} from './fontCatalogDomain';
import type {FontFace} from './types';
const faces:FontFace[]=[{font_family:'dejavu_sans_condensed',font_weight:'regular',font_slant:'normal'},{font_family:'liberation_mono',font_weight:'bold',font_slant:'italic'},{font_family:'noto_serif',font_weight:'bold',font_slant:'normal'}];
const raw=[{face:faces[0],family_name:'DejaVu Sans Condensed',category:'condensed',package:'fonts-dejavu-extra',license:'Bitstream Vera / DejaVu',scripts:['Latn','Cyrl']},{face:faces[1],family_name:'Liberation Mono',category:'mono',package:'fonts-liberation2',license:'SIL OFL 1.1',scripts:['Latn','Cyrl']},{face:faces[2],family_name:'Noto Serif',category:'serif',package:'fonts-noto-core',license:'SIL OFL 1.1',scripts:['Latn','Cyrl']}];
describe('server font library',()=>{
 it('round trips extended allowed faces without accepting arbitrary paths or fonts',()=>{
  expect(faces.map(f=>normalizeFont(f,false))).toEqual(faces);
  expect(normalizeFont({font_family:'file:///tmp/evil.ttf'})).toBeNull();
  expect(fontDisplayName(faces[1])).toBe('Liberation Mono · Полужирный · Курсив');
  expect(fontPreviewUrl(faces[1])).toBe('/fonts/preview?font_family=liberation_mono&font_weight=bold&font_slant=italic');
 });
 it('only presents actually advertised faces, deduplicates and requires script metadata',()=>{
  expect(normalizeFontCatalog([...raw,{...raw[0]},{...raw[1],scripts:['Cyrl']},{...raw[1],category:'__proto__'}],faces.slice(0,2)).map(e=>fontKey(e.face))).toEqual(faces.slice(0,2).map(fontKey));
  expect(normalizeFontCatalog([{...raw[1],scripts:['Cyrl']}],faces)).toEqual([]);
 });
 it('filters family, script, category, weight and slant together',()=>{
  const all=normalizeFontCatalog(raw,faces);
  expect(filterFontCatalog(all,'LIBERATION курсив','mono','bold','italic')).toEqual([all[1]]);
  expect(filterFontCatalog(all,'кириллица','all','bold','all')).toEqual(all.slice(1));
  expect(filterFontCatalog(all,'без совпадений','all','all','all')).toEqual([]);
 });
 it('strictly admits a mounted historical face with the actual internal name and no fabricated variants',()=>{
  const face:FontFace={font_family:'historical_ch122',font_weight:'bold',font_slant:'normal'};
  expect(normalizeFont(face,false)).toEqual(face);
  expect(normalizeFont({...face,font_weight:'regular'},false)).toBeNull();
  const entry={face,family_name:'Local Ч-122',category:'condensed',package:'Operator-provided Ch122.ttf',license:'Verify publisher license; not bundled',scripts:['Latn','Cyrl'],installed_name:'DejaVu Sans Condensed Bold'};
  expect(normalizeFontCatalog([entry],[face])[0].installed_name).toBe(entry.installed_name);
  expect(normalizeFontCatalog([entry],[])).toEqual([]);
 });
 it('retains all forty possible installed faces, not just the first twenty',()=>{
  const families:FontFace['font_family'][]=['dejavu_sans','dejavu_serif','liberation_sans','liberation_serif','noto_sans','dejavu_sans_condensed','dejavu_serif_condensed','dejavu_sans_mono','liberation_mono','noto_serif'];
  const all=families.flatMap(font_family=>(['regular','bold'] as const).flatMap(font_weight=>(['normal','italic'] as const).map(font_slant=>({font_family,font_weight,font_slant}))));
  expect(availableFonts(all)).toEqual(all);expect(all).toHaveLength(40);
 });
});
