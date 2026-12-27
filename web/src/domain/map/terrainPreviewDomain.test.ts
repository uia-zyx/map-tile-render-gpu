import {describe,expect,it} from 'vitest';
import {parsePreviewExtent} from './terrainPreviewDomain';

describe('terrain PNG georeferencing',()=>{
 it('preserves exact Web Mercator bounds without rounding',()=>{
  expect(parsePreviewExtent('[822261.7678485768,5419383.524660862,822842.9068983843,5419964.66371067]')).toEqual([822261.7678485768,5419383.524660862,822842.9068983843,5419964.66371067]);
 });
 it('rejects missing, invalid, nonnumeric, reversed or out of world extents',()=>{
  for(const input of [null,'','{}','[0,0,1]','[0,0,1,1,2]','[0,0,"1",1]','[1,0,0,1]','[0,1,1,1]','[0,0,1,1e400]','[-20037509,0,1,1]']){
   expect(parsePreviewExtent(input)).toBeNull();
  }
 });
});
