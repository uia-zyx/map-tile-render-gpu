/** Only the server's known 3D backend identifiers; never render arbitrary headers. */
const labels={
 'blender-cycles':{short:'3D · Cycles',message:'3D PNG отрисован Blender Cycles; устройство задаётся сервером или оператором.'},
 'blender-eevee':{short:'3D · Eevee',message:'3D PNG отрисован Blender Eevee; графический драйвер выбирает Blender.'},
 'cpu-reference':{short:'3D · CPU',message:'3D PNG отрисовывает процессор. GPU-режим 2D не означает аппаратную отрисовку 3D.'},
 'cpu-bvh-raytrace':{short:'3D · CPU RT',message:'Трассировка лучей выполняется на процессоре, не аппаратным RT.'},
 'wgpu-vulkan-hardware':{short:'3D · GPU',message:'Аппаратная отрисовка 3D через Vulkan.'},
 'wgpu-gl-hardware':{short:'3D · GPU',message:'Аппаратная отрисовка 3D через OpenGL.'},
 'wgpu-hardware':{short:'3D · GPU',message:'Аппаратная отрисовка 3D через WGPU.'},
 'wgpu-vulkan-software':{short:'3D · CPU',message:'Программная реализация Vulkan, не аппаратный GPU.'},
 'wgpu-gl-software':{short:'3D · CPU',message:'Программная реализация OpenGL, не аппаратный GPU.'},
 'wgpu-software':{short:'3D · CPU',message:'Программная реализация WGPU, не аппаратный GPU.'},
} as const;
export type ObliqueBackend=keyof typeof labels;
export function parseObliqueBackend(value:unknown):ObliqueBackend|undefined{
 return typeof value==='string'&&Object.prototype.hasOwnProperty.call(labels,value)?value as ObliqueBackend:undefined;
}
export function obliqueBackendLabel(value:ObliqueBackend){return labels[value];}
