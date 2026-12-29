import {forwardRef,useEffect,useImperativeHandle,useRef,useState} from 'react';
import {Map as LibreMap,NavigationControl,ScaleControl,setWorkerUrl,type StyleSpecification} from 'maplibre-gl';
import 'maplibre-gl/dist/maplibre-gl.css';
import workerUrl from 'maplibre-gl/dist/maplibre-gl-worker.mjs?url';
// MapLibre v6 resolves its filename dynamically; explicitly emit the pinned
// module worker as a Vite asset instead of relying on an unbundled filename.
setWorkerUrl(workerUrl);
import {fromLonLat,toLonLat} from 'ol/proj';
import {useTranslation} from '../../i18n';
import {clampBounds} from '../../domain';
import {nativeToLibreZoom,libreToNativeZoom} from '../../domain/render/aggregateVectorStyle';
import type {HomeView,Bounds} from '../../domain/types';
import type {MapApi} from './MapCanvas';
type Props={style:StyleSpecification;home:HomeView;onZoom:(z:number)=>void;onRaster:()=>void};
export default forwardRef<MapApi,Props>(function MapLibreCanvas(props,ref){
 const {t}=useTranslation();const host=useRef<HTMLDivElement>(null),map=useRef<LibreMap|null>(null),latest=useRef(props),lastStyle=useRef('');latest.current=props;
 const [status,setStatus]=useState<'loading'|'ready'|'error'>('loading'),[detail,setDetail]=useState('');
 useEffect(()=>{
  if(!host.current)return;let m:LibreMap|undefined;let active=true;
  try{
   const start=latest.current.home;m=new LibreMap({container:host.current,style:latest.current.style,center:[start.lon,start.lat],zoom:nativeToLibreZoom(start.zoom),minZoom:nativeToLibreZoom(0),maxZoom:nativeToLibreZoom(22),renderWorldCopies:false,dragRotate:false,pitchWithRotate:false,attributionControl:{compact:true},fadeDuration:0,maxPitch:0});
   map.current=m;lastStyle.current=JSON.stringify(latest.current.style);m.addControl(new NavigationControl({showCompass:false}),'top-right');m.addControl(new ScaleControl({unit:'metric'}),'bottom-left');m.touchZoomRotate.disableRotation();
   m.on('error',e=>{if(active){setStatus('error');setDetail(e.error?.message??'MapLibre error');}});
   m.on('idle',()=>{if(active&&m!.isSourceLoaded('map-data')){if(host.current){host.current.dataset.auditCameraZoom=String(m!.getZoom());host.current.dataset.auditSourceTileSize=String((m!.getSource('map-data') as unknown as {tileSize?:number})?.tileSize);};setStatus(s=>s==='error'?'error':'ready');}});
   m.on('moveend',()=>{if(active)latest.current.onZoom(Math.round(libreToNativeZoom(m!.getZoom())));});
  }catch(e){setStatus('error');setDetail(e instanceof Error?e.message:'MapLibre initialization failed');}
  const observer=new ResizeObserver(()=>m?.resize());observer.observe(host.current);
  return()=>{active=false;observer.disconnect();m?.remove();map.current=null;};
 },[]);
 useEffect(()=>{const m=map.current,next=JSON.stringify(props.style);if(!m||next===lastStyle.current)return;lastStyle.current=next;setStatus('loading');setDetail('');m.setStyle(props.style,{diff:true});},[props.style]);
 useImperativeHandle(ref,()=>({extent:()=>{const b=map.current?.getBounds();return b?clampBounds([...fromLonLat([b.getWest(),b.getSouth()]),...fromLonLat([b.getEast(),b.getNorth()])]):null;},currentView:()=>{const m=map.current;if(!m)return null;const p=m.getCenter();return {lon:p.lng,lat:p.lat,zoom:Math.round(libreToNativeZoom(m.getZoom()))};},zoom:()=>map.current?libreToNativeZoom(map.current.getZoom()):latest.current.home.zoom,home:()=>{const h=latest.current.home;map.current?.jumpTo({center:[h.lon,h.lat],zoom:nativeToLibreZoom(h.zoom)});},select:()=>latest.current.onRaster(),fitTerrain:(extent:Bounds)=>map.current?.fitBounds([toLonLat(extent.slice(0,2)) as [number,number],toLonLat(extent.slice(2,4)) as [number,number]],{duration:0})}),[]);
 return <section className="map-panel maplibre-panel" aria-label={t('Интерактивная карта')}><div ref={host} className="maplibre-host"/><div className="maplibre-state" role={status==='error'?'alert':'status'} data-vector-state={status}>{status==='error'?<><strong>{t('Не удалось отрисовать PBF.')}</strong><small>{detail.slice(0,200)}</small><button className="secondary" onClick={props.onRaster}>{t('Вернуться к серверному PNG')}</button></>:status==='ready'?'MapLibre GL · PBF':t('Загружаем PBF…')}</div></section>;
});
