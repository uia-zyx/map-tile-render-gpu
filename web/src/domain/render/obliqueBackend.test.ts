import {describe,it,expect} from 'vitest';
import {parseObliqueBackend,obliqueBackendLabel} from './obliqueBackend';
import {formatTranslation} from '../../i18n';
describe('actual 3D tile backend',()=>{
 it('distinguishes actual hardware, CPU raster, software adapters and CPU ray tracing',()=>{
  for(const key of ['cpu-reference','cpu-bvh-raytrace','wgpu-vulkan-software','wgpu-gl-software','wgpu-software'] as const)expect(obliqueBackendLabel(key).short).toContain('CPU');
  for(const key of ['wgpu-vulkan-hardware','wgpu-gl-hardware','wgpu-hardware'] as const)expect(obliqueBackendLabel(key).short).toBe('3D · GPU');
  expect(obliqueBackendLabel('cpu-reference').message).toContain('GPU-режим 2D не означает');
 });
 it('does not trust arbitrary server header values or report CUDA as a 3D graphics backend',()=>{
  for(const v of [null,'','cuda','__proto__','constructor','wgpu-vulkan-hardwareX','<script>','../../secret'])expect(parseObliqueBackend(v)).toBeUndefined();
  expect(parseObliqueBackend('cpu-reference')).toBe('cpu-reference');
  expect(parseObliqueBackend('blender-cycles')).toBe('blender-cycles');expect(obliqueBackendLabel('blender-eevee').short).toBe('3D · Eevee');
 });
 it('localizes CPU explanation',()=>{
  const text=obliqueBackendLabel('cpu-reference').message;
  expect(formatTranslation(text,{},'en')).toBe('3D PNG runs on the CPU. GPU rendering in 2D does not imply hardware 3D rendering.');
 });
});
