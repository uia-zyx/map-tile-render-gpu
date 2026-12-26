import {describe,it,expect} from 'vitest';
import {buildProjectedShape,shapeTools,shapePointCount,type ShapeTool} from './drawingShapes';
const polygon=(tool:ShapeTool,points:number[][])=>{
 const s=buildProjectedShape(tool,points);expect(s?.type).toBe('Polygon');
 if(s?.type!=='Polygon')throw Error('polygon expected');return s.coordinates[0];
};
describe('projected drawing shapes',()=>{
 it('exposes only compatible tools and deterministic bounded rings',()=>{
  expect(shapeTools('point')).toEqual([]);expect(shapeTools('line')).toEqual(['arc']);
  expect(shapeTools('polygon')).toEqual(['circle','ellipse','rectangle','rotated_rectangle','hexagon']);
  expect(shapePointCount('rotated_rectangle')).toBe(3);
  const c=polygon('circle',[[100,200],[130,240]]);expect(c).toHaveLength(65);expect(c[0]).toEqual(c.at(-1));expect(c.every(p=>Math.abs(Math.hypot(p[0]-100,p[1]-200)-50)<1e-8)).toBe(true);
  const e=polygon('ellipse',[[0,0],[20,10]]);expect(e).toHaveLength(65);expect(Math.max(...e.map(p=>p[0]))).toBeCloseTo(20);expect(Math.max(...e.map(p=>p[1]))).toBeCloseTo(10);
  expect(polygon('rectangle',[[1,2],[8,6]])).toEqual([[1,2],[8,2],[8,6],[1,6],[1,2]]);
  const rotated=polygon('rotated_rectangle',[[0,0],[4,4],[0,8]]);expect(rotated[2][0]).toBeCloseTo(0);expect(rotated[2][1]).toBeCloseTo(8);expect(rotated[3][0]).toBeCloseTo(-4);expect(rotated[3][1]).toBeCloseTo(4);
  expect(polygon('hexagon',[[0,0],[10,0]])).toHaveLength(7);
 });
 it('arc passes through all 3 controls, including clockwise and long arc',()=>{
  for(const controls of [[[0,0],[10,10],[20,0]],[[20,0],[10,10],[0,0]],[[10,0],[-10,0],[0,-10]]]){
   const s=buildProjectedShape('arc',controls);expect(s?.type).toBe('LineString');if(s?.type!=='LineString')throw Error('line expected');
   expect(s.coordinates[0]).toEqual(controls[0]);expect(s.coordinates.at(-1)).toEqual(controls[2]);expect(s.coordinates).toContainEqual(controls[1]);
   expect(s.coordinates.length).toBeGreaterThan(3);expect(s.coordinates.length).toBeLessThanOrEqual(75);
  }
 });
 it('rejects duplicate, collinear, bounds and nonfinite controls without inventing geometry',()=>{
  expect(buildProjectedShape('arc',[[0,0],[10,10],[20,20]])).toBeNull();
  expect(buildProjectedShape('rectangle',[[0,0],[0,10]])).toBeNull();
  expect(buildProjectedShape('ellipse',[[0,0],[10,0]])).toBeNull();
  expect(buildProjectedShape('rotated_rectangle',[[0,0],[10,0],[20,0]])).toBeNull();
  expect(buildProjectedShape('circle',[[0,0],[0,0]])).toBeNull();
  expect(buildProjectedShape('circle',[[20037500,0],[20037400,0]])).toBeNull();
  expect(buildProjectedShape('circle',[[0,0],[NaN,10]])).toBeNull();
 });
});
