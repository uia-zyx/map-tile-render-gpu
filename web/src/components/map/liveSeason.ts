import * as THREE from 'three';
import type {LiveSeason} from './liveAtmosphere';

export type MappedSeasonSurface='canopy'|'foliage'|'grass'|'scrub'|'cropland'|'bare'|'broadleaf'|'evergreen'|'mixed'|'grass-blades'|'roof';
/** Only exporter-declared material semantics count. No inference from RGB,
 * and never rewrite aerial imagery, asphalt, water or unclassified surfaces. */
export function mappedSeasonSurface(data:Record<string,unknown>):MappedSeasonSurface|undefined{
 if(data.rustmapLeafCutout===true)return 'foliage';
 if(data.rustmapSyntheticCanopy===true)return 'canopy';
 switch(data.rustmapSeasonSurface){
  case 'broadleaf':case 'evergreen':case 'mixed':case 'grass-blades':case 'roof':return data.rustmapSeasonSurface;
 }
 switch(data.rustmapSyntheticGround){
  case 'grass/meadow':return 'grass';
  case 'scrub/heath':return 'scrub';
  case 'agricultural land':return 'cropland';
  case 'sand/beach':case 'bare rock/scree':case 'bare soil':case 'unclassified backdrop':case 'settlement ground':return 'bare';
  case 'wetland':return 'scrub';
 }
}
type Spec={target:[number,number,number];weight:number};
const spec=(target:[number,number,number],weight:number):Spec=>({target,weight:weight/255});
const noChange=spec([0,0,0],0);
/** Same semantic seasonal albedo palette as native PNG. Values are sRGB;
 * the shader converts linear glTF vertex colors, preserving the texture. */
export function mappedSeasonSpec(surface:MappedSeasonSurface,season:LiveSeason):Spec{
 const crown=surface==='canopy'||surface==='foliage'||surface==='broadleaf'||surface==='mixed';
 if(surface==='roof')return season==='winter'?spec([239,244,251],215):noChange;
 if(surface==='evergreen')return season==='winter'?spec([239,244,251],154):season==='spring'?spec([71,112,65],32):noChange;
 if(season==='spring'&&surface!=='bare')return crown?spec([102,143,69],68):spec([118,156,79],74);
 if(season==='autumn'&&surface!=='bare')return crown?spec([148,107,49],148):spec([166,137,81],125);
 if(season==='winter')return spec([239,244,251],crown?140:surface==='scrub'||surface==='bare'?193:218);
 return noChange;
}
const declarations=`
uniform vec3 rustSeasonTarget;
uniform float rustSeasonWeight, rustSeasonGain, rustSeasonSlope;
vec3 rustSeasonAlbedo(vec3 c,float up){
 if(rustSeasonWeight<=0.0)return c;
 float weight=rustSeasonWeight;
 if(rustSeasonSlope==1.0)weight*=up;
 if(rustSeasonSlope==2.0)weight*=(70.0+145.0*up)/215.0;
 if(weight<=0.0)return c;
 vec3 linear=clamp(c/rustSeasonGain,0.0,1.0);
 vec3 srgb=mix(linear*12.92,1.055*pow(linear,vec3(1.0/2.4))-.055,step(vec3(.0031308),linear));
 vec3 tinted=mix(srgb,rustSeasonTarget,weight);
 vec3 result=mix(tinted/12.92,pow((tinted+.055)/1.055,vec3(2.4)),step(vec3(.04045),tinted));
 return rustSeasonGain*result;
}
`;
const colorFragment=`
float rustSeasonUp=1.0;
#ifndef FLAT_SHADED
 if(rustSeasonSlope>0.0)rustSeasonUp=clamp(inverseTransformDirection(normalize(vNormal),viewMatrix).y,0.0,1.0);
#endif
#if defined( USE_COLOR_ALPHA )
 diffuseColor *= vec4(rustSeasonAlbedo(vColor.rgb,rustSeasonUp), vColor.a);
#elif defined( USE_COLOR )
 diffuseColor.rgb *= rustSeasonAlbedo(vColor,rustSeasonUp);
#endif
`;
type Binding={surface:MappedSeasonSurface;vertices:number;uniforms:{rustSeasonTarget:{value:THREE.Vector3};rustSeasonWeight:{value:number};rustSeasonGain:{value:number};rustSeasonSlope:{value:number}}};
/** O(materials) uniforms, no vertex backups or arbitrary vertex cap.
 * Cloud shadow hooks compose after this hook. Geometry and texture alpha
 * are untouched, and summer is a direct identity operation in the shader. */
export class MappedLiveSeason{
 private bindings=new Map<THREE.MeshStandardMaterial,Binding>();
 attach(root:THREE.Object3D){
  this.bindings.clear();
  root.traverse(o=>{
   if(!(o instanceof THREE.Mesh))return;
   const color=o.geometry.getAttribute('color');
   if(!color||color.itemSize<3)return;
   const materials=Array.isArray(o.material)?o.material:[o.material];
   for(const [index,material] of materials.entries()){
    if(!(material instanceof THREE.MeshStandardMaterial)||!material.vertexColors)continue;
    const surface=mappedSeasonSurface(material.userData);
    if(!surface)continue;
    const count=materials.length===1?color.count:o.geometry.groups.filter((g:{materialIndex?:number})=>g.materialIndex===index).reduce((n:number,g:{count:number})=>n+g.count,0);
    const existing=this.bindings.get(material);if(existing){existing.vertices+=count;continue;}
    const uniforms={rustSeasonTarget:{value:new THREE.Vector3()},rustSeasonWeight:{value:0},
     // Exporter compensates the reflectance PNG by 1.5^2.2 in COLOR_0.
     rustSeasonGain:{value:['canopy','grass','scrub','cropland','bare'].includes(surface)?Math.pow(1.5,2.2):
      surface==='roof'&&material.map&&typeof material.userData.textureStrengthBucket==='number'?1+.315*THREE.MathUtils.clamp(material.userData.textureStrengthBucket,0,1):1},
     rustSeasonSlope:{value:0}};
    this.bindings.set(material,{surface,vertices:count,uniforms});
    const old=material.onBeforeCompile.bind(material),key=material.customProgramCacheKey();
    material.onBeforeCompile=(shader,renderer)=>{
     old(shader,renderer);Object.assign(shader.uniforms,uniforms);
     shader.fragmentShader=declarations+shader.fragmentShader.replace('#include <color_fragment>',colorFragment);
    };
    material.customProgramCacheKey=()=>key+'|rustmap-mapped-season-v1';material.needsUpdate=true;
   }
  });
 }
 update(season:LiveSeason){
  let active=0,vertices=0;
  for(const {surface,uniforms,vertices:count} of this.bindings.values()){
   const {target,weight}=mappedSeasonSpec(surface,season);
   uniforms.rustSeasonTarget.value.set(target[0]/255,target[1]/255,target[2]/255);
   uniforms.rustSeasonWeight.value=weight;
   uniforms.rustSeasonSlope.value=season==='winter'?(surface==='evergreen'?1:surface==='roof'?2:0):0;
   if(weight>0){active++;vertices+=count;}
  }
  return {materials:active,vertices};
 }
 clear(){this.bindings.clear();}
}
