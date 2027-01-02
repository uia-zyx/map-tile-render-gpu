import type {ObliqueCamera} from './ObliqueControls';
export type ScenePreset={id:string;title:string;title_ru:string;description:string;description_ru:string;project_style:string;mode:'png'|'live'|'both';requires_imagery:boolean;experimental:boolean;available:boolean;recommended_zoom?:number;min_zoom?:number;max_zoom?:number;gallery_opt_in?:boolean;requires_geometry_visibility?:boolean;primary_photo?:boolean;params:Record<string,unknown>};
export type ScenePresets={version:1;items:ScenePreset[];primary_items?:ScenePreset[]};
export const photoPresetIds=['photo-spring','photo-summer','photo-autumn','photo-winter','photo-day-mono','photo-night-mono'] as const;
const plain=(v:unknown):v is Record<string,unknown>=>!!v&&typeof v==='object'&&!Array.isArray(v);
const string=(v:unknown,n=1024):v is string=>typeof v==='string'&&v.length>0&&v.length<=n;
function validRows(rows:unknown):rows is ScenePreset[]{
 if(!Array.isArray(rows)||rows.length>96)return false;
 const ids=new Set<string>();
 return rows.every(p=>plain(p)&&string(p.id,100)&&/^[A-Za-z0-9_-]+$/.test(p.id)&&!ids.has(p.id)&&!!ids.add(p.id)
  &&['title','title_ru','description','description_ru','project_style'].every(k=>string(p[k]))
  &&['png','live','both'].includes(String(p.mode))
  &&['requires_imagery','experimental','available'].every(k=>typeof p[k]==='boolean')
  &&['recommended_zoom','min_zoom','max_zoom'].every(k=>p[k]===undefined||(typeof p[k]==='number'&&Number.isInteger(p[k])&&p[k]>=1&&p[k]<=22))
  &&['gallery_opt_in','requires_geometry_visibility','primary_photo'].every(k=>p[k]===undefined||typeof p[k]==='boolean')
  &&plain(p.params)&&Object.keys(p.params).length<=40&&Object.values(p.params).every(a=>typeof a==='boolean'||(typeof a==='number'&&Number.isFinite(a))||typeof a==='string'&&a.length<=128));
}
export function isScenePresets(v:unknown):v is ScenePresets{
 if(!plain(v)||v.version!==1||!validRows(v.items))return false;
 return v.primary_items===undefined||(validRows(v.primary_items)&&v.primary_items.length===photoPresetIds.length
  &&v.primary_items.every((p,i)=>p.id===photoPresetIds[i]&&p.primary_photo===true));
}
/** Explicitly featured recipes come from the current renderer even if an old
 * local gallery catalog is installed. Preserve archived manifests for CLI. */
export function primaryScenePresets(catalog:ScenePresets):ScenePreset[]{
 return catalog.primary_items??catalog.items.filter(p=>p.primary_photo===true&&photoPresetIds.some(id=>id===p.id));
}
export type PresetContext={live:boolean;rayAvailable:boolean;lighting:string[];imagery:boolean;cloudTypes?:string[];geometryRelief?:boolean;volumeGeometryVisibility?:boolean;zoom?:number};
export function presetUsable(p:ScenePreset,c:PresetContext):boolean{
 return p.available&&(p.mode==='both'||p.mode===(c.live?'live':'png'))&&(!p.requires_imagery||c.imagery)&&(!p.params.geometry_relief_cm||(!c.live&&c.geometryRelief===true))
 &&(!p.requires_geometry_visibility||(!c.live&&c.volumeGeometryVisibility===true))
 &&(c.zoom===undefined||((p.min_zoom===undefined||c.zoom>=p.min_zoom)&&(p.max_zoom===undefined||c.zoom<=p.max_zoom)))
 &&(p.params.renderer!=='raytrace'||(!c.live&&c.rayAvailable))
 &&(typeof p.params.lighting!=='string'||c.lighting.includes(p.params.lighting))
 &&(typeof p.params.cloud_type!=='string'||(!c.live&&(c.cloudTypes??[]).includes(p.params.cloud_type)))
}
const ranges:Record<string,[keyof ObliqueCamera,number,number]>={tilt:['tilt',0,60],azimuth:['azimuth',0,359],geometry_relief_cm:['geometryReliefCm',0,30],ray_relief:['rayRelief',0,200],fallback_height:['fallbackHeight',1,300],gsd_cm:['gsdCm',10,1000],blur:['blur',0,8],haze:['haze',0,60],noise:['noise',0,20],noise_kind:['noiseKind',0,3],imagery_opacity:['imageryOpacity',0,100],light_quality:['lightQuality',0,3],ambient:['ambient',0,100],ao:['ao',0,100],shadow:['shadow',0,100],shadow_softness:['shadowSoftness',0,8],motion:['motion',0,8],motion_angle:['motionAngle',0,359],weather_intensity:['weatherIntensity',0,100],weather_seed:['weatherSeed',0,4294967295],contrast:['contrast',0,200],exposure:['exposure',-100,100],saturation:['saturation',0,200],gamma:['gamma',50,200],shadows:['shadows',-100,100],highlights:['highlights',-100,100],gsd_latitude:['gsdLatitude',-85.051129,85.051129]};
export function presetCamera(p:ScenePreset,base:ObliqueCamera,c:PresetContext):ObliqueCamera|null{
 if(!presetUsable(p,c))return null;
 const v=p.params;const out={...base};const target=out as Record<string,unknown>;
 for(const [key,[prop,min,max]] of Object.entries(ranges)){const n=v[key];if(typeof n==='number'&&Number.isFinite(n)&&n>=min&&n<=max&&(key==='gsd_latitude'||Number.isInteger(n)))target[prop]=n;}
 function pick(prop:keyof ObliqueCamera,key:string,allowed:unknown[]){if(allowed.includes(v[key]))target[prop]=v[key];}
 pick('lighting','lighting',['day','bright','dawn','sunset','night']);pick('sensor','sensor',['none','optical','pan','pixel','mono']);
 pick('quality','quality',['auto','performance','high']);pick('season','season',['spring','summer','autumn','winter']);
 pick('weather','weather',['clear','cloudy','fog','rain','snow']);pick('cloudType','cloud_type',['auto','cumulus','stratus','cirrus','cumulonimbus']);pick('imageryBlend','imagery_blend',['normal','multiply']);
 if(c.imagery&&(p.requires_imagery||v.imagery==='auto'))out.imagery='auto';else if(v.imagery==='none')out.imagery='none';
 if(typeof v.imagery_roofs==='boolean')out.imageryRoofs=v.imagery_roofs;
 // Saved source, arbitrary SQL/layers and DEM selectors are never changed by a camera preset.
 out.renderer=!c.live&&v.renderer==='raytrace'?'raytrace':'raster';
 if(c.live){out.liveQuality=out.quality;out.sensor='none';}
 if(out.renderer==='raytrace')out.lightQuality=0;
 return out;
}
