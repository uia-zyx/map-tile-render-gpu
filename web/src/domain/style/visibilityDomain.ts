import type {ScaleRange} from '../types';
export type VisibilityUnit='zoom'|'scale'|'legacy';
export type VisibilityPatch=ScaleRange&{min_zoom?:number;max_zoom?:number};
export type ZoomBounds=readonly [number,number];

/** Native coverage is not an authored zoom restriction. Old saved projects
 * with both authored restrictions are represented faithfully, until an
 * explicit user-confirmed unit choice clears one restriction. */
export function visibilityUnit(bounds:ZoomBounds,zoom:ZoomBounds,scale:ScaleRange):VisibilityUnit{
 const hasZoom=zoom[0]!==bounds[0]||zoom[1]!==bounds[1];
 const hasScale=scale.min_scale_denominator!=null||scale.max_scale_denominator!=null;
 return hasScale?(hasZoom?'legacy':'scale'):'zoom';
}
export function switchVisibilityUnit(unit:Exclude<VisibilityUnit,'legacy'>,bounds:ZoomBounds):VisibilityPatch{
 return unit==='zoom'?{min_scale_denominator:undefined,max_scale_denominator:undefined}:{min_zoom:bounds[0],max_zoom:bounds[1]};
}
export function clearsVisibilityConstraint(unit:Exclude<VisibilityUnit,'legacy'>,bounds:ZoomBounds,zoom:ZoomBounds,scale:ScaleRange):boolean{
 return unit==='zoom'?scale.min_scale_denominator!=null||scale.max_scale_denominator!=null:zoom[0]!==bounds[0]||zoom[1]!==bounds[1];
}
