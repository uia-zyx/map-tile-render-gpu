import * as THREE from 'three';
import type {LiveQuality} from './liveQuality';
import {solarDirection,solarProfiles,type SolarPreset} from './solarProfile';

// A deterministic small, physically world-aligned 3D density field. Texture
// density and integrated solar optical-depth memory is ~405 KiB, independent
// of screen size and map feature count.
export const CLOUD_GRID={x:72,y:40,z:72};
const SHADOW_SIDE=96;
const clamp=(v:number)=>Math.max(0,Math.min(1,v));
function hash(seed:number,x:number,y:number,z:number){let h=(seed^Math.imul(x,0x1f123bb5)^Math.imul(y,0x5f356495)^Math.imul(z,0x05491333))>>>0;h=Math.imul(h^(h>>>16),0x7feb352d);h=Math.imul(h^(h>>>15),0x846ca68b);return((h^(h>>>16))>>>0)/4294967295;}
function noise(seed:number,x:number,y:number,z:number,scale:number){
 const px=x*scale,py=y*scale,pz=z*scale,ix=Math.floor(px),iy=Math.floor(py),iz=Math.floor(pz);
 const smooth=(t:number)=>t*t*(3-2*t),fx=smooth(px-ix),fy=smooth(py-iy),fz=smooth(pz-iz),lerp=THREE.MathUtils.lerp;
 const row=(dy:number,dz:number)=>lerp(hash(seed,ix,iy+dy,iz+dz),hash(seed,ix+1,iy+dy,iz+dz),fx);
 return lerp(lerp(row(0,0),row(1,0),fy),lerp(row(0,1),row(1,1),fy),fz);
}
export function volumeDensity(seed:number){
 const {x:nx,y:ny,z:nz}=CLOUD_GRID,data=new Uint8Array(nx*ny*nz);
 // Asymmetric cumulus banks. Broad bodies at a common condensation base,
 // rising overlapping cauliflower-like lobes and small satellite puffs.
 const lobes:{x:number;y:number;z:number;rx:number;ry:number;rz:number}[]=[];
 const centers=[[.23,.27],[.73,.25],[.26,.74],[.71,.73],[.49,.51]] as const;
 for(let group=0;group<centers.length;group++){
  const [gx,gz]=centers[group],cx=gx+(hash(seed,group,0,1)-.5)*.11,cz=gz+(hash(seed,group,0,2)-.5)*.11;
  const scale=(group===4?.57:1)*(.78+hash(seed,group,0,3)*.43);
  lobes.push({x:cx,y:.32,z:cz,rx:.19*scale,ry:.27,rz:.16*scale});
  for(let n=0;n<6;n++){
   const jitter=(k:number)=>hash(seed,group,n+1,k)-.5;
   const rise=.44+hash(seed,group,n+1,5)*.34,small=n>2?.69:1;
   lobes.push({x:cx+jitter(4)*.26*scale,y:rise,z:cz+jitter(6)*.22*scale,rx:(.075+hash(seed,group,n+1,7)*.07)*scale*small,ry:(.14+hash(seed,group,n+1,8)*.16)*small,rz:(.064+hash(seed,group,n+1,9)*.075)*scale*small});
  }
 }
 const smooth=(x:number)=>{const a=clamp(x);return a*a*(3-2*a)};
 for(let z=0;z<nz;z++)for(let y=0;y<ny;y++)for(let x=0;x<nx;x++){
  const u=x/(nx-1),v=y/(ny-1),w=z/(nz-1);
  const envelope=smooth(Math.min(u,1-u,w,1-w)*15)*smooth((v-.09)*14)*smooth((1-v)*10);
  let puff=-1;
  for(const l of lobes){const dx=(u-l.x)/l.rx,dy=(v-l.y)/l.ry,dz=(w-l.z)/l.rz;const dd=dx*dx+dy*dy+dz*dz;if(dd<2.5)puff=Math.max(puff,1-Math.sqrt(dd));}
  // Subvoxel erosion is only needed near/inside a lobe, skipping empty
  // cells; three scales erode the silhouette and break smooth blob cores.
  if(puff<-.22||envelope===0)continue;
  const n0=noise(seed^0x12,u,v*.68,w,14),n1=noise(seed^0x47,u,v*.72,w,27),n2=noise(seed^0xb19,u,v*.82,w,43);
  const erosion=(n0*.55+n1*.30+n2*.15-.53)*.62;
  const density=smooth((puff+erosion-.018)/.34)*envelope*(.73+.27*n0);
  data[x+nx*(y+ny*z)]=Math.round(density*255);
 }
 return data;
}
export function sampleVolume(data:Uint8Array,u:number,v:number,w:number){
 if(Math.min(u,v,w)<0||Math.max(u,v,w)>1)return 0;
 const {x:nx,y:ny,z:nz}=CLOUD_GRID,x=u*(nx-1),y=v*(ny-1),z=w*(nz-1),ix=Math.floor(x),iy=Math.floor(y),iz=Math.floor(z),fx=x-ix,fy=y-iy,fz=z-iz,lerp=THREE.MathUtils.lerp;
 const row=(dy:number,dz:number)=>{const a=nx*(Math.min(iy+dy,ny-1)+ny*Math.min(iz+dz,nz-1));return lerp(data[a+ix],data[a+Math.min(ix+1,nx-1)],fx)/255};
 return lerp(lerp(row(0,0),row(1,0),fy),lerp(row(0,1),row(1,1),fy),fz);
}
/** Integrate actual density toward a slanted sun once per seed/light angle.
 * Sweep from the top down; the preceding Y row is already integrated, so
 * each voxel costs four bilinear reads rather than another per-pixel march.
 * RG texture stores density and full-strength solar transmittance. */
