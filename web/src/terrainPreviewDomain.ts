import {HALF} from './domain';
import type {Bounds} from './types';

export type TerrainPreview={blob:Blob;extent:Bounds;title:string};
export function parsePreviewExtent(header:string|null):Bounds|null{
 if(!header)return null;
 try{
  const coordinates:unknown=JSON.parse(header);
  if(!Array.isArray(coordinates)||coordinates.length!==4||!coordinates.every(v=>typeof v==='number'&&Number.isFinite(v)&&Math.abs(v)<=HALF+.001))return null;
  const [a,b,c,d]=coordinates as Bounds;
  if(a>=c||b>=d)return null;
  return [a,b,c,d];
 }catch{return null;}
}

export type ContourPreview={geojson:object;extent:Bounds;title:string;interval:number;indexEvery:number};
