import {useEffect,useRef,useState} from 'react';
import type {HomeView} from '../../domain/types';
import type {ObliqueCamera} from './ObliqueControls';
import {useTranslation} from '../../i18n';
import * as THREE from 'three';
import {OrbitControls} from 'three/addons/controls/OrbitControls.js';
import {GLTFLoader} from 'three/addons/loaders/GLTFLoader.js';
import {configureLiveTexture,defaultLiveQuality,liveResolution,type LiveQuality} from './liveQuality';
import {LiveAtmosphere,type LiveAtmosphereOptions} from './liveAtmosphere';

type Tile={z:number;x:number;y:number};
type Pose={key:string;position:THREE.Vector3;target:THREE.Vector3;azimuth:number};
type Camera=ObliqueCamera&LiveAtmosphereOptions&{liveQuality?:LiveQuality;imagery?:string;imageryOpacity?:number;imageryBlend?:"normal"|"multiply"};
export function sceneTile(view:HomeView):Tile{
 const z=Math.max(11,Math.min(22,Math.floor(view.zoom))),n=2**z,lat=Math.max(-85.05112878,Math.min(85.05112878,view.lat))*Math.PI/180;
 return {z,x:Math.floor(((view.lon+180)/360*n%n+n)%n),y:Math.min(n-1,Math.max(0,Math.floor((1-Math.asinh(Math.tan(lat))/Math.PI)/2*n)))};
}
/** Center of the actual bounded XYZ region, not the paused 2D map. */
export function sceneView(tile:Tile):HomeView{
 const n=2**tile.z;return{lon:(tile.x+.5)*360/n-180,lat:Math.atan(Math.sinh(Math.PI*(1-2*(tile.y+.5)/n)))*180/Math.PI,zoom:tile.z};
}
function resources(root:THREE.Object3D){
 const geometries=new Set<THREE.BufferGeometry>(),materials=new Set<THREE.Material>(),textures=new Set<THREE.Texture>();
 root.traverse(o=>{if(o instanceof THREE.Mesh){geometries.add(o.geometry);for(const mat of Array.isArray(o.material)?o.material:[o.material]){materials.add(mat);for(const v of Object.values(mat))if(v instanceof THREE.Texture)textures.add(v)}}});
 return {geometries,materials,textures};
}
function release(root:THREE.Object3D){const r=resources(root);r.geometries.forEach(x=>x.dispose());r.materials.forEach(x=>x.dispose());r.textures.forEach(x=>x.dispose());}
interface Runtime{update:(camera:Camera)=>void}
export default function LiveScene({prefix,view,camera,layers,onRegionChange}:{prefix:string;view:HomeView;camera:Camera;layers:string[];onRegionChange?:(view:HomeView)=>void}){
 const {t}=useTranslation();const host=useRef<HTMLDivElement>(null),runtime=useRef<Runtime|null>(null),settings=useRef(camera),pose=useRef<Pose|null>(null),[tile,setTile]=useState(()=>sceneTile(view)),[state,setState]=useState('loading'),[problem,setProblem]=useState(''),[meshCount,setMeshCount]=useState(0);
 const query=new URLSearchParams({fallback_height:String(camera.fallbackHeight),layers:layers.join(',')});if(camera.imagery&&camera.imagery!=='none'){query.set('imagery',camera.imagery);query.set('imagery_opacity',String(camera.imageryOpacity??100));query.set('imagery_blend',camera.imageryBlend??'normal');if(camera.imageryRoofs)query.set('imagery_roofs','true');}const base=`${prefix}/scene3d/${tile.z}/${tile.x}/${tile.y}/`;const model=base+'model.glb?'+query.toString(),tileset=base+'tileset.json?'+query.toString();
 useEffect(()=>{onRegionChange?.(sceneView(tile))},[tile,onRegionChange]);
 // The renderer/model lifetime depends only on source geometry. Lighting,
 // quality or azimuth changes never reload GLB or reset an orbited camera.
 useEffect(()=>{settings.current=camera;runtime.current?.update(camera)},[camera]);
 useEffect(()=>{
  const node=host.current;if(!node)return;let disposed=false,activePerspective:THREE.PerspectiveCamera|undefined,modelRoot:THREE.Object3D|undefined,controls:OrbitControls|undefined,renderer:THREE.WebGLRenderer|undefined,ob:ResizeObserver|undefined,atmosphere:LiveAtmosphere|undefined;
  let raf=0,settleTimer:number|undefined,moving=false,actualWidth=0,actualHeight=0,actualDpr=0;let current=settings.current;
  const cancel=new AbortController();setState('loading');setProblem('');setMeshCount(0);
  try{
   renderer=new THREE.WebGLRenderer({antialias:true,alpha:false,powerPreference:'high-performance',logarithmicDepthBuffer:true});renderer.outputColorSpace=THREE.SRGBColorSpace;renderer.toneMapping=THREE.ACESFilmicToneMapping;
   const scene=new THREE.Scene();const perspective=new THREE.PerspectiveCamera(42,1,0.1,100000);activePerspective=perspective;perspective.position.set(1,1,1);controls=new OrbitControls(perspective,renderer.domElement);controls.enableDamping=false;controls.maxPolarAngle=Math.PI/2-0.01;controls.enablePan=true;controls.screenSpacePanning=false;
   atmosphere=new LiveAtmosphere(renderer,scene);atmosphere.update(current,current.liveQuality??defaultLiveQuality);
   renderer.domElement.setAttribute('aria-label','Interactive 3D geometry / Интерактивная 3D геометрия');renderer.domElement.style.cssText='display:block;width:100%;height:100%;touch-action:none';node.appendChild(renderer.domElement);
   const gl=renderer.getContext();const maxViewport=gl.getParameter(gl.MAX_VIEWPORT_DIMS) as Int32Array;const maxBuffer=Math.min(renderer.capabilities.maxTextureSize,gl.getParameter(gl.MAX_RENDERBUFFER_SIZE) as number,maxViewport[0],maxViewport[1]);
   const quality=()=>current.liveQuality??defaultLiveQuality;
   // One animation-frame per actual dirty update: no perpetual render loop,
   // no reallocations per wheel/pointer event, no reset camera on quality change.
   const draw=()=>{raf=0;if(disposed||!renderer||!node.clientWidth||!node.clientHeight)return;
    const width=node.clientWidth,height=node.clientHeight;
    const {ratio,budget}=liveResolution(width,height,window.devicePixelRatio||1,quality(),moving,maxBuffer);
    if(width!==actualWidth||height!==actualHeight||ratio!==actualDpr){
     // setDrawingBufferSize updates size and DPR together, avoiding two
     // GPU reallocation passes through setPixelRatio/setSize.
     renderer.setDrawingBufferSize(width,height,ratio);actualWidth=width;actualHeight=height;actualDpr=ratio;
     perspective.aspect=width/height;perspective.updateProjectionMatrix();
    }
    if(modelRoot&&controls){const distance=perspective.position.distanceTo(controls.target);const near=Math.max(0.05,distance/250);if(near!==perspective.near){perspective.near=near;perspective.updateProjectionMatrix();}}
    node.dataset.live3dQuality=quality();node.dataset.live3dPhase=moving?'moving':'settled';node.dataset.live3dDpr=String(ratio);node.dataset.live3dPixelBudget=String(budget);
    atmosphere?.setMotion(quality(),moving);const light=atmosphere?.stats;if(light){node.dataset.live3dShadowMap=String(light.shadowMap);node.dataset.live3dParticles=String(light.particles);node.dataset.live3dCloud=String(light.cloud);node.dataset.live3dCloudSteps=String(light.cloudSteps);node.dataset.live3dSeasonalVertices=String(light.seasonalVertices);node.dataset.live3dAoSupported=String(light.aoSupported);}
    renderer.render(scene,perspective);
   };
   const requestDraw=()=>{if(!disposed&&!raf)raf=requestAnimationFrame(draw)};
   const beginMotion=()=>{if(settleTimer!==undefined){clearTimeout(settleTimer);settleTimer=undefined;}moving=true;requestDraw();};
   const endMotion=()=>{if(settleTimer!==undefined)clearTimeout(settleTimer);settleTimer=window.setTimeout(()=>{moving=false;settleTimer=undefined;requestDraw()},160);};
   // OrbitControls emits start/end around both touch/drag and wheel. Delay
   // quality recovery briefly so repeated wheel events don't resize the GPU.
   controls.addEventListener('start',beginMotion);controls.addEventListener('change',requestDraw);controls.addEventListener('end',endMotion);
   const resize=()=>requestDraw();ob=new ResizeObserver(resize);ob.observe(node);window.addEventListener('resize',resize);requestDraw();
   const applyTextureQuality=()=>{if(modelRoot&&renderer)resources(modelRoot).textures.forEach(x=>configureLiveTexture(x,renderer!.capabilities.getMaxAnisotropy(),quality()))};
   runtime.current={update(next){const previous=current;current=next;
    atmosphere?.update(next,quality());
    if(next.liveQuality!==previous.liveQuality)applyTextureQuality();
    if(modelRoot&&controls&&next.azimuth!==previous.azimuth){const offset=perspective.position.clone().sub(controls.target);const az=next.azimuth*Math.PI/180;const radius=Math.hypot(offset.x,offset.z);perspective.position.set(controls.target.x+Math.sin(az)*radius,perspective.position.y,controls.target.z-Math.cos(az)*radius);controls.update();}
    requestDraw();
   }};
   void fetch(model,{signal:cancel.signal}).then(async r=>{if(!r.ok)throw new Error((await r.text()).slice(0,400)||`HTTP ${r.status}`);return r.arrayBuffer()}).then(async bytes=>{const gltf=await new GLTFLoader().parseAsync(bytes,'');if(disposed){release(gltf.scene);return}modelRoot=gltf.scene;modelRoot.traverse(o=>{if(o instanceof THREE.Mesh){for(const mat of Array.isArray(o.material)?o.material:[o.material]){const order=mat.userData.rustmapDrapeOrder;if(Number.isInteger(order)&&order>=0&&order<=128){mat.polygonOffset=true;mat.polygonOffsetFactor=0;mat.polygonOffsetUnits=-Math.max(1,order);mat.needsUpdate=true;}}}});applyTextureQuality();scene.add(modelRoot);const bbox=new THREE.Box3().setFromObject(modelRoot);if(bbox.isEmpty())throw new Error('Empty geometry');atmosphere?.setModel(modelRoot,bbox);atmosphere?.update(current,quality());let size=bbox.getSize(new THREE.Vector3()),center=bbox.getCenter(new THREE.Vector3()),dist=Math.max(size.x,size.y,size.z,1)*1.5;
    const saved=pose.current;if(saved?.key===base){controls!.target.copy(saved.target);perspective.position.copy(saved.position);if(saved.azimuth!==current.azimuth){const az=current.azimuth*Math.PI/180,radius=Math.hypot(saved.position.x-saved.target.x,saved.position.z-saved.target.z);perspective.position.set(saved.target.x+Math.sin(az)*radius,saved.position.y,saved.target.z-Math.cos(az)*radius)}}else{controls!.target.copy(center);const az=current.azimuth*Math.PI/180;perspective.position.set(center.x+Math.sin(az)*dist,center.y+dist*0.85,center.z-Math.cos(az)*dist);}
    const distance=perspective.position.distanceTo(controls!.target);perspective.near=Math.max(0.05,distance/250);perspective.far=Math.max(dist*15,distance*3);perspective.updateProjectionMatrix();controls!.minDistance=1;controls!.maxDistance=Math.max(dist*10,distance);controls!.update();let n=0;modelRoot.traverse(o=>{if(o instanceof THREE.Mesh)n+=(o.geometry.index?.count??o.geometry.getAttribute('position').count)/3});setMeshCount(n);setState('ready');requestDraw();
   }).catch(e=>{if(!disposed&&!cancel.signal.aborted){setProblem(String(e.message??e));setState('error')}});
   // Keep the resize listener removable via shared abort signal.
   cancel.signal.addEventListener('abort',()=>window.removeEventListener('resize',resize),{once:true});
  }catch(e){setProblem(String(e));setState('error')}
  return()=>{if(modelRoot&&controls&&activePerspective){pose.current={key:base,position:activePerspective.position.clone(),target:controls.target.clone(),azimuth:current.azimuth};}disposed=true;runtime.current=null;cancel.abort();ob?.disconnect();if(raf)cancelAnimationFrame(raf);if(settleTimer!==undefined)clearTimeout(settleTimer);controls?.dispose();atmosphere?.dispose();if(modelRoot)release(modelRoot);renderer?.dispose();renderer?.forceContextLoss();renderer?.domElement.remove()};
 },[model]);
 const detail=(dz:number)=>setTile(v=>sceneTile({...sceneView(v),zoom:v.z+dz}));
 const move=(dx:number,dy:number)=>setTile(v=>({...v,x:(v.x+dx+2**v.z)%(2**v.z),y:Math.max(0,Math.min(2**v.z-1,v.y+dy))}));
 return <div className="live-3d-overlay" style={{position:'absolute',inset:0,zIndex:8,background:'var(--map)'}}><div ref={host} style={{width:'100%',height:'100%'}}/>
 <div className="live-scene-toolbar"><div className="map-chip live-scene-status"><span role="status" data-live3d-state={state}>{state==='ready'?`z${tile.z}/${tile.x}/${tile.y} · ${meshCount.toLocaleString()} △`:state==='loading'?t('Загрузка 3D геометрии…'):t('3D геометрия недоступна')}</span>{state==='error'&&<small role="alert">{problem}</small>}{state==='ready'&&<details className="live-scene-info"><summary aria-label={t('О режиме Live 3D')} title={t('О режиме Live 3D')}>ⓘ</summary><div><small>{t('Мышь или касание: вращение, масштаб. Стрелки переключают область; ± меняют зум исходной геометрии.')}</small><small>{t('Live 3D: приближённая погода и сезон; AO только в PNG.')}</small><a href={tileset} target="_blank" rel="noreferrer">OGC 3D Tiles</a></div></details>}</div>
 <div className="map-chip live-scene-nav" role="group" aria-label={t('Навигация 3D-области')}><button type="button" className="secondary" disabled={tile.z<=11} aria-label={t('Уменьшить зум исходной геометрии')} title={t('Уменьшить зум исходной геометрии')} onClick={()=>detail(-1)}>−</button>{([[-1,0,'←'],[0,-1,'↑'],[0,1,'↓'],[1,0,'→']] as const).map(([dx,dy,label])=><button key={label} type="button" className="secondary" aria-label={`${t('Соседняя область')} ${label}`} onClick={()=>move(dx,dy)}>{label}</button>)}<button type="button" className="secondary" disabled={tile.z>=22} aria-label={t('Увеличить зум исходной геометрии')} title={t('Увеличить зум исходной геометрии')} onClick={()=>detail(1)}>+</button></div></div></div>;
}
