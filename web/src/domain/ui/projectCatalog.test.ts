import {describe,expect,it} from 'vitest';
import {projectCatalog,PRIMARY_PHOTO_PROJECT,LEGACY_PHOTO_PROJECTS} from './projectCatalog';
const project=(id:string)=>({id,title:'Project '+id});
describe('project catalog',()=>{
 const all=[project('example-tegola-base'),...Array.from(LEGACY_PHOTO_PROJECTS,project),project(PRIMARY_PHOTO_PROJECT),project('scene-my-custom'),project('example-us-topo')];
 it('shows a single primary photo project and all custom and 2D projects',()=>{
  const c=projectCatalog(all,'');
  expect(c.primary?.id).toBe(PRIMARY_PHOTO_PROJECT);
  expect(c.regular.map(x=>x.id)).toEqual(['example-tegola-base','scene-my-custom','example-us-topo']);
  expect(c.legacy).toEqual([]);expect(c.hiddenCount).toBe(15);
 });
 it('keeps the active historical project selectable without opening its siblings',()=>{
  const c=projectCatalog(all,'scene-frost');
  expect(c.currentLegacy?.id).toBe('scene-frost');expect(c.hiddenCount).toBe(14);
  expect(c.regular.some(x=>x.id==='scene-frost')).toBe(false);
 });
 it('restores every old project without duplicating the active option',()=>{
  const c=projectCatalog(all,'scene-frost',true);
  expect(c.legacy).toHaveLength(15);expect(c.currentLegacy).toBeUndefined();expect(c.hiddenCount).toBe(0);
  expect(c.legacy.filter(x=>x.id==='scene-frost')).toHaveLength(1);
 });
 it('does not hide anything on servers without a primary photo project',()=>{
  const old=all.filter(x=>x.id!==PRIMARY_PHOTO_PROJECT);
  const c=projectCatalog(old,'scene-frost');
  expect(c.regular).toEqual(old);expect(c.hiddenCount).toBe(0);
 });
});