export function volumeLighting(data:Uint8Array,size:THREE.Vector3,sun:THREE.Vector3){
 const {x:nx,y:ny,z:nz}=CLOUD_GRID,integral=new Float32Array(data.length),rg=new Uint8Array(data.length*2);
 const sy=Math.max(.15,sun.y),sx=sun.x/sy*size.y/size.x*(nx-1)/(ny-1),sz=sun.z/sy*size.y/size.z*(nz-1)/(ny-1),step=1/((ny-1)*sy);
 const at=(x:number,y:number,z:number)=>x>=0&&z>=0&&x<nx&&z<nz&&y<ny?integral[x+nx*(y+ny*z)]:0;
 for(let y=ny-1;y>=0;y--)for(let z=0;z<nz;z++)for(let x=0;x<nx;x++){
  const i=x+nx*(y+ny*z),xx=x+sx,zz=z+sz,ix=Math.floor(xx),iz=Math.floor(zz),fx=xx-ix,fz=zz-iz;
  const up=y===ny-1?0:THREE.MathUtils.lerp(THREE.MathUtils.lerp(at(ix,y+1,iz),at(ix+1,y+1,iz),fx),THREE.MathUtils.lerp(at(ix,y+1,iz+1),at(ix+1,y+1,iz+1),fx),fz);
  const d=data[i]/255;integral[i]=up+d*step;rg[i*2]=data[i];rg[i*2+1]=Math.round(255*Math.exp(-Math.max(0,up+d*step*.5)*7.0));
 }
 return rg;
}
/** Optical depth projected on the volume's lower plane, extending along the
 * sun ray outside its footprint. The shader evaluates each mesh point's ray
 * at that plane, so terrain slope and building height affect shadow position. */
