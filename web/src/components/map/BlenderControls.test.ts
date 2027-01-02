import {describe,expect,it} from 'vitest';
import {centerXyz} from './BlenderControls';
describe('Blender centre-tile selection',()=>{
 it('uses the actual centre tile and integer zoom',()=>{expect(centerXyz({lon:7.425,lat:43.736,zoom:16.5})).toEqual({z:16,x:34119,y:23896})});
 it('rejects unsupported zooms and invalid coordinates instead of silently resampling',()=>{for(const view of [{lon:0,lat:0,zoom:10},{lon:0,lat:0,zoom:23},{lon:0,lat:90,zoom:16},{lon:NaN,lat:0,zoom:16}])expect(centerXyz(view)).toBeNull()});
 it('wraps world copies consistently',()=>{expect(centerXyz({lon:360,lat:0,zoom:11})).toEqual({z:11,x:1024,y:1024})});
});
