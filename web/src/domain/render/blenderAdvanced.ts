export type BounceSettings={max:number;diffuse:number;glossy:number;transmission:number;transparent:number;volume:number};
export type AdaptiveSettings={enabled:boolean;threshold_milli?:number;min_samples?:number};
export type FocusSettings={mode:'ground'|'cloud'|'height';height_m?:number;aperture_cm:number};
export type BlenderAdvanced={focus?:FocusSettings;bounces?:BounceSettings;adaptive?:AdaptiveSettings;denoiser?:'oidn_cpu'|'optix';eevee_raytracing?:boolean};
export const defaultBounces:BounceSettings={max:12,diffuse:4,glossy:4,transmission:12,transparent:8,volume:0};
export const bounceKeys=['diffuse','glossy','transmission','transparent','volume'] as const;
export function updateBounce(b:BounceSettings,key:keyof BounceSettings,value:number):BounceSettings{
 if(key==='max'){const max=Math.max(0,Math.min(64,Math.round(value)));return Object.fromEntries([['max',max],...bounceKeys.map(k=>[k,Math.min(b[k],max)])]) as BounceSettings;}
 return {...b,[key]:Math.min(b.max,Math.max(0,Math.round(value)))};
}
export function blenderAdvancedQuery(advanced:BlenderAdvanced|undefined,engine:string|undefined,samples:number,denoise:boolean,device:string|undefined,tilt=0,cloudAvailable=false):string|null{
 if(!advanced)return null;
 const v:BlenderAdvanced={};
 if(engine==='cycles'){
  if(advanced.bounces)v.bounces=advanced.bounces;
  if(advanced.adaptive){
   const {enabled,threshold_milli,min_samples}=advanced.adaptive;
   v.adaptive={enabled,...(enabled&&threshold_milli!==undefined?{threshold_milli}:{}),...(enabled&&min_samples!==undefined?{min_samples:Math.min(min_samples,samples)}:{})};
  }
  if(advanced.focus&&tilt===0&&(advanced.focus.mode!=='cloud'||cloudAvailable))v.focus=advanced.focus;
  if(denoise&&advanced.denoiser&&(advanced.denoiser!=='optix'||device==='optix'))v.denoiser=advanced.denoiser;
 }else if(engine==='eevee'&&advanced.eevee_raytracing!==undefined)v.eevee_raytracing=advanced.eevee_raytracing;
 return Object.keys(v).length?JSON.stringify(v):null;
}
