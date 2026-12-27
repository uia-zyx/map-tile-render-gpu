import {describe,it,expect} from 'vitest';
import {defaultRasterDisplay,validRasterDisplay} from './rasterDisplayDomain';
import {failureCodes} from '../render/renderDiagnosticsDomain';
describe('Raster appearance',()=>{
 it('validates explicit source bands and range separately from automatic display',()=>{
  const s=defaultRasterDisplay();expect(validRasterDisplay(s)).toBe(true);
  expect(validRasterDisplay({...s,black:-1})).toBe(false);
  expect(validRasterDisplay({...s,bands:[4,3,2],black:-100,white:10000})).toBe(true);
  expect(validRasterDisplay({...s,bands:[0,1,1]})).toBe(false);
  expect(validRasterDisplay({...s,bands:[1,1,65]})).toBe(false);
  expect(validRasterDisplay({...s,white:0})).toBe(false);
  expect(validRasterDisplay({...s,gamma:NaN})).toBe(false);
  expect(validRasterDisplay({...s,transparent_rgb:[0,255,1]})).toBe(true);
  expect(validRasterDisplay({...s,transparent_rgb:[256,0,0]})).toBe(false);
  expect(failureCodes).toContain('raster_bands_unavailable');
 });
});
