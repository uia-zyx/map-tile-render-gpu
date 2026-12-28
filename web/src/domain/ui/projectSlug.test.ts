import {describe,it,expect} from 'vitest';
import {projectSlug,availableProjectSlug} from './projectSlug';
describe('project identity is generated, not guessed on server',()=>{
 it('generates usable identifiers from Russian and Latin names',()=>{
  expect(projectSlug('  Карта Ёлка № 2 ',[])).toBe('karta-yolka-2');
  expect(projectSlug('Côte de France',[])).toBe('cote-de-france');
  expect(projectSlug('地图',[])).toBe('map');
 });
 it('avoids reserved and existing IDs without renaming them',()=>{
  expect(projectSlug('Status',['status-2'])).toBe('status-3');
  expect(projectSlug('Моя карта',['moya-karta','moya-karta-2'])).toBe('moya-karta-3');
  expect(availableProjectSlug('status',[])).toBe(false);
  expect(availableProjectSlug('demo',['demo'])).toBe(false);
  expect(availableProjectSlug('my-project_32',[])).toBe(true);
  expect(projectSlug('x'.repeat(120),[]).length).toBeLessThanOrEqual(80);
 });
});
