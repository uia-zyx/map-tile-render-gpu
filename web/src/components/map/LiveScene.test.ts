import {describe,it,expect} from 'vitest';
import {sceneTile,sceneView} from './LiveScene';
describe('live 3D source area navigation',()=>{
 it('uses the entire server supported XYZ range, clamping only outside it',()=>{
  expect(sceneTile({lon:7.4293,lat:43.738,zoom:22}).z).toBe(22);expect(sceneTile({lon:7.4293,lat:43.738,zoom:0}).z).toBe(11);expect(sceneTile({lon:7.4293,lat:43.738,zoom:16})).toEqual({z:16,x:34120,y:23896});
 });
 it('reports the actual tile geographic center and roundtrips across zoom and wrapping',()=>{
  for(const z of [11,14,18,22])for(const x of [0,2**z-1,Math.floor(2**z*.54)])for(const y of [0,2**z-1,Math.floor(2**z*.34)]){const tile={z,x,y};const v=sceneView(tile);expect(sceneTile(v)).toEqual(tile)}
 });
});
