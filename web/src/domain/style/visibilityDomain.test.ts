import {describe,it,expect} from 'vitest';
import {visibilityUnit,switchVisibilityUnit,clearsVisibilityConstraint} from './visibilityDomain';

describe('one authored visibility unit',()=>{
 it('preserves legacy intersections and treats actual source coverage as immutable, not a second authored gate',()=>{
  expect(visibilityUnit([0,22],[15,22],{max_scale_denominator:100000})).toBe('legacy');
  expect(visibilityUnit([2,10],[2,10],{max_scale_denominator:100000})).toBe('scale');
  expect(visibilityUnit([0,22],[0,22],{})).toBe('zoom');
  expect(visibilityUnit([0,22],[14,20],{})).toBe('zoom');
 });
 it('switches only authored constraint after a deliberate choice, never converts physical scale approximately',()=>{
  const scale={min_scale_denominator:12345,max_scale_denominator:98765};
  expect(clearsVisibilityConstraint('zoom',[0,22],[15,22],scale)).toBe(true);
  expect(clearsVisibilityConstraint('scale',[0,22],[15,22],scale)).toBe(true);
  expect(clearsVisibilityConstraint('scale',[2,10],[2,10],scale)).toBe(false);
  expect(switchVisibilityUnit('zoom',[0,22])).toEqual({min_scale_denominator:undefined,max_scale_denominator:undefined});
  expect(switchVisibilityUnit('scale',[2,10])).toEqual({min_zoom:2,max_zoom:10});
 });
});
