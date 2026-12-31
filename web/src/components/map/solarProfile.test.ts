import {describe,it,expect} from 'vitest';
import {defaultObliqueCamera,obliqueParams} from './ObliqueControls';
import {normalizeSolar,solarDirection,solarPresets,solarProfiles} from './solarProfile';
import {normalizeAtmosphere} from './liveAtmosphere';

describe('shared physical solar profiles',()=>{
 it('converts engine east/north/up to glTF east/up/-north with exact elevations and opposed dawn/sunset directions',()=>{
  const dawn=solarDirection('dawn'),sunset=solarDirection('sunset'),bright=solarDirection('bright');
  expect(Math.asin(dawn[1])*180/Math.PI).toBeCloseTo(20,5);expect(Math.asin(sunset[1])*180/Math.PI).toBeCloseTo(18,5);expect(Math.asin(bright[1])*180/Math.PI).toBeCloseTo(75,5);
  expect(dawn[0]).toBeGreaterThan(0);expect(dawn[2]).toBeLessThan(0);expect(sunset[0]).toBeLessThan(0);expect(sunset[2]).toBeGreaterThan(0);expect(Math.hypot(...dawn)).toBeCloseTo(1);expect(solarProfiles.sunset.direct[2]).toBeLessThan(solarProfiles.dawn.direct[2]);
 });
 it('the same validated preset travels into native URL and Live state',()=>{for(const lighting of solarPresets){expect(normalizeAtmosphere({lighting}).lighting).toBe(lighting);expect(obliqueParams({...defaultObliqueCamera,lighting},[]).get('lighting')).toBe(lighting);}expect(normalizeSolar('bogus')).toBe('day');});
});
