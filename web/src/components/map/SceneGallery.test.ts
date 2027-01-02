import {describe,expect,it} from 'vitest';
import {previewTile} from './SceneGallery';
describe('bounded real regional gallery XYZ view',()=>{
 it('uses the current region rather than a fixed showcase location',()=>{
  expect(previewTile({lon:0,lat:0,zoom:16})).toEqual({z:16,x:32768,y:32768});
  const region=previewTile({lon:46.8,lat:42.7,zoom:16});
  const monaco=previewTile({lon:7.4293,lat:43.738,zoom:16});
  expect(region).not.toEqual(monaco);
  expect(region?.z).toBe(16);
 });
 it('bounds requested work and rejects invalid views',()=>{
  expect(previewTile({lon:180,lat:-90,zoom:22})).toEqual({z:22,x:4194303,y:4194303});
  expect(previewTile({lon:0,lat:0,zoom:20.9})).toEqual({z:20,x:524288,y:524288});
  expect(previewTile({lon:181,lat:0,zoom:16})).toBeNull();
  expect(previewTile({lon:0,lat:NaN,zoom:16})).toBeNull();
  expect(previewTile(undefined)).toBeNull();
 });
});