export function cloudShadowProjection(data:Uint8Array,size:THREE.Vector3,sun:THREE.Vector3){
 const shiftX=sun.x/Math.max(.15,sun.y)*size.y/size.x,shiftZ=sun.z/Math.max(.15,sun.y)*size.y/size.z;
 const lo=new THREE.Vector2(Math.min(0,-shiftX),Math.min(0,-shiftZ)),span=new THREE.Vector2(1+Math.abs(shiftX),1+Math.abs(shiftZ));
 const bytes=new Uint8Array(SHADOW_SIDE*SHADOW_SIDE);const steps=24;
 for(let y=0;y<SHADOW_SIDE;y++)for(let x=0;x<SHADOW_SIDE;x++){
  const u=lo.x+x/(SHADOW_SIDE-1)*span.x,w=lo.y+y/(SHADOW_SIDE-1)*span.y;let sum=0;
  for(let i=0;i<steps;i++){const t=(i+.5)/steps;sum+=sampleVolume(data,u+t*shiftX,t,w+t*shiftZ);}
  bytes[x+SHADOW_SIDE*y]=Math.round((1-Math.exp(-sum/steps*7.0/Math.max(.15,sun.y)))*255);
 }
 // Soft penumbra, bounded separable 5-tap kernel; preserves dense cores.
 const temp=new Uint8Array(bytes.length),weights=[1,4,6,4,1];
 for(let z=0;z<SHADOW_SIDE;z++)for(let x=0;x<SHADOW_SIDE;x++){let q=0;for(let k=-2;k<=2;k++)q+=bytes[z*SHADOW_SIDE+Math.max(0,Math.min(SHADOW_SIDE-1,x+k))]*weights[k+2];temp[z*SHADOW_SIDE+x]=Math.round(q/16);}
 for(let z=0;z<SHADOW_SIDE;z++)for(let x=0;x<SHADOW_SIDE;x++){let q=0;for(let k=-2;k<=2;k++)q+=temp[Math.max(0,Math.min(SHADOW_SIDE-1,z+k))*SHADOW_SIDE+x]*weights[k+2];bytes[z*SHADOW_SIDE+x]=Math.round(q/16);}
 return{bytes,lo,span};
}
export function cloudRaySteps(quality:LiveQuality,moving:boolean){return quality==='performance'?(moving?5:9):quality==='high'?(moving?11:28):(moving?7:16)}
// Match the exact logarithmic depth encoding used by the LiveScene GLB.
// A linear-depth transparent shader is wrongly rejected behind all terrain.
const vertex=`
#include <common>
#include <logdepthbuf_pars_vertex>
out vec3 cloudWorld;
void main(){
 cloudWorld=(modelMatrix*vec4(position,1.0)).xyz;
 gl_Position=projectionMatrix*viewMatrix*vec4(cloudWorld,1.0);
 #include <logdepthbuf_vertex>
}`;
const fragment=`
precision highp sampler3D;
#include <logdepthbuf_pars_fragment>
in vec3 cloudWorld; out vec4 cloudOut;
#define gl_FragColor cloudOut
uniform sampler3D densityMap;
uniform vec3 volumeMin,volumeSize,sunDirection,lightColor,shadeColor;
uniform float strength; uniform int steps;
vec2 field(vec3 p){
 if(any(lessThan(p,vec3(0.0)))||any(greaterThan(p,vec3(1.0))))return vec2(0.0,1.0);
 return texture(densityMap,(p*vec3(71.0,39.0,71.0)+vec3(.5))/vec3(72.0,40.0,72.0)).rg;
}
void main(){
 vec3 origin=(cameraPosition-volumeMin)/volumeSize;
 vec3 direction=normalize(cloudWorld-cameraPosition)/volumeSize;
 vec3 inv=1.0/(sign(direction)*max(abs(direction),vec3(1e-8))+vec3(1e-10));
 vec3 aa=(vec3(0.0)-origin)*inv,bb=(vec3(1.0)-origin)*inv;
 vec3 t0=min(aa,bb),t1=max(aa,bb);
 float entry=max(max(t0.x,t0.y),t0.z),exit=min(min(t1.x,t1.y),t1.z);
 bool inside=entry<0.0;
 if(exit<=max(0.0,entry)||inside==gl_FrontFacing)discard;
 float start=max(entry,0.0),dt=(exit-start)/float(steps);
 // Integration is in world units normalized to slab thickness (metres), not
 // screen-space or camera angle; Beer-Lambert opacity and self-shadowing.
 float extinction=dt/volumeSize.y*7.0*strength;
 float mu=dot(normalize(cloudWorld-cameraPosition),sunDirection);
 float forward=pow(max(0.0,mu),5.0);
 // Ray-dependent deterministic substep phase prevents plane-like banding.
 float jitter=fract(sin(dot(gl_FragCoord.xy,vec2(12.9898,78.233)))*43758.5453)*.58+.21;
 vec3 sum=vec3(0.0);float transmit=1.0;
 for(int i=0;i<28;i++){
  if(i>=steps||transmit<0.065)break;
  vec3 p=origin+direction*(start+(float(i)+jitter)*dt);
  vec2 sampleData=field(p);float d=sampleData.r;if(d<0.008)continue;
  float illumination=pow(max(.006,sampleData.g),strength);
  // Ambient skylight remains in the core; sunlight transmitted through a
  // thin rim receives a stronger forward-scattering contribution.
  float rim=illumination*(1.0-d)*(.20+.65*forward);
  vec3 lit=mix(shadeColor,lightColor,illumination*.86)+lightColor*rim*.48;
  float alpha=1.0-exp(-d*extinction);
  sum+=transmit*alpha*lit;transmit*=1.0-alpha;
 }
 float alpha=1.0-transmit;if(alpha<0.008)discard;
 cloudOut=vec4(sum/max(alpha,0.001),min(alpha,0.88));
 #include <logdepthbuf_fragment>
 #include <tonemapping_fragment>
 #include <colorspace_fragment>
}`;

