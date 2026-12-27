import type {DrawingGeometry} from '../types';

/** All shapes are constructed in the map's projected EPSG:3857 coordinates,
 * then serialized to the existing WGS84 GeoPackage append API. No screen-pixel
 * radius, geodesic precision claim, implicit clipping, or parametric storage. */
export type DrawingTool='free'|'circle'|'ellipse'|'rectangle'|'rotated_rectangle'|'hexagon'|'arc';
export type ShapeTool=Exclude<DrawingTool,'free'>;
type XY=[number,number];
export type ProjectedShape={type:'Polygon';coordinates:XY[][]}|{type:'LineString';coordinates:XY[]};
const HALF=20037508.342789244, MIN=0.01, TAU=2*Math.PI;
export const shapeTools=(kind:DrawingGeometry):ShapeTool[]=>kind==='polygon'?['circle','ellipse','rectangle','rotated_rectangle','hexagon']:kind==='line'?['arc']:[];
export const shapePointCount=(tool:ShapeTool):2|3=>tool==='arc'||tool==='rotated_rectangle'?3:2;
const valid=(p:readonly number[]):p is XY=>p.length===2&&p.every(n=>Number.isFinite(n)&&Math.abs(n)<HALF-0.01);
const distance=(a:XY,b:XY)=>Math.hypot(b[0]-a[0],b[1]-a[1]);
const add=(a:XY,b:XY):XY=>[a[0]+b[0],a[1]+b[1]];
const sub=(a:XY,b:XY):XY=>[a[0]-b[0],a[1]-b[1]];
const scale=(a:XY,k:number):XY=>[a[0]*k,a[1]*k];
const dot=(a:XY,b:XY)=>a[0]*b[0]+a[1]*b[1];
const cross=(a:XY,b:XY)=>a[0]*b[1]-a[1]*b[0];
function polygon(points:XY[]):ProjectedShape|null{
 if(points.length<3||!points.every(valid))return null;
 const a=points[0],area=points.reduce((s,p,i)=>s+cross(sub(p,a),sub(points[(i+1)%points.length],a)),0);
 if(!Number.isFinite(area)||Math.abs(area)<MIN*MIN)return null;
 const ring=area<0?[...points].reverse():points;
 return {type:'Polygon',coordinates:[[...ring,[...ring[0]]]]};
}
function normalizedAngle(a:number){return ((a%TAU)+TAU)%TAU;}
/** Circular arc through all three points; near-collinear/duplicate/world-edge
 * controls are rejected instead of inventing a giant circle. Each leg includes
 * its exact specified endpoint and uses a bounded angular sampling interval. */
function arc(a:XY,b:XY,c:XY):ProjectedShape|null {
 const u=sub(b,a),v=sub(c,a),d=2*cross(u,v),m=Math.max(distance(a,b),distance(b,c),distance(c,a));
 if(m<MIN||distance(a,b)<MIN||distance(b,c)<MIN||distance(c,a)<MIN||Math.abs(d)<1e-8*m*m)return null;
 const u2=dot(u,u),v2=dot(v,v),center=add(a,[(u2*v[1]-v2*u[1])/d,(u[0]*v2-v[0]*u2)/d]);
 const radius=distance(center,a);if(!Number.isFinite(radius)||radius<MIN)return null;
 const angles=[a,b,c].map(p=>Math.atan2(p[1]-center[1],p[0]-center[0]));
 const ab=normalizedAngle(angles[1]-angles[0]),ac=normalizedAngle(angles[2]-angles[0]),direction=ab<ac?1:-1;
 const sweep=(start:number,end:number)=>direction*normalizedAngle(direction*(end-start));
 const points:XY[]=[a];const append=(start:number,end:number,exact:XY)=>{
  const delta=sweep(start,end),steps=Math.max(1,Math.ceil(Math.abs(delta)/(Math.PI/36)));
  for(let i=1;i<steps;i++){const t=start+delta*i/steps;points.push(add(center,[radius*Math.cos(t),radius*Math.sin(t)]));}
  points.push(exact);
 };
 append(angles[0],angles[1],b);append(angles[1],angles[2],c);
 return points.length<=75&&points.every(valid)?{type:'LineString',coordinates:points}:null;
}
/** For unfinished previews pass the current hover point as the final control.
 * Callers reject null and never persist a degenerate sketch. */
export function buildProjectedShape(tool:ShapeTool,controls:readonly (readonly number[])[]):ProjectedShape|null{
 const count=shapePointCount(tool);
 if(controls.length<count||!controls.slice(0,count).every(valid))return null;
 const [a,b,c]=controls.slice(0,count) as XY[];
 const d=sub(b,a);if(distance(a,b)<MIN)return null;
 if(tool==='arc')return arc(a,b,c);
 if(tool==='rectangle'){
  if(Math.abs(d[0])<MIN||Math.abs(d[1])<MIN)return null;
  return polygon([a,[b[0],a[1]],b,[a[0],b[1]]]);
 }
 if(tool==='rotated_rectangle'){
  const n=scale([-d[1],d[0]],1/distance(a,b)),width=dot(sub(c,a),n);
  if(Math.abs(width)<MIN)return null;
  const offset=scale(n,width);
  return polygon([a,b,add(b,offset),add(a,offset)]);
 }
 const radius=distance(a,b),radii:XY=tool==='ellipse'?[Math.abs(d[0]),Math.abs(d[1])]:[radius,radius];
 if(radii.some(r=>r<MIN))return null;
 const countVertices=tool==='hexagon'?6:64,angle=tool==='ellipse'?0:Math.atan2(d[1],d[0]);
 return polygon(Array.from({length:countVertices},(_,i)=>{const t=angle+TAU*i/countVertices;return add(a,[radii[0]*Math.cos(t),radii[1]*Math.sin(t)]);}));
}
