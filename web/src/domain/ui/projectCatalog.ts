import type {ProjectSummary} from '../types';

export const PRIMARY_PHOTO_PROJECT='scene-aerial';
// Exact ids of shipped scene palettes. Never classify arbitrary user-created
// projects by prefix or title. Old projects retain their revisions and URLs.
export const LEGACY_PHOTO_PROJECTS=new Set([
 'scene-natural','scene-cartographic','scene-night','scene-terrain',
 'scene-mineral','scene-slate','scene-silver','scene-alpine','scene-spring',
 'scene-autumn','scene-frost','scene-arid','scene-coast','scene-urban','scene-ruby',
]);

export function projectCatalog(projects:ProjectSummary[],selected:string,expanded=false){
 const primary=projects.find(p=>p.id===PRIMARY_PHOTO_PROJECT);
 if(!primary)return {primary,regular:projects,legacy:[],currentLegacy:undefined,hiddenCount:0};
 const regular=projects.filter(p=>p.id!==PRIMARY_PHOTO_PROJECT&&!LEGACY_PHOTO_PROJECTS.has(p.id));
 const legacy=projects.filter(p=>LEGACY_PHOTO_PROJECTS.has(p.id));
 const currentLegacy=legacy.find(p=>p.id===selected);
 return {primary,regular,legacy:expanded?legacy:[],currentLegacy:expanded?undefined:currentLegacy,
  hiddenCount:expanded?0:legacy.length-(currentLegacy?1:0)};
}
