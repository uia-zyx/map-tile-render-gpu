import {describe,it,expect} from 'vitest';
import * as THREE from 'three';
import {configureLiveTexture,liveResolution} from './liveQuality';

describe('live 3D vertical and screen resolution policy',()=>{
 it('supersamples idle DPR 1 and lowers motion load without inventing detail',()=>{
  expect(liveResolution(800,600,1,'auto',false,8192).ratio).toBe(1.75);
  expect(liveResolution(800,600,1,'auto',true,8192).ratio).toBe(1);
  expect(liveResolution(800,600,1,'performance',false,8192).ratio).toBe(1);
  expect(liveResolution(800,600,1,'high',false,8192).ratio).toBe(2);
 });
 it('bounds mobile, ultrawide and high-DPR drawing buffers with safe monotonic budgets',()=>{
  for(const [w,h,d] of [[390,844,3],[1400,900,1],[3840,2160,3],[12000,5000,2]])for(const mode of ['auto','performance','high'] as const)for(const moving of [false,true]){
   const {ratio,budget}=liveResolution(w,h,d,mode,moving,4096);expect(ratio).toBeGreaterThan(0);expect(w*h*ratio*ratio).toBeLessThanOrEqual(budget);expect(w*ratio).toBeLessThanOrEqual(4096);expect(h*ratio).toBeLessThanOrEqual(4096);
  }
 });
 it('enables trilinear and anisotropic texture filtering without changing color space',()=>{
  const t=new THREE.Texture();t.colorSpace=THREE.SRGBColorSpace;t.minFilter=THREE.LinearFilter;t.generateMipmaps=false;configureLiveTexture(t,4,'high');expect(t.minFilter).toBe(THREE.LinearMipmapLinearFilter);expect(t.magFilter).toBe(THREE.LinearFilter);expect(t.generateMipmaps).toBe(true);expect(t.anisotropy).toBe(4);expect(t.colorSpace).toBe(THREE.SRGBColorSpace);const v=t.version;configureLiveTexture(t,4,'high');expect(t.version).toBe(v);
 });
 it('preserves explicit nearest and compressed/no-mipmap sampler validity',()=>{
  const t=new THREE.Texture();t.minFilter=THREE.NearestFilter;configureLiveTexture(t,16,'high');expect(t.minFilter).toBe(THREE.NearestFilter);
  const c=new THREE.CompressedTexture([],1,1);c.generateMipmaps=false;c.minFilter=THREE.LinearFilter;configureLiveTexture(c,16,'high');expect(c.generateMipmaps).toBe(false);expect(c.minFilter).toBe(THREE.LinearFilter);
  const d=new THREE.DataTexture();const filter=d.minFilter;configureLiveTexture(d,16,'high');expect(d.minFilter).toBe(filter);
 });
});
