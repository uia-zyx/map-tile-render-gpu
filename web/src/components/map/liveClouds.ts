import * as THREE from 'three';
import type {LiveQuality} from './liveQuality';

// A deterministic small, physically world-aligned 3D density field. Texture
// memory is 55 KiB, independent of screen size and number of map features.
export const CLOUD_GRID={x:48,y:24,z:48};
const SHADOW_SIDE=64;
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
 // Several deterministic multi-lobe cumulus banks, rather than a uniform
 // haze volume. Each group has a broad belly and asymmetrical updraft puffs.
 const lobes:{x:number;y:number;z:number;rx:number;ry:number;rz:number}[]=[];
 for(let group=0;group<4;group++){
  const cx=.25+(group%2)*.5+(hash(seed,group,0,1)-.5)*.11,cz=.25+Math.floor(group/2)*.5+(hash(seed,group,0,2)-.5)*.12;
  const scale=.8+hash(seed,group,0,3)*.35;
  lobes.push({x:cx,y:.40,z:cz,rx:.24*scale,ry:.34,rz:.20*scale});
  for(let n=0;n<3;n++){
   const jitter=(k:number)=>hash(seed,group,n+1,k)-.5;
   lobes.push({x:cx+jitter(4)*.26,y:.55+jitter(5)*.21,z:cz+jitter(6)*.25,rx:.14+hash(seed,group,n+1,7)*.09,ry:.23+hash(seed,group,n+1,8)*.16,rz:.13+hash(seed,group,n+1,9)*.095});
  }
 }
 for(let z=0;z<nz;z++)for(let y=0;y<ny;y++)for(let x=0;x<nx;x++){
  const u=x/(nx-1),v=y/(ny-1),w=z/(nz-1);
  const envelope=clamp(Math.min(u,1-u,w,1-w)*9)*clamp(Math.min(v,1-v)*9);
  let puff=0;
  for(const l of lobes){const dx=(u-l.x)/l.rx,dy=(v-l.y)/l.ry,dz=(w-l.z)/l.rz;puff=Math.max(puff,1-Math.sqrt(dx*dx+dy*dy+dz*dz));}
  const detail=noise(seed^0x12,u,v*.7,w,9)*.58+noise(seed^0x47,u,v,w,17)*.42;
  const density=clamp((puff+(detail-.52)*.28-.025)*2.65)*envelope;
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
/** Optical depth projected on the volume's lower plane, extending along the
 * sun ray outside its footprint. The shader evaluates each mesh point's ray
 * at that plane, so terrain slope and building height affect shadow position. */
export function cloudShadowProjection(data:Uint8Array,size:THREE.Vector3,sun:THREE.Vector3){
 const shiftX=sun.x/Math.max(.15,sun.y)*size.y/size.x,shiftZ=sun.z/Math.max(.15,sun.y)*size.y/size.z;
 const lo=new THREE.Vector2(Math.min(0,-shiftX),Math.min(0,-shiftZ)),span=new THREE.Vector2(1+Math.abs(shiftX),1+Math.abs(shiftZ));
 const bytes=new Uint8Array(SHADOW_SIDE*SHADOW_SIDE);const steps=18;
 for(let y=0;y<SHADOW_SIDE;y++)for(let x=0;x<SHADOW_SIDE;x++){
  const u=lo.x+x/(SHADOW_SIDE-1)*span.x,w=lo.y+y/(SHADOW_SIDE-1)*span.y;let sum=0;
  for(let i=0;i<steps;i++){const t=(i+.5)/steps;sum+=sampleVolume(data,u+t*shiftX,t,w+t*shiftZ);}
  bytes[x+SHADOW_SIDE*y]=Math.round((1-Math.exp(-sum/steps*3.8/Math.max(.15,sun.y)))*255);
 }
 return{bytes,lo,span};
}
export function cloudRaySteps(quality:LiveQuality,moving:boolean){return quality==='performance'?(moving?5:9):quality==='high'?(moving?11:28):(moving?7:16)}
const vertex=`out vec3 cloudWorld; void main(){ cloudWorld=(modelMatrix*vec4(position,1.0)).xyz; gl_Position=projectionMatrix*viewMatrix*vec4(cloudWorld,1.0); }`;
const fragment=`
precision highp sampler3D;
in vec3 cloudWorld; out vec4 cloudOut;
#define gl_FragColor cloudOut
uniform sampler3D densityMap;
uniform vec3 volumeMin,volumeSize,sunDirection,lightColor,shadeColor;
uniform float strength; uniform int steps;
float field(vec3 p){
 if(any(lessThan(p,vec3(0.0)))||any(greaterThan(p,vec3(1.0))))return 0.0;
 return texture(densityMap,(p*vec3(47.0,23.0,47.0)+vec3(.5))/vec3(48.0,24.0,48.0)).r;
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
 float extinction=dt/volumeSize.y*5.4*strength;
 vec3 sunStep=sunDirection*(volumeSize.y*.22)/volumeSize;
 vec3 sum=vec3(0.0);float transmit=1.0;
 for(int i=0;i<28;i++){
  if(i>=steps||transmit<0.065)break;
  vec3 p=origin+direction*(start+(float(i)+.5)*dt);
  float d=field(p);if(d<0.008)continue;
  float optical=field(p+sunStep)*.48+field(p+sunStep*2.0)*.33+field(p+sunStep*3.0)*.19;
  float illumination=exp(-optical*3.4*strength);
  vec3 lit=mix(shadeColor,lightColor,illumination);
  float alpha=1.0-exp(-d*extinction);
  sum+=transmit*alpha*lit;transmit*=1.0-alpha;
 }
 float alpha=1.0-transmit;if(alpha<0.008)discard;
 cloudOut=vec4(sum/max(alpha,0.001),min(alpha,0.82));
 #include <tonemapping_fragment>
 #include <colorspace_fragment>
}`;

type CloudUniforms={densityMap:{value:THREE.Data3DTexture};volumeMin:{value:THREE.Vector3};volumeSize:{value:THREE.Vector3};sunDirection:{value:THREE.Vector3};lightColor:{value:THREE.Color};shadeColor:{value:THREE.Color};strength:{value:number};steps:{value:number}};
type ShadowUniforms={rustCloudShadow:{value:THREE.DataTexture};rustCloudMin:{value:THREE.Vector3};rustCloudSize:{value:THREE.Vector3};rustCloudSun:{value:THREE.Vector3};rustCloudLo:{value:THREE.Vector2};rustCloudSpan:{value:THREE.Vector2};rustCloudWeight:{value:number}};
export class LiveClouds{
 readonly mesh:THREE.Mesh<THREE.BoxGeometry,THREE.ShaderMaterial>;
 private data:Uint8Array;private texture:THREE.Data3DTexture;private shadow:THREE.DataTexture;private uniforms:CloudUniforms;private shadows:ShadowUniforms;private seed:number;private key='';private materials=new Set<THREE.MeshStandardMaterial>();
 constructor(private scene:THREE.Scene,bounds:THREE.Box3,seed:number){
  this.seed=seed;this.data=volumeDensity(seed);const size=new THREE.Vector3(),center=new THREE.Vector3();bounds.getSize(size);bounds.getCenter(center);
  const radius=Math.max(1,size.x,size.z),extent=new THREE.Vector3(radius*1.52,Math.max(radius*.22,1),radius*1.52),min=new THREE.Vector3(center.x-extent.x/2,bounds.max.y+radius*.06,center.z-extent.z/2);
  this.texture=new THREE.Data3DTexture(this.data,CLOUD_GRID.x,CLOUD_GRID.y,CLOUD_GRID.z);this.texture.format=THREE.RedFormat;this.texture.type=THREE.UnsignedByteType;this.texture.minFilter=this.texture.magFilter=THREE.LinearFilter;this.texture.unpackAlignment=1;this.texture.needsUpdate=true;
  this.shadow=new THREE.DataTexture(new Uint8Array(SHADOW_SIDE*SHADOW_SIDE),SHADOW_SIDE,SHADOW_SIDE,THREE.RedFormat,THREE.UnsignedByteType);this.shadow.minFilter=this.shadow.magFilter=THREE.LinearFilter;this.shadow.unpackAlignment=1;this.shadow.needsUpdate=true;
  const sun=new THREE.Vector3(-.48,.794,.37).normalize();
  this.uniforms={densityMap:{value:this.texture},volumeMin:{value:min},volumeSize:{value:extent},sunDirection:{value:sun},lightColor:{value:new THREE.Color(0xffffff)},shadeColor:{value:new THREE.Color(0x8597ae)},strength:{value:0},steps:{value:16}};
  this.shadows={rustCloudShadow:{value:this.shadow},rustCloudMin:{value:min},rustCloudSize:{value:extent},rustCloudSun:{value:sun},rustCloudLo:{value:new THREE.Vector2()},rustCloudSpan:{value:new THREE.Vector2(1,1)},rustCloudWeight:{value:0}};
  this.mesh=new THREE.Mesh(new THREE.BoxGeometry(extent.x,extent.y,extent.z),new THREE.ShaderMaterial({glslVersion:THREE.GLSL3,vertexShader:vertex,fragmentShader:fragment,uniforms:this.uniforms,side:THREE.DoubleSide,transparent:true,depthWrite:false,forceSinglePass:true}));
  this.mesh.position.copy(min).addScaledVector(extent,.5);this.mesh.renderOrder=10;this.mesh.visible=false;scene.add(this.mesh);
 }
 attach(root:THREE.Object3D){
  root.traverse(obj=>{if(!(obj instanceof THREE.Mesh))return;for(const m of Array.isArray(obj.material)?obj.material:[obj.material]){
   if(!(m instanceof THREE.MeshStandardMaterial)||this.materials.has(m))continue;this.materials.add(m);
   const old=m.onBeforeCompile.bind(m),oldKey=m.customProgramCacheKey();const uniforms=this.shadows;
   m.onBeforeCompile=(shader,renderer)=>{old(shader,renderer);Object.assign(shader.uniforms,uniforms);
    shader.vertexShader='varying vec3 rustCloudWorld;\n'+shader.vertexShader.replace('#include <project_vertex>',`#include <project_vertex>\nvec4 rustCloudLocal=vec4(transformed,1.0);\n#ifdef USE_INSTANCING\n rustCloudLocal=instanceMatrix*rustCloudLocal;\n#endif\n rustCloudWorld=(modelMatrix*rustCloudLocal).xyz;`);
    shader.fragmentShader=`varying vec3 rustCloudWorld; uniform sampler2D rustCloudShadow; uniform vec3 rustCloudMin,rustCloudSize,rustCloudSun; uniform vec2 rustCloudLo,rustCloudSpan; uniform float rustCloudWeight;\n`+shader.fragmentShader.replace('#include <lights_fragment_end>',`#include <lights_fragment_end>\nif(rustCloudWeight>0.0){\n float dy=rustCloudMin.y-rustCloudWorld.y;\n if(dy>=0.0){vec2 p=(rustCloudWorld.xz+rustCloudSun.xz*dy/max(.15,rustCloudSun.y)-rustCloudMin.xz)/rustCloudSize.xz;\n vec2 uv=(p-rustCloudLo)/rustCloudSpan;\n if(all(greaterThanEqual(uv,vec2(0.0)))&&all(lessThanEqual(uv,vec2(1.0)))){float attenuation=1.0-texture2D(rustCloudShadow,uv).r*rustCloudWeight;reflectedLight.directDiffuse*=attenuation;reflectedLight.directSpecular*=attenuation;}}}`);
   };m.customProgramCacheKey=()=>oldKey+'|rustmap-cloud-shadow-v1';m.needsUpdate=true;
  }});
 }
 update(seed:number,night:boolean,strength:number,shadowWeight:number,quality:LiveQuality){
  if(seed!==this.seed){this.seed=seed;this.data=volumeDensity(seed);this.texture.image.data=this.data;this.texture.needsUpdate=true;this.key='';}
  const sun=this.uniforms.sunDirection.value;sun.set(night?.46:-.48,night?.64:.794,night?.62:.37).normalize();const key=`${seed}/${night}`;
  if(strength>0&&this.key!==key){const p=cloudShadowProjection(this.data,this.uniforms.volumeSize.value,sun);this.shadow.image.data=p.bytes;this.shadow.needsUpdate=true;this.shadows.rustCloudLo.value.copy(p.lo);this.shadows.rustCloudSpan.value.copy(p.span);this.key=key;}
  this.uniforms.lightColor.value.set(night?0x6a83ad:0xf9fcff).multiplyScalar(night?.85:1.55);this.uniforms.shadeColor.value.set(night?0x1f2c42:0x62788f);this.uniforms.strength.value=clamp(strength);this.shadows.rustCloudWeight.value=clamp(strength*shadowWeight);this.mesh.visible=strength>0;this.setMotion(quality,false);
 }
 setMotion(quality:LiveQuality,moving:boolean){this.uniforms.steps.value=cloudRaySteps(quality,moving)}
 get steps(){return this.mesh.visible?this.uniforms.steps.value:0}
 dispose(){this.scene.remove(this.mesh);this.mesh.geometry.dispose();this.mesh.material.dispose();this.texture.dispose();this.shadow.dispose();this.materials.clear();}
}
