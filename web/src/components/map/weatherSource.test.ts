import {describe,it,expect} from 'vitest';
import {parseWeather,weatherCoordinates} from './weatherSource';
const fixture={current:{temperature_2m:-5,cloud_cover:90,weather_code:73,rain:0,snowfall:0.6,time:'2026-12-31T12:15'}};
describe('weather provider',()=>{
 it('maps current model snow, with bounded strength and explicit UTC',()=>{expect(parseWeather(fixture,{lat:55.5,lon:37.5})).toMatchObject({weather:'snow',intensity:30,time:'2026-12-31T12:15Z'})});
 it('distinguishes rain fog and clear from snowfall',()=>{for(const [v,weather] of [[{weather_code:61,snowfall:0,rain:1},'rain'],[{weather_code:45,snowfall:0},'fog'],[{weather_code:0,snowfall:0,cloud_cover:0},'clear']] as const){expect(parseWeather({current:{...fixture.current,...v}},{lat:0,lon:0}).weather).toBe(weather)}});
 it('rejects malformed or out of range values',()=>{expect(()=>parseWeather({current:{...fixture.current,cloud_cover:101}},{lat:0,lon:0})).toThrow();expect(()=>weatherCoordinates({lat:90,lon:0,zoom:15})).toThrow();expect(weatherCoordinates({lat:43.7379,lon:7.4219,zoom:16})).toEqual({lat:43.74,lon:7.42})});
});
