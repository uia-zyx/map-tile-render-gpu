import {describe,it,expect} from 'vitest';
import * as THREE from 'three';
import {CLOUD_GRID,cloudRaySteps,cloudShadowProjection,sampleVolume,volumeDensity} from './liveClouds';

describe('live world-space cloud volume',()=>{
 it('seeded bounded 3D density has transparent boundaries and independent height structure',()=>{const a=volumeDensity(37),b=volumeDensity(38);expect(a.length).toBe(CLOUD_GRID.x*CLOUD_GRID.y*CLOUD_GRID.z);expect(a).toEqual(volumeDensity(37));expect(a).not.toEqual(b);expect(sampleVolume(a,.5,0,.5)).toBe(0);expect(sampleVolume(a,.5,1,.5)).toBe(0);expect(sampleVolume(a,-.2,.3,.5)).toBe(0);expect(a.some(v=>v>128)).toBe(true);expect([.2,.3,.4,.5,.6,.7,.8].some(u=>sampleVolume(a,u,.2,.4)!==sampleVolume(a,u,.6,.4))).toBe(true);});
 it('projects spatial optical depth and expands bounds toward slanted sunlight',()=>{const a=volumeDensity(12),extent=new THREE.Vector3(100,30,100);const sun=new THREE.Vector3(.5,.8,.2).normalize(),other=new THREE.Vector3(-.5,.8,.2).normalize();const p=cloudShadowProjection(a,extent,sun),q=cloudShadowProjection(a,extent,other);expect(p.bytes).not.toEqual(q.bytes);expect(p.lo.x).toBeLessThan(0);expect(p.span.x).toBeGreaterThan(1);expect(q.lo.x).toBe(0);expect(p.bytes.some(v=>v>30)).toBe(true);expect(p.bytes.some(v=>v===0)).toBe(true);});
 it('bounds raymarch work by motion and quality',()=>{expect(cloudRaySteps('performance',false)).toBe(9);expect(cloudRaySteps('auto',true)).toBeLessThan(cloudRaySteps('auto',false));expect(cloudRaySteps('high',false)).toBe(28);});
});
