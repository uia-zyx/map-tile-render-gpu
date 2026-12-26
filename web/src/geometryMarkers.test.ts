import {describe,it,expect} from 'vitest';
import {defaultLineOptions,normalizeStyle,mergeBasicStyle} from './domain';
import type {GeometryMarkers,Style} from './types';
const base:Style={fill:[0,0,0,0],point:[0,0,0,0],radius:0,stroke:[1,0,0,1],width:1,generalize:false};
const markers:GeometryMarkers={placement:'interval',orientation:'tangent',spacing_px:32,phase_px:4,min_zoom:12,max_zoom:20,components:[{shape:'diamond',radius:5,color:[1,0,0,1],offset:[8,2],angle:45}]};
const style=(m:GeometryMarkers=markers)=>({...base,line_options:{...defaultLineOptions,markers:m}});
describe('geometry marker contracts',()=>{
 it('round-trips an ordered native stack without changing legacy styles',()=>{
   const saved=normalizeStyle(style());expect(saved?.line_options?.markers).toEqual(markers);
   expect(saved?.line_options?.markers?.components).not.toBe(markers.components);
   expect(mergeBasicStyle(saved!,{...base,width:3}).line_options?.markers).toEqual(markers);
   expect(normalizeStyle({...base,line_options:defaultLineOptions})?.line_options?.markers).toBeUndefined();
 });
 it('supports all geometry placement and orientations with strict phase and scale limits',()=>{
   for(const placement of ['interval','start','end','vertices','interior'] as const){
     const m={...markers,placement,orientation:placement==='interior'?'screen' as const:'perpendicular' as const};
     expect(normalizeStyle(style(m))?.line_options?.markers).toEqual(m);
   }
   for(const patch of [{spacing_px:7},{spacing_px:513},{phase_px:2049},{phase_px:NaN},{min_zoom:18,max_zoom:17},{components:[]},{components:Array(9).fill(markers.components[0])},{placement:'interior',orientation:'tangent'},{unknown:true}]){
     expect(normalizeStyle(style({...markers,...patch} as GeometryMarkers))).toBeNull();
   }
   expect(normalizeStyle({...style(),road_attributes:true})).toBeNull();
   expect(normalizeStyle({...style(),generalization:{max_zoom:13,line_tolerance_px:.5,min_polygon_bbox_px2:0,min_line_extent_px:0,point_cell_px:0,polygon_tolerance_px:0,aggregate_buildings:true}})).toBeNull();
 });
});
