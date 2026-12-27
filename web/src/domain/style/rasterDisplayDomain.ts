import type {RasterDisplaySettings} from '../types';
export const defaultRasterDisplay=():RasterDisplaySettings=>({black:0,white:255,gamma:1});
export function validRasterDisplay(s:RasterDisplaySettings):boolean{
 const lo=s.bands===undefined?0:-1e12,hi=s.bands===undefined?255:1e12;
 return !!s&&Number.isFinite(s.black)&&Number.isFinite(s.white)&&s.black>=lo&&s.white<=hi&&s.white-s.black>=1e-6&&Number.isFinite(s.gamma)&&s.gamma>=.1&&s.gamma<=10&&
  (s.bands===undefined||Array.isArray(s.bands)&&s.bands.length===3&&s.bands.every(n=>Number.isInteger(n)&&n>=1&&n<=64))&&
  (s.transparent_rgb===undefined||Array.isArray(s.transparent_rgb)&&s.transparent_rgb.length===3&&s.transparent_rgb.every(n=>Number.isInteger(n)&&n>=0&&n<=255));
}
