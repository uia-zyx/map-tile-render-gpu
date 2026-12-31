import * as THREE from 'three';

export type LiveQuality='auto'|'performance'|'high';
export const defaultLiveQuality:LiveQuality='auto';
export function isLiveQuality(v:string):v is LiveQuality{return v==='auto'||v==='performance'||v==='high';}

/** Work in actual drawing-buffer pixels, not browser/device labels. The idle
 * target is supersampled even on DPR=1 monitors; during drag use a lower target.
 * Always respect the GPU attachment size and explicit pixel budget (MSAA adds
 * implementation-defined sample storage). No GPU/FPS claim is made from DPR. */
export function liveResolution(width:number,height:number,deviceRatio:number,quality:LiveQuality,moving:boolean,maxBufferSide:number):{ratio:number;budget:number}{
 const d=Number.isFinite(deviceRatio)?Math.max(1,deviceRatio):1;
 const w=Math.max(1,width),h=Math.max(1,height);
 let desired:number,budget:number;
 switch(quality){
  case 'performance':desired=Math.min(d,1.25);budget=1_500_000;break;
  case 'high':desired=moving?Math.min(Math.max(d,1.25),1.75):Math.min(Math.max(d,2),2.5);budget=moving?2_600_000:5_000_000;break;
  default:desired=moving?Math.min(d,1.25):Math.min(Math.max(d,1.75),2);budget=moving?1_600_000:3_200_000;
 }
 const limit=Math.min(desired,Math.sqrt(budget/(w*h)),Math.max(1,maxBufferSide)/w,Math.max(1,maxBufferSide)/h);
 // Round down, never above the allocation ceiling. Use exact ratio below .01.
 return {ratio:limit<0.01?limit:Math.floor(limit*100)/100,budget};
}

/** GLTFLoader owns source sampler semantics, color spaces and flipY. Only
 * enhance linearly sampled image textures; preserve explicit nearest, data,
 * compressed and video textures where generating mipmaps would be invalid.
 * Trilinear + bounded anisotropy suppress oblique texture shimmer when a GLB
 * actually contains texture maps (vertex-color-only meshes are unchanged). */
export function configureLiveTexture(texture:THREE.Texture,maxAnisotropy:number,quality:LiveQuality):void{
 if(texture.magFilter===THREE.NearestFilter||texture.minFilter===THREE.NearestFilter||texture.minFilter===THREE.NearestMipmapNearestFilter||texture.minFilter===THREE.NearestMipmapLinearFilter)return;
 const t=texture as THREE.Texture & {isCompressedTexture?:boolean;isVideoTexture?:boolean;isDataTexture?:boolean;isDepthTexture?:boolean;isRenderTargetTexture?:boolean;isFramebufferTexture?:boolean};
 if(t.isVideoTexture||t.isDataTexture||t.isDepthTexture||t.isRenderTargetTexture||t.isFramebufferTexture)return;
 const hasMips=(texture.mipmaps?.length??0)>1;
 const prev=[texture.generateMipmaps,texture.minFilter,texture.magFilter,texture.anisotropy];
 if(!t.isCompressedTexture){if(!hasMips)texture.generateMipmaps=true;texture.minFilter=THREE.LinearMipmapLinearFilter;}
 else if(hasMips){texture.minFilter=THREE.LinearMipmapLinearFilter;}
 // Without compressed mips, keep the loader's legal base-level filter.
 texture.magFilter=THREE.LinearFilter;
 texture.anisotropy=Math.max(1,Math.min(maxAnisotropy,quality==='performance'?2:quality==='high'?16:8));
 if(prev[0]!==texture.generateMipmaps||prev[1]!==texture.minFilter||prev[2]!==texture.magFilter||prev[3]!==texture.anisotropy)texture.needsUpdate=true;
}
