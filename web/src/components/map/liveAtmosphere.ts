import * as THREE from 'three';
import type {LiveQuality} from './liveQuality';

export type LiveWeather='clear'|'cloudy'|'fog'|'rain'|'snow';
export type LiveSeason='summer'|'spring'|'autumn'|'winter';
/** The shared controls use these exact optional fields. AO is deliberately
 * not implemented: GLB carries neither object AO nor a usable AO texture. */
export type LiveAtmosphereOptions={
 lighting:'day'|'night';lightQuality?:number;ambient?:number;ao?:number;shadow?:number;shadowSoftness?:number;
 weather?:LiveWeather;weatherIntensity?:number;season?:LiveSeason;weatherSeed?:number;
};
const bounded=(v:number|undefined,fallback:number,min:number,max:number)=>Number.isFinite(v)?Math.max(min,Math.min(max,v!)):fallback;
export function shadowResolution(lightQuality:number|undefined,quality:LiveQuality,maxTexture:number):number{
 const q=Math.round(bounded(lightQuality,2,0,3));if(!q)return 0;
 const want=[0,512,1024,2048][q];const cap=quality==='performance'?512:quality==='high'?2048:1024;
 return Math.min(want,cap,2**Math.max(0,Math.floor(Math.log2(Math.max(1,maxTexture)))));
}
export function normalizeAtmosphere(s:LiveAtmosphereOptions){
 const weather=['clear','cloudy','fog','rain','snow'].includes(s.weather??'')?s.weather!:'clear';
 const season=['summer','spring','autumn','winter'].includes(s.season??'')?s.season!:'summer';
 return{night:s.lighting==='night',weather,season,strength:weather==='clear'?0:bounded(s.weatherIntensity,50,0,100)/100,seed:Math.round(bounded(s.weatherSeed,1,0,0xffffffff)),ambient:bounded(s.ambient,50,0,100)/100,ao:bounded(s.ao,0,0,100)/100,shadow:bounded(s.shadow,70,0,100)/100,softness:bounded(s.shadowSoftness,2,0,8),lightQuality:Math.round(bounded(s.lightQuality,2,0,3))};
}
export function seasonColor(r:number,g:number,b:number,season:LiveSeason):[number,number,number]{
 // Vertex colors are linear. Restrict tint to green-dominant source colors,
 // avoiding broad false snow/foliage labels on arbitrary building meshes.
 const green=Math.max(0,Math.min(1,(g-Math.max(r,b)-0.025)*4.5));
 if(season==='spring')return[r*(1-green*.17),g*(1+green*.22),b*(1-green*.05)].map(v=>Math.max(0,Math.min(1,v))) as [number,number,number];
 if(season==='autumn')return[r*(1-green*.5)+(g*1.15+.09)*green*.5,g*(1-green*.28),b*(1-green*.25)].map(v=>Math.max(0,Math.min(1,v))) as [number,number,number];
 if(season==='winter'){const t=green*.6;return[r*(1-t)+.72*t,g*(1-t)+.8*t,b*(1-t)+.9*t];}
 return[r,g,b];
}
function random(seed:number){let s=seed>>>0;return()=>{s=(s+0x6d2b79f5)>>>0;let t=s;t=Math.imul(t^(t>>>15),t|1);t^=t+Math.imul(t^(t>>>7),t|61);return((t^(t>>>14))>>>0)/4294967296;};}
function field(seed:number,x:number,y:number,n:number){
 const hx=(i:number,j:number)=>{let h=(Math.imul(i,0x1f123bb5)^Math.imul(j,0x05491333)^seed)>>>0;h=Math.imul(h^(h>>>16),0x7feb352d);h=Math.imul(h^(h>>>15),0x846ca68b);return((h^(h>>>16))>>>0)/4294967295;};
 const u=x*n,v=y*n,ix=Math.floor(u),iy=Math.floor(v),fx=u-ix,fy=v-iy;
 const a=fx*fx*(3-2*fx),b=fy*fy*(3-2*fy);
 return THREE.MathUtils.lerp(THREE.MathUtils.lerp(hx(ix,iy),hx(ix+1,iy),a),THREE.MathUtils.lerp(hx(ix,iy+1),hx(ix+1,iy+1),a),b);
}
export function cloudTexturePixels(seed:number,side=128){
 const sz=Math.max(1,Math.min(128,side|0)),data=new Uint8Array(sz*sz*4);
 for(let y=0;y<sz;y++)for(let x=0;x<sz;x++){
  const u=x/(sz-1||1),v=y/(sz-1||1),n=field(seed,u,v,3)*.52+field(seed^0x45,u,v,7)*.29+field(seed^0x123,u,v,15)*.14+field(seed^0xbb,u,v,31)*.05;
  const edge=Math.max(0,Math.min(1,Math.min(u,1-u,v,1-v)*10));const a=Math.max(0,Math.min(1,(n-.42)*2.65))*edge;
  const i=(y*sz+x)*4,t=205+Math.round(n*50);data[i]=t;data[i+1]=Math.min(255,t+3);data[i+2]=Math.min(255,t+6);data[i+3]=Math.round(a*255);
 }
 return data;
}
const MAX_PARTICLES=768,MAX_COLOR_FLOATS=3_000_000;
type ColorAttribute=THREE.BufferAttribute|THREE.InterleavedBufferAttribute;
export class LiveAtmosphere{
 private hemi=new THREE.HemisphereLight();private sun=new THREE.DirectionalLight();
 private bounds?:THREE.Box3;private size=new THREE.Vector3(1,1,1);private center=new THREE.Vector3();
 private root?:THREE.Object3D;private colors=new Map<ColorAttribute,Float32Array>();private colorFloats=0;private lastSeason:LiveSeason='summer';
 private cloud?:THREE.Mesh<THREE.PlaneGeometry,THREE.MeshBasicMaterial>;
 private rain?:THREE.LineSegments<THREE.BufferGeometry,THREE.LineBasicMaterial>;
 private snow?:THREE.Points<THREE.BufferGeometry,THREE.PointsMaterial>;
 private seed=-1;private mapSize=0;private lightAngle='';private shadowOn=false;
 public stats={shadowMap:0,particles:0,cloud:false,aoSupported:false,seasonalVertices:0};
 constructor(private renderer:THREE.WebGLRenderer,private scene:THREE.Scene){
  scene.add(this.hemi,this.sun,this.sun.target);renderer.shadowMap.type=THREE.PCFShadowMap;renderer.shadowMap.autoUpdate=false;
  this.sun.shadow.autoUpdate=false;
 }
 setModel(root:THREE.Object3D,bounds:THREE.Box3){
  this.root=root;this.bounds=bounds.clone();bounds.getSize(this.size);bounds.getCenter(this.center);
  this.colors.clear();this.colorFloats=0;this.lastSeason='summer';this.lightAngle='';this.seed=-1;
  root.traverse(o=>{if(o instanceof THREE.Mesh){
   o.receiveShadow=true;
   const mats=Array.isArray(o.material)?o.material:[o.material];
   // Draped cartographic overlays receive physical shadows but do not
   // themselves cast artificial lifted-layer silhouettes.
   o.castShadow=mats.some(m=>!Number.isInteger(m.userData.rustmapDrapeOrder));
  }});
  this.sun.shadow.needsUpdate=true;this.renderer.shadowMap.needsUpdate=true;
 }
 private applySeason(season:LiveSeason){
  if(this.lastSeason===season||!this.root)return;
  if(season!=='summer'&&!this.colors.size){
   // Share decoded original colors by attribute identity; bounded 12MB
   // backup avoids leaks and repeated copies on weather slider changes.
   this.root.traverse(o=>{if(!(o instanceof THREE.Mesh))return;const mats=Array.isArray(o.material)?o.material:[o.material];if(mats.some(m=>m instanceof THREE.MeshStandardMaterial&&m.map&&m.userData.rustmapLeafCutout!==true))return;const a=o.geometry.getAttribute('color');if(!a||a.itemSize<3||this.colors.has(a)||this.colorFloats+a.count*3>MAX_COLOR_FLOATS)return;
    const c=new Float32Array(a.count*3);for(let i=0;i<a.count;i++){c[i*3]=a.getX(i);c[i*3+1]=a.getY(i);c[i*3+2]=a.getZ(i);}this.colors.set(a,c);this.colorFloats+=c.length;
   });
  }
  for(const [a,source] of this.colors){for(let i=0;i<a.count;i++){const j=i*3;const v=seasonColor(source[j],source[j+1],source[j+2],season);a.setXYZ(i,...v);}a.needsUpdate=true;}
  this.lastSeason=season;this.stats.seasonalVertices=season==='summer'?0:this.colorFloats/3;
 }
 private releaseWeather(){
  if(this.cloud){this.scene.remove(this.cloud);this.cloud.geometry.dispose();this.cloud.material.map?.dispose();this.cloud.material.dispose();this.cloud=undefined;}
  if(this.rain){this.scene.remove(this.rain);this.rain.geometry.dispose();this.rain.material.dispose();this.rain=undefined;}
  if(this.snow){this.scene.remove(this.snow);this.snow.geometry.dispose();this.snow.material.dispose();this.snow=undefined;}
 }
 private createWeather(seed:number){
  if(!this.bounds)return;this.releaseWeather();this.seed=seed;
  const radius=Math.max(1,this.size.x,this.size.z),height=Math.max(radius*.48,this.size.y*.5,1),bottom=this.bounds.min.y;
  const texture=new THREE.DataTexture(cloudTexturePixels(seed),128,128,THREE.RGBAFormat,THREE.UnsignedByteType);texture.colorSpace=THREE.SRGBColorSpace;texture.needsUpdate=true;texture.magFilter=THREE.LinearFilter;texture.minFilter=THREE.LinearFilter;
  this.cloud=new THREE.Mesh(new THREE.PlaneGeometry(radius*1.4,radius*1.4),new THREE.MeshBasicMaterial({map:texture,color:0xffffff,transparent:true,opacity:.3,depthWrite:false,side:THREE.DoubleSide,alphaTest:.02}));
  this.cloud.rotation.x=-Math.PI/2;this.cloud.position.set(this.center.x,this.bounds.max.y+radius*.16,this.center.z);this.cloud.visible=false;this.scene.add(this.cloud);
  const next=random(seed^0x91973);const rain=new Float32Array(MAX_PARTICLES*6),snow=new Float32Array(MAX_PARTICLES*3);
  for(let i=0;i<MAX_PARTICLES;i++){
   const x=this.center.x+(next()-.5)*radius,z=this.center.z+(next()-.5)*radius,y=bottom+next()*(this.size.y+height);
   const length=Math.max(.08,radius*.008)*(0.55+next()*.8);
   rain.set([x,y,z,x+length*.22,y-length,z+length*.14],i*6);
   snow.set([x,y,z],i*3);
  }
  const geo=(values:Float32Array)=>new THREE.BufferGeometry().setAttribute('position',new THREE.BufferAttribute(values,3));
  this.rain=new THREE.LineSegments(geo(rain),new THREE.LineBasicMaterial({color:0xbad1e5,transparent:true,opacity:.3,depthWrite:false}));this.rain.visible=false;this.scene.add(this.rain);
  this.snow=new THREE.Points(geo(snow),new THREE.PointsMaterial({color:0xf2f9ff,size:Math.max(.08,radius*.004),sizeAttenuation:true,transparent:true,opacity:.65,depthWrite:false}));this.snow.visible=false;this.scene.add(this.snow);
 }
 private updateShadows(o:ReturnType<typeof normalizeAtmosphere>,quality:LiveQuality){
  const radius=Math.max(1,this.size.length()*.55),key=o.night?'night':'day';
  if(this.lightAngle!==key){
   this.lightAngle=key;const direction=new THREE.Vector3(o.night?.46:-.48,o.night?.64:.794,o.night?.62:.37).normalize();
   this.sun.position.copy(this.center).addScaledVector(direction,radius*2.5);this.sun.target.position.copy(this.center);this.sun.target.updateMatrixWorld(true);
   const sc=this.sun.shadow.camera;sc.left=-radius;sc.right=radius;sc.top=radius;sc.bottom=-radius;sc.near=Math.max(.01,radius*.01);sc.far=radius*5;sc.updateProjectionMatrix();
   this.sun.shadow.needsUpdate=true;this.renderer.shadowMap.needsUpdate=true;
  }
  const size=shadowResolution(o.lightQuality,quality,this.renderer.capabilities.maxTextureSize);
  const enabled=!!this.root&&size>0&&o.shadow>0;
  if(size!==this.mapSize||!enabled&&this.shadowOn){
   this.sun.shadow.map?.dispose();this.sun.shadow.map=null;this.sun.shadow.mapPass?.dispose();this.sun.shadow.mapPass=null;
   this.mapSize=size;this.sun.shadow.mapSize.set(Math.max(1,size),Math.max(1,size));this.sun.shadow.needsUpdate=true;this.renderer.shadowMap.needsUpdate=true;
  }
  if(enabled!==this.shadowOn){this.shadowOn=enabled;this.sun.castShadow=enabled;this.renderer.shadowMap.enabled=enabled;this.sun.shadow.needsUpdate=true;this.renderer.shadowMap.needsUpdate=true;}
  this.sun.shadow.intensity=o.shadow;this.sun.shadow.radius=Math.max(.25,o.softness);this.sun.shadow.normalBias=Math.min(.35,Math.max(.002,radius/Math.max(1,size)*.15));this.sun.shadow.bias=-.00004;
  this.stats.shadowMap=enabled?size:0;
 }
 update(input:LiveAtmosphereOptions,quality:LiveQuality){
  const o=normalizeAtmosphere(input);const overcast=o.weather==='cloudy'||o.weather==='rain'||o.weather==='snow'?o.strength:0;
  this.renderer.toneMappingExposure=o.night?.75:1.15;let sky=o.night?0x0b1626:0xbfcfdb;
  const skyColor=new THREE.Color(sky).lerp(new THREE.Color(o.night?0x273342:0xc2c9cd),Math.max(overcast*.65,o.weather==='fog'?o.strength*.55:0));this.scene.background=skyColor;
  this.hemi.color.set(o.night?0x89b7ff:0xf2f9ff);this.hemi.groundColor.set(o.night?0x293f25:0x968878);
  this.hemi.intensity=(o.night?.45:2.)*(o.ambient/.50)*(1.+overcast*.15);this.sun.color.set(o.night?0x97baff:0xffe6c6);this.sun.intensity=(o.night?.55:2.4)*(1.-overcast*.62);
  const radius=Math.max(1,this.size.x,this.size.z);
  const fog=o.weather==='fog'?o.strength:o.weather==='rain'||o.weather==='snow'?o.strength*.26:o.weather==='cloudy'?o.strength*.06:0;
  this.scene.fog=fog>0?new THREE.FogExp2(skyColor,fog/(radius*1.2)):null;
  this.updateShadows(o,quality);this.applySeason(o.season);
  if(this.bounds&&o.weather!=='clear'&&o.strength>0&&o.seed!==this.seed)this.createWeather(o.seed);
  if(this.cloud){this.cloud.visible=overcast>0;this.cloud.material.opacity=overcast*.56;this.cloud.material.color.set(o.night?0x7688a6:0xffffff);}
  const particleCount=Math.floor(MAX_PARTICLES*o.strength*(quality==='performance'?.5:quality==='auto'?.75:1));
  if(this.rain){this.rain.visible=o.weather==='rain'&&particleCount>0;this.rain.geometry.setDrawRange(0,particleCount*2);this.rain.material.opacity=.16+o.strength*.23;}
  if(this.snow){this.snow.visible=o.weather==='snow'&&particleCount>0;this.snow.geometry.setDrawRange(0,particleCount);this.snow.material.opacity=.38+o.strength*.4;}
  this.stats.particles=o.weather==='rain'||o.weather==='snow'?particleCount:0;this.stats.cloud=!!this.cloud?.visible;
 }
 dispose(){
  this.releaseWeather();this.colors.clear();this.colorFloats=0;this.root=undefined;
  this.sun.shadow.dispose();this.scene.remove(this.sun,this.sun.target,this.hemi);this.scene.fog=null;
 }
}