type CloudUniforms={densityMap:{value:THREE.Data3DTexture};volumeMin:{value:THREE.Vector3};volumeSize:{value:THREE.Vector3};sunDirection:{value:THREE.Vector3};lightColor:{value:THREE.Color};shadeColor:{value:THREE.Color};strength:{value:number};steps:{value:number}};
type ShadowUniforms={rustCloudShadow:{value:THREE.DataTexture};rustCloudMin:{value:THREE.Vector3};rustCloudSize:{value:THREE.Vector3};rustCloudSun:{value:THREE.Vector3};rustCloudLo:{value:THREE.Vector2};rustCloudSpan:{value:THREE.Vector2};rustCloudWeight:{value:number};rustCloudDensity:{value:number}};
export class LiveClouds{
 readonly mesh:THREE.Mesh<THREE.BoxGeometry,THREE.ShaderMaterial>;
 private data:Uint8Array;private texture:THREE.Data3DTexture;private shadow:THREE.DataTexture;private uniforms:CloudUniforms;private shadows:ShadowUniforms;private seed:number;private key='';private materials=new Set<THREE.MeshStandardMaterial>();
 constructor(private scene:THREE.Scene,bounds:THREE.Box3,seed:number){
  this.seed=seed;this.data=volumeDensity(seed);const size=new THREE.Vector3(),center=new THREE.Vector3();bounds.getSize(size);bounds.getCenter(center);
  const radius=Math.max(1,size.x,size.z),extent=new THREE.Vector3(radius*2.45,Math.max(radius*.34,1),radius*2.45),min=new THREE.Vector3(center.x-extent.x/2,bounds.max.y+radius*.018,center.z-extent.z/2);
  this.texture=new THREE.Data3DTexture(new Uint8Array(this.data.length*2),CLOUD_GRID.x,CLOUD_GRID.y,CLOUD_GRID.z);this.texture.format=THREE.RGFormat;this.texture.type=THREE.UnsignedByteType;this.texture.minFilter=this.texture.magFilter=THREE.LinearFilter;this.texture.unpackAlignment=1;this.texture.needsUpdate=true;
  this.shadow=new THREE.DataTexture(new Uint8Array(SHADOW_SIDE*SHADOW_SIDE),SHADOW_SIDE,SHADOW_SIDE,THREE.RedFormat,THREE.UnsignedByteType);this.shadow.minFilter=this.shadow.magFilter=THREE.LinearFilter;this.shadow.unpackAlignment=1;this.shadow.needsUpdate=true;
  const sun=new THREE.Vector3(-.48,.794,.37).normalize();
  this.uniforms={densityMap:{value:this.texture},volumeMin:{value:min},volumeSize:{value:extent},sunDirection:{value:sun},lightColor:{value:new THREE.Color(0xffffff)},shadeColor:{value:new THREE.Color(0x8597ae)},strength:{value:0},steps:{value:16}};
  this.shadows={rustCloudShadow:{value:this.shadow},rustCloudMin:{value:min},rustCloudSize:{value:extent},rustCloudSun:{value:sun},rustCloudLo:{value:new THREE.Vector2()},rustCloudSpan:{value:new THREE.Vector2(1,1)},rustCloudWeight:{value:0},rustCloudDensity:{value:0}};
  this.mesh=new THREE.Mesh(new THREE.BoxGeometry(extent.x,extent.y,extent.z),new THREE.ShaderMaterial({glslVersion:THREE.GLSL3,vertexShader:vertex,fragmentShader:fragment,uniforms:this.uniforms,side:THREE.DoubleSide,transparent:true,depthWrite:false,forceSinglePass:true}));
  this.mesh.position.copy(min).addScaledVector(extent,.5);this.mesh.renderOrder=10;this.mesh.visible=false;scene.add(this.mesh);
 }
 attach(root:THREE.Object3D){
  root.traverse(obj=>{if(!(obj instanceof THREE.Mesh))return;for(const m of Array.isArray(obj.material)?obj.material:[obj.material]){
   if(!(m instanceof THREE.MeshStandardMaterial)||this.materials.has(m))continue;this.materials.add(m);
   const old=m.onBeforeCompile.bind(m),oldKey=m.customProgramCacheKey();const uniforms=this.shadows;
   m.onBeforeCompile=(shader,renderer)=>{old(shader,renderer);Object.assign(shader.uniforms,uniforms);
    shader.vertexShader='varying vec3 rustCloudWorld;\n'+shader.vertexShader.replace('#include <project_vertex>',`#include <project_vertex>\nvec4 rustCloudLocal=vec4(transformed,1.0);\n#ifdef USE_INSTANCING\n rustCloudLocal=instanceMatrix*rustCloudLocal;\n#endif\n rustCloudWorld=(modelMatrix*rustCloudLocal).xyz;`);
    shader.fragmentShader=`varying vec3 rustCloudWorld; uniform sampler2D rustCloudShadow; uniform vec3 rustCloudMin,rustCloudSize,rustCloudSun; uniform vec2 rustCloudLo,rustCloudSpan; uniform float rustCloudWeight,rustCloudDensity;\n`+shader.fragmentShader.replace('#include <lights_fragment_end>',`#include <lights_fragment_end>\nif(rustCloudWeight>0.0){\n float dy=rustCloudMin.y-rustCloudWorld.y;\n if(dy>=0.0){vec2 p=(rustCloudWorld.xz+rustCloudSun.xz*dy/max(.15,rustCloudSun.y)-rustCloudMin.xz)/rustCloudSize.xz;\n vec2 uv=(p-rustCloudLo)/rustCloudSpan;\n if(all(greaterThanEqual(uv,vec2(0.0)))&&all(lessThanEqual(uv,vec2(1.0)))){float occ=(1.0-pow(max(.006,1.0-texture2D(rustCloudShadow,uv).r),rustCloudDensity))*rustCloudWeight;reflectedLight.directDiffuse*=1.0-occ;reflectedLight.directSpecular*=1.0-occ;reflectedLight.indirectDiffuse*=1.0-occ*.32;}}}`);
   };m.customProgramCacheKey=()=>oldKey+'|rustmap-cloud-shadow-v2';m.needsUpdate=true;
  }});
 }
 update(seed:number,lighting:SolarPreset,strength:number,shadowWeight:number,quality:LiveQuality){
  if(strength>0&&seed!==this.seed){this.seed=seed;this.data=volumeDensity(seed);this.key='';}
  const sun=this.uniforms.sunDirection.value.set(...solarDirection(lighting)); const key=`${seed}/${lighting}`;
  if(strength>0&&this.key!==key){this.texture.image.data=volumeLighting(this.data,this.uniforms.volumeSize.value,sun);this.texture.needsUpdate=true;const p=cloudShadowProjection(this.data,this.uniforms.volumeSize.value,sun);this.shadow.image.data=p.bytes;this.shadow.needsUpdate=true;this.shadows.rustCloudLo.value.copy(p.lo);this.shadows.rustCloudSpan.value.copy(p.span);this.key=key;}
  const solar=solarProfiles[lighting];this.uniforms.lightColor.value.setRGB(...solar.cloudLight);this.uniforms.shadeColor.value.setRGB(...solar.cloudShade);this.uniforms.strength.value=clamp(strength);this.shadows.rustCloudWeight.value=clamp(shadowWeight);this.shadows.rustCloudDensity.value=clamp(strength);this.mesh.visible=strength>0;this.setMotion(quality,false);
 }
 setMotion(quality:LiveQuality,moving:boolean){this.uniforms.steps.value=cloudRaySteps(quality,moving)}
 get steps(){return this.mesh.visible?this.uniforms.steps.value:0}
 dispose(){this.scene.remove(this.mesh);this.mesh.geometry.dispose();this.mesh.material.dispose();this.texture.dispose();this.shadow.dispose();this.materials.clear();}
}
