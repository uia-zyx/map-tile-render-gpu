import {describe,expect,it} from 'vitest';
import {defaultHillshadeSettings,changeHillshadeMode,validHillshadeSettings} from './hillshadeDomain';
describe('hillshade settings',()=>{
 it('preserves independent defaults',()=>{expect(defaultHillshadeSettings()).toEqual({mode:'multidirectional',algorithm:'horn',z_factor:1,compute_edges:true});expect(defaultHillshadeSettings(true)).toEqual({mode:'regular',algorithm:'horn',z_factor:1,compute_edges:false,scale:1});});
 it('clears only incompatible angles',()=>{const s={...defaultHillshadeSettings(true),azimuth:30,altitude:60};expect(changeHillshadeMode(s,'igor')).toEqual({...defaultHillshadeSettings(true),mode:'igor',azimuth:30});expect(changeHillshadeMode(s,'multidirectional')).toEqual({...defaultHillshadeSettings(true),mode:'multidirectional',altitude:60});});
 it('rejects invalid and ignored settings',()=>{const s=defaultHillshadeSettings();for(const t of [{...s,azimuth:90},{...s,z_factor:NaN},{...s,z_factor:0},{...s,scale:1001},{...s,altitude:91},{...s,mode:'igor' as const,altitude:45}])expect(validHillshadeSettings(t)).toBe(false);expect(validHillshadeSettings({...s,altitude:90,scale:.01,z_factor:100})).toBe(true);});
});
