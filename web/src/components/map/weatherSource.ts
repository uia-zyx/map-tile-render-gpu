import type {HomeView} from '../../domain/types';
export type SceneWeather='clear'|'cloudy'|'fog'|'rain'|'snow';
export type WeatherSample={weather:SceneWeather;intensity:number;cloudCover:number;temperature:number;time:string;lat:number;lon:number};
const endpoint='https://api.open-meteo.com/v1/forecast';
const ttl=15*60*1000;
const memo=new Map<string,{expires:number;sample:WeatherSample}>();
const finite=(v:unknown,min:number,max:number):v is number=>typeof v==='number'&&Number.isFinite(v)&&v>=min&&v<=max;
export function weatherCoordinates(view:HomeView){if(!finite(view.lat,-85.052,85.052)||!finite(view.lon,-180,180))throw new Error('Invalid map center');return {lat:Math.round(view.lat*100)/100,lon:Math.round(view.lon*100)/100}}
export function parseWeather(raw:unknown,coords:{lat:number;lon:number}):WeatherSample{
 const obj=(raw as {current?:Record<string,unknown>})?.current;
 if(!obj||!finite(obj.temperature_2m,-100,100)||!finite(obj.cloud_cover,0,100)||!finite(obj.weather_code,0,99)||!Number.isInteger(obj.weather_code)||typeof obj.time!=='string'||!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(obj.time))throw new Error('Invalid weather response');
 const code=obj.weather_code,cloudCover=Math.round(obj.cloud_cover),rain=finite(obj.rain,0,300)?obj.rain:0,snow=finite(obj.snowfall,0,300)?obj.snowfall:0;
 const weather:SceneWeather=snow>0||[71,73,75,77,85,86].includes(code)?'snow':rain>0||[51,53,55,56,57,61,63,65,66,67,80,81,82,95,96,99].includes(code)?'rain':[45,48].includes(code)?'fog':cloudCover>=20?'cloudy':'clear';
 const intensity=weather==='snow'?Math.min(100,Math.max(30,Math.round(snow*45))):weather==='rain'?Math.min(100,Math.max(25,Math.round(rain*50))):weather==='fog'?70:weather==='cloudy'?cloudCover:0;
 return {...coords,weather,intensity,cloudCover,temperature:obj.temperature_2m,time:obj.time+'Z'};
}
/** Explicit operator action. Only a rounded map center goes to the fixed API,
 * not user's location or project properties. No requests per tile. */
export async function fetchWeather(view:HomeView,signal?:AbortSignal):Promise<WeatherSample>{
 const coords=weatherCoordinates(view),key=JSON.stringify(coords),hit=memo.get(key);if(hit&&hit.expires>Date.now())return hit.sample;
 const q=new URLSearchParams({latitude:String(coords.lat),longitude:String(coords.lon),current:'temperature_2m,cloud_cover,weather_code,rain,snowfall',timezone:'GMT'});
 const r=await fetch(endpoint+'?'+q,{signal,credentials:'omit',referrerPolicy:'no-referrer',redirect:'error'});
 if(!r.ok)throw new Error('Weather HTTP '+r.status);
 const length=Number(r.headers.get('content-length'));if(length>65536)throw new Error('Weather payload too large');
 // API contains only one current observation; bound the decoded stream too.
 const reader=r.body?.getReader();if(!reader)throw new Error('Empty weather response');
 let size=0;const chunks:Uint8Array[]=[];try{for(;;){const {value,done}=await reader.read();if(done)break;size+=value.length;if(size>65536)throw new Error('Weather payload too large');chunks.push(value)}}finally{await reader.cancel().catch(()=>{});reader.releaseLock()}
 const bytes=new Uint8Array(size);let offset=0;for(const chunk of chunks){bytes.set(chunk,offset);offset+=chunk.length}
 const sample=parseWeather(JSON.parse(new TextDecoder().decode(bytes)),coords);
 if(memo.size>=64)memo.delete(memo.keys().next().value!);memo.set(key,{sample,expires:Date.now()+ttl});return sample;
}
