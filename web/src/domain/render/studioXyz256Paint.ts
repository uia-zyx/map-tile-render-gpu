import type {StyleSpecification,LineLayerSpecification} from 'maplibre-gl';

// MapLibre GL JS 6.23.1 renders line widths for its 256px TileJSON vector
// source at twice the intended CSS width: its camera world tiles are 512px,
// but the line shader derives pixel-to-tile units from the source tile size.
// This is a presentation-only compensation for the pinned Studio runtime.
// Never alter the user's style, the downloaded Style JSON, ordinary 512px
// sources, GeoJSON overlays, or the native render/XYZ addressing contract.
// The only callers are fresh Studio aggregate styles (strict/preview/legacy),
// never a style retrieved from MapLibre after it was already displayed.
const PINNED_RUNTIME='6.23.1';
const TILEJSON_URL='data:application/json,';
function ownXyz256(sourceId:string,source:StyleSpecification['sources'][string],ownedAggregate:boolean):boolean{
 if(!ownedAggregate||sourceId!=='map-data'||source.type!=='vector'||typeof source.url!=='string'||!source.url.startsWith(TILEJSON_URL))return false;
 try{
  const tileJSON=JSON.parse(decodeURIComponent(source.url.slice(TILEJSON_URL.length))) as {tileSize?:unknown;scheme?:unknown;tiles?:unknown};
  if(tileJSON.tileSize!==256||tileJSON.scheme!=='xyz'||!Array.isArray(tileJSON.tiles)||tileJSON.tiles.length!==1||typeof tileJSON.tiles[0]!=='string')return false;
  const url=tileJSON.tiles[0];
  return /\/(?:tegola\/tiles|mvt-composite)\/\{z\}\/\{x\}\/\{y\}\.pbf(?:\?|$)/.test(url);
 }catch{return false;}
}
type LineWidth=NonNullable<LineLayerSpecification['paint']>['line-width'];
const finite=(v:unknown):v is number=>typeof v==='number'&&Number.isFinite(v)&&v>=0;
function displayWidth(width:LineWidth):LineWidth{
 if(finite(width))return width/2;
 // Only the camera expressions produced by the saved style compiler are
 // adapted. Preserve the exact zoom stops rather than wrapping zoom in an
 // invalid nested arithmetic expression or guessing at arbitrary user paint.
 if(!Array.isArray(width)||width.length<4)return width;
 const expr=width as unknown[];
 const zoomIs=(v:unknown)=>Array.isArray(v)&&v.length===1&&v[0]==='zoom';
 let first:number;
 if(expr[0]==='interpolate'&&Array.isArray(expr[1])&&expr[1][0]==='linear'&&zoomIs(expr[2])&&expr.length>=5&&(expr.length-3)%2===0)first=4;
 else if(expr[0]==='step'&&zoomIs(expr[1])&&expr.length>=5&&(expr.length-3)%2===0)first=2;
 else return width;
 for(let i=first;i<expr.length;i+=2)if(!finite(expr[i]))return width;
 // Camera zoom -1 is valid for native XYZ0. Preserve every stop verbatim.
 for(let i=3;i<expr.length;i+=2)if(typeof expr[i]!=='number'||!Number.isFinite(expr[i]))return width;
 const copy=[...expr];for(let i=first;i<copy.length;i+=2)copy[i]=(copy[i] as number)/2;
 return copy as LineWidth;
}
export function studioXyz256Paint(style:StyleSpecification,runtimeVersion:string):StyleSpecification{
 if(runtimeVersion!==PINNED_RUNTIME)return style;
 const ownedAggregate=(style.metadata as Record<string,unknown>|undefined)?.['rustmap:xyz-tile-size']===256;
 const sources=new Set(Object.entries(style.sources).filter(([id,source])=>ownXyz256(id,source,ownedAggregate)).map(([id])=>id));
 if(!sources.size)return style;
 let changed=false;
 const layers=style.layers.map(layer=>{
  if(layer.type!=='line'||!sources.has(layer.source)||!layer.paint)return layer;
  const width=layer.paint['line-width'],display=displayWidth(width);if(display===width)return layer;
  changed=true;return {...layer,paint:{...layer.paint,'line-width':display}};
 });
 return changed?{...style,layers}:style;
}
