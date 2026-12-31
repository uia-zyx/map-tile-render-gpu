import {describe,it,expect} from 'vitest';
import {shadowResolution,normalizeAtmosphere,seasonColor,cloudTexturePixels} from './liveAtmosphere';
describe('bounded live 3D atmosphere',()=>{
 it('caps shadow resolution by quality and adapter',()=>{expect(shadowResolution(0,'high',8192)).toBe(0);expect(shadowResolution(3,'performance',8192)).toBe(512);expect(shadowResolution(3,'auto',8192)).toBe(1024);expect(shadowResolution(3,'high',8192)).toBe(2048);expect(shadowResolution(3,'high',768)).toBe(512);});
 it('normalizes malformed and high values',()=>{const v=normalizeAtmosphere({lighting:'night',weather:'snow',weatherIntensity:110,shadow:-1,ambient:NaN,weatherSeed:2**40});expect(v).toMatchObject({night:true,strength:1,shadow:0,ambient:.50,seed:0xffffffff});expect(normalizeAtmosphere({lighting:'day',weather:'clear',weatherIntensity:100}).strength).toBe(0)});
 it('leaves summer and nonvegetation colors intact and tints green',()=>{const c:[number,number,number]=[.12,.42,.09],wall:[number,number,number]=[.35,.31,.27];expect(seasonColor(...c,'summer')).toEqual(c);expect(seasonColor(...wall,'winter')).toEqual(wall);expect(seasonColor(...c,'autumn')[0]).toBeGreaterThan(c[0]);expect(seasonColor(...c,'winter')[2]).toBeGreaterThan(c[2]);});
 it('deterministic bounded cloud field with transparent perimeter',()=>{const a=cloudTexturePixels(1),b=cloudTexturePixels(1),c=cloudTexturePixels(2);expect(a.length).toBe(128*128*4);expect(a).toEqual(b);expect(a).not.toEqual(c);expect(a[3]).toBe(0);expect(a.some((v,i)=>i%4===3&&v>0)).toBe(true);});
});
