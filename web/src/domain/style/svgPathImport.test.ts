import {describe,it,expect} from 'vitest';
import {flattenIconPath} from './svgPathImport';
const flatten=(s:string)=>flattenIconPath(s,(x,y)=>[x,y],180);
describe('bounded path conversion',()=>{
 it('preserves relative and absolute endpoints, closure, and subdivides real quadratic/cubic segments',()=>{
  const path=flatten('M 4 12 q 8 -11 16 0 C18 20 6 20 4 12 Z')!;
  expect(path.closed).toBe(true);expect(path.points.length).toBeGreaterThan(10);
  expect(path.points[0]).toEqual([4,12]);expect(path.points.some(p=>p[0]===20&&p[1]===12)).toBe(true);
  expect(flatten('m 1 2 h 8 v 7 l -8 0 z')?.points).toEqual([[1,2],[9,2],[9,9],[1,9]]);
 });
 it('rejects unsupported commands, multiple subpaths, excess bounds, and incomplete commands',()=>{
  for(const s of ['M1 2 A10 10 0 0 0 2 3','M1 2 L3 4 M7 8 L9 10','M1 2 L3','M1 2 C 1 2 4 5 1e99 1','M1 2 L3 4 Z L8 9','M1 2 '+ 'L 3 4 '.repeat(400)])expect(flatten(s)).toBeNull();
 });
});
