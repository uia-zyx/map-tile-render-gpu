import {useEffect,useRef,useState} from 'react';
import type {HomeView} from '../../domain/types';
import type {ObliqueCamera} from './ObliqueControls';
import {useTranslation} from '../../i18n';
import * as THREE from 'three';
import {OrbitControls} from 'three/addons/controls/OrbitControls.js';
import {GLTFLoader} from 'three/addons/loaders/GLTFLoader.js';

type Tile={z:number;x:number;y:number};
export function sceneTile(view:HomeView):Tile{
 const z=Math.max(14,Math.min(19,Math.floor(view.zoom))),n=2**z,lat=Math.max(-85.05112878,Math.min(85.05112878,view.lat))*Math.PI/180;
 return {z,x:Math.floor(((view.lon+180)/360*n%n+n)%n),y:Math.min(n-1,Math.max(0,Math.floor((1-Math.asinh(Math.tan(lat))/Math.PI)/2*n)))};
}
function release(root:THREE.Object3D){root.traverse(o=>{if(o instanceof THREE.Mesh){o.geometry.dispose();for(const mat of Array.isArray(o.material)?o.material:[o.material]){mat.dispose();}}});}
export default function LiveScene({prefix,view,camera,layers}:{prefix:string;view:HomeView;camera:ObliqueCamera;layers:string[]}){
 const {t}=useTranslation();const host=useRef<HTMLDivElement>(null),[tile,setTile]=useState(()=>sceneTile(view)),[state,setState]=useState('loading'),[problem,setProblem]=useState(''),[meshCount,setMeshCount]=useState(0);
 const query=new URLSearchParams({fallback_height:String(camera.fallbackHeight),layers:layers.join(',')});const base=`${prefix}/scene3d/${tile.z}/${tile.x}/${tile.y}/`;const model=base+'model.glb?'+query.toString(),tileset=base+'tileset.json?'+query.toString();
 useEffect(()=>{
  const node=host.current;if(!node)return;let disposed=false,modelRoot:THREE.Object3D|undefined,controls:OrbitControls|undefined,renderer:THREE.WebGLRenderer|undefined,ob:ResizeObserver|undefined;
  const cancel=new AbortController();setState('loading');setProblem('');setMeshCount(0);
  try{
   renderer=new THREE.WebGLRenderer({antialias:true,alpha:false,powerPreference:'high-performance',logarithmicDepthBuffer:true});renderer.setPixelRatio(Math.min(window.devicePixelRatio||1,1.5));renderer.outputColorSpace=THREE.SRGBColorSpace;renderer.toneMapping=THREE.ACESFilmicToneMapping;renderer.toneMappingExposure=camera.lighting==='night'?0.75:1.15;
   const scene=new THREE.Scene();scene.background=new THREE.Color(camera.lighting==='night'?0x0b1626:0xbfcfdb);const perspective=new THREE.PerspectiveCamera(42,1,0.1,100000);perspective.position.set(1,1,1);controls=new OrbitControls(perspective,renderer.domElement);controls.enableDamping=false;controls.maxPolarAngle=Math.PI/2-0.01;controls.enablePan=true;controls.screenSpacePanning=false;
   const hemi=new THREE.HemisphereLight(camera.lighting==='night'?0x89b7ff:0xf2f9ff,camera.lighting==='night'?0x293f25:0x968878,camera.lighting==='night'?0.45:2);scene.add(hemi);const sun=new THREE.DirectionalLight(camera.lighting==='night'?0x97baff:0xffe6c6,camera.lighting==='night'?0.55:2.4);sun.position.set(-1,2,-1);scene.add(sun);
   renderer.domElement.setAttribute('aria-label','Interactive 3D geometry / Интерактивная 3D геометрия');renderer.domElement.style.cssText='display:block;width:100%;height:100%;touch-action:none';node.appendChild(renderer.domElement);
   const resize=()=>{if(!renderer||!node.clientWidth||!node.clientHeight)return;perspective.aspect=node.clientWidth/node.clientHeight;perspective.updateProjectionMatrix();renderer.setSize(node.clientWidth,node.clientHeight,false);renderer.render(scene,perspective)};resize();ob=new ResizeObserver(resize);ob.observe(node);
   const draw=()=>{if(disposed||!renderer)return;if(modelRoot&&controls){const distance=perspective.position.distanceTo(controls.target);const near=Math.max(0.05,distance/250);if(near!==perspective.near){perspective.near=near;perspective.updateProjectionMatrix();}}renderer.render(scene,perspective)};controls.addEventListener("change",draw);draw();
   void fetch(model,{signal:cancel.signal}).then(async r=>{if(!r.ok)throw new Error((await r.text()).slice(0,400)||`HTTP ${r.status}`);return r.arrayBuffer()}).then(async bytes=>{const gltf=await new GLTFLoader().parseAsync(bytes,'');if(disposed){release(gltf.scene);return}modelRoot=gltf.scene;modelRoot.traverse(o=>{if(o instanceof THREE.Mesh){for(const mat of Array.isArray(o.material)?o.material:[o.material]){const order=mat.userData.rustmapDrapeOrder;if(Number.isInteger(order)&&order>=0&&order<=128){mat.polygonOffset=true;mat.polygonOffsetFactor=0;mat.polygonOffsetUnits=-Math.max(1,order);mat.needsUpdate=true;}}}});scene.add(modelRoot);const bbox=new THREE.Box3().setFromObject(modelRoot);if(bbox.isEmpty())throw new Error('Empty geometry');let size=bbox.getSize(new THREE.Vector3()),center=bbox.getCenter(new THREE.Vector3()),dist=Math.max(size.x,size.y,size.z,1)*1.5;
    controls!.target.copy(center);const az=camera.azimuth*Math.PI/180;perspective.position.set(center.x+Math.sin(az)*dist,center.y+dist*0.85,center.z-Math.cos(az)*dist);perspective.near=Math.max(0.05,dist/250);perspective.far=dist*15;perspective.updateProjectionMatrix();controls!.minDistance=1;controls!.maxDistance=dist*10;controls!.update();let n=0;modelRoot.traverse(o=>{if(o instanceof THREE.Mesh)n+=o.geometry.getAttribute('position').count/3});setMeshCount(n);setState('ready');draw();
   }).catch(e=>{if(!disposed&&!cancel.signal.aborted){setProblem(String(e.message??e));setState('error')}});
  }catch(e){setProblem(String(e));setState('error')}
  return()=>{disposed=true;cancel.abort();ob?.disconnect();controls?.dispose();if(modelRoot)release(modelRoot);renderer?.dispose();renderer?.forceContextLoss();renderer?.domElement.remove()};
 },[model,camera.lighting,camera.azimuth]);
 const move=(dx:number,dy:number)=>setTile(v=>({...v,x:(v.x+dx+2**v.z)%(2**v.z),y:Math.max(0,Math.min(2**v.z-1,v.y+dy))}));
 return <div className="live-3d-overlay" style={{position:'absolute',inset:0,zIndex:8,background:'var(--map)'}}><div ref={host} style={{width:'100%',height:'100%'}}/><div style={{position:'absolute',bottom:16,left:12,right:12,display:'flex',justifyContent:'space-between',gap:8,flexWrap:'wrap',pointerEvents:'none'}}><div role="status" data-live3d-state={state} className="map-chip" style={{padding:10,pointerEvents:'auto',maxWidth:'80%'}}>{state==='ready'?`${meshCount.toLocaleString()} △ · z${tile.z}/${tile.x}/${tile.y}`:state==='loading'?t('Загрузка 3D геометрии…'):t('3D геометрия недоступна')}{state==='error'&&<small style={{display:'block',overflowWrap:'anywhere'}}>{problem}</small>}<small style={{display:'block'}}>{t('Экспериментальная область · мышь / касание: вращение, масштаб')}</small>{state==='ready'&&<a href={tileset} target="_blank" rel="noreferrer" style={{color:'inherit'}}>OGC 3D Tiles</a>}</div><div className="map-chip" style={{padding:5,pointerEvents:'auto'}}>{([[-1,0,'←'],[0,-1,'↑'],[0,1,'↓'],[1,0,'→']] as const).map(([dx,dy,label])=><button key={label} type="button" className="secondary" aria-label={`${t('Соседняя область')} ${label}`} onClick={()=>move(dx,dy)}>{label}</button>)}</div></div></div>;
}
