import {describe,it,expect} from 'vitest';
import type {Layer} from '../types';
import {defaultStyle} from '../project/projectEditDomain';
import {aggregateVectorStyle,aggregateSourceLayer,compatiblePaintOverride,nativeToLibreZoom,libreToNativeZoom} from './aggregateVectorStyle';
const base:Layer={id:'a',title:'A',kind:'postgis',visible:true,opacity:.8,serverOpacity:.8,min_zoom:4,max_zoom:12,aggregateMvtEligible:true,mvtEligible:true,style:{...defaultStyle(),generalize:false,fill:[1,0,1,1],stroke:[0,0,0,1],width:3},override:null};
const compile=(layers:Layer[],enabled=true)=>aggregateVectorStyle(layers,enabled,'/api/projects/test','https://studio.example','r1','© <OSM>');
describe('aggregate PBF Style Spec compiler',()=>{
 it('maps all layers onto one vector source and preserves render order and zoom bounds',()=>{
  const b={...base,id:'road-2',title:'Road',min_zoom:8,max_zoom:22};const p=compile([base,b]);expect(p.reason).toBe('');const style=p.style!;
  expect(Object.keys(style.sources)).toEqual(['map-data']);const src=style.sources['map-data'];expect(src.type).toBe('vector');if(src.type!=='vector')throw Error('wrong source');expect(src.url).toMatch(/^data:application\/json,/);const tileJSON=JSON.parse(decodeURIComponent(src.url!.split(',')[1]));expect(tileJSON.tiles).toEqual(['https://studio.example/api/projects/test/mvt-composite/{z}/{x}/{y}.pbf?layers=a%2Croad-2&rev=r1']);expect(tileJSON.tileSize).toBe(256);expect(tileJSON.vector_layers.map((l:{id:string})=>l.id)).toEqual([aggregateSourceLayer('a'),aggregateSourceLayer('road-2')]);expect(src.maxzoom).toBe(22);expect(src.attribution).toBe('© &lt;OSM&gt;');
  const layers=style.layers.filter(l=>l.type!=='background');expect(layers[0]).toMatchObject({id:'a:fill','source-layer':aggregateSourceLayer('a'),source:'map-data',metadata:{'rustmap:native-xyz-zoom-range':[4,12]},paint:{'fill-color':'#ff00ff','fill-opacity':.8}});expect(layers.at(-1)?.id).toContain('road-2:');expect(aggregateSourceLayer('road-2')).toBe('l_726f61642d32');
 });
 it('round-trips XYZ zoom and does not double-filter saved server visibility in client workers',()=>{
  for(const z of [0,1,14,18,22])expect(libreToNativeZoom(nativeToLibreZoom(z))).toBe(z);
  const p=compile([{...base,min_zoom:0,max_zoom:0}]).style!;
  expect(p.layers[1]).not.toHaveProperty('minzoom');expect(p.layers[1]).not.toHaveProperty('maxzoom');expect(p.layers[1].metadata).toEqual({'rustmap:native-xyz-zoom-range':[0,0]});
  const high=compile([{...base,min_zoom:14,max_zoom:14}]).style!.layers[1];expect(high).not.toHaveProperty('minzoom');expect(high).not.toHaveProperty('maxzoom');expect(high.metadata).toEqual({'rustmap:native-xyz-zoom-range':[14,14]});
 });
 it('uses the same PBF URL for basic paint edits, rejects a changed geometry/filter profile',()=>{
  const changed={...base.style!,fill:[0,1,0,1] as [number,number,number,number]};expect(compatiblePaintOverride(base.style!,changed)).toBe(true);
  expect(compile([{...base,override:changed}]).style?.sources).toEqual(compile([base]).style?.sources);
  expect(compile([{...base,override:{...changed,generalize:true}}]).style).toBeNull();
  expect(compile([{...base,style:{...base.style!,fill:[0,0,0,0]},override:changed}]).style).toBeNull();
 });
 it('ignores a valid 3D-only extension without changing MapLibre style or data URL',()=>{
  const scene3d={role:'building' as const,fixed_height_m:28,fallback_height_m:10,height_field:'height',levels_field:'building:levels',level_height_m:3.2,material:{kind:'masonry' as const,roughness:.7,metallic:.1,ao:.8,normal_strength:.4,displacement_m:0,emissive:[.1,.2,.3] as [number,number,number]}};
  const changed={...base.style!,scene3d};
  expect(compatiblePaintOverride(base.style!,changed)).toBe(true);
  expect(compile([{...base,override:changed}])).toEqual(compile([base]));
  expect(compile([{...base,style:changed}])).toEqual(compile([base]));
  expect(compatiblePaintOverride(base.style!,{...changed,generalize:true})).toBe(false);
 });
 it('never silently drops unsupported visible sources or uses raster fallback',()=>{
  const bad={...base,id:'r',kind:'raster',title:'Imagery',style:null,aggregateMvtEligible:false};expect(compile([base,bad]).reason).toContain('Imagery');expect(compile([base,bad]).style).toBeNull();expect(compile([base,{...bad,visible:false}]).style).not.toBeNull();expect(compile([base],false).style).toBeNull();expect(compile([{...base,aggregateMvtEligible:false}]).style).toBeNull();expect(compile([{...base,serverMinZoom:5}]).style).toBeNull();expect(compile(Array.from({length:17},(_,i)=>({...base,id:'a'+i}))).style).toBeNull();
 });
});
