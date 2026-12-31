import type {Scene3DStyle,SceneAssetKind,SceneAssetPlacement} from '../../domain/types';
export const vegetationAssets:readonly SceneAssetKind[]=['forest_mix','oak','pine','broadleaf','bush','grass','meadow_mix'];
export function vegetation(a:SceneAssetKind):boolean{return vegetationAssets.includes(a)}
export function sceneGeometryCapabilities(geometry?:string){
 const g=(geometry??'').toLowerCase();const mixed=!g||/^(geometry|unknown|mixed|collection)$/.test(g)||g.includes('collection')||g.includes('mixed');
 const point=g.includes('point');const area=g.includes('polygon')||g.includes('area');const line=g.includes('line')||g.includes('curve');
 return mixed||!(point||area||line)?{point:true,area:true,line:true,known:false}:{point,area,line,known:true};
}
export function sceneRoles(g:ReturnType<typeof sceneGeometryCapabilities>):Scene3DStyle['role'][]{
 const out:Scene3DStyle['role'][]=['auto'];if(g.area||g.line)out.push('ground');if(g.area)out.push('building');if(g.point)out.push('tree');out.push('omit');return out;
}
export function assetPlacements(g:ReturnType<typeof sceneGeometryCapabilities>,asset:SceneAssetKind,role:Scene3DStyle['role']):SceneAssetPlacement['placement'][]{
 if(role==='omit')return [];
 const out:SceneAssetPlacement['placement'][]=[];if(g.point)out.push('points');if(g.area&&role!=='building'&&vegetation(asset))out.push('scatter');return out;
}
export function defaultSceneAsset(g:ReturnType<typeof sceneGeometryCapabilities>,role:Scene3DStyle['role']='auto'):SceneAssetPlacement{
 return g.area&&role!=='building'?{asset:'forest_mix',placement:'scatter',spacing_m:12,height_m:10,seed:1,min_zoom:15,detail_zoom:20}:{asset:'oak',placement:'points',spacing_m:12,height_m:10,seed:1,min_zoom:15,detail_zoom:20};
}
