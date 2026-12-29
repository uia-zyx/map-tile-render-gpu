import {describe,it,expect} from 'vitest';
import type {ActiveInputs} from './projectEditDomain';
import {defaultStyle} from './projectEditDomain';
import type {Layer,ProjectSource,ProjectNode} from '../types';
import {groupProjectSources,sourceGroupMatches} from './sourceGroups';
const layer=(id:string,source_id:string,table_id:string):Layer=>({id,title:id,kind:'postgis',visible:true,opacity:1,min_zoom:0,max_zoom:22,style:defaultStyle(),override:null,source_id,table_id});
const areas={id:'areas',schema:'map_region_7eaf3ba639e4ed63',table:'planet_osm_polygon',geometry_column:'way'};
const inputs:ActiveInputs={configured:[layer('landuse','regional','areas'),layer('overview-landuse','regional','area-alias'),layer('roads','regional','lines'),layer('places','regional','points'),layer('other','other','areas'),{...layer('paper-color','',''),kind:'geojson',data_source_key:'file-0',data_source_kind:'generated',data_source_name:'paper-background.geojson'},{...layer('paper-background','',''),kind:'geojson',data_source_key:'file-0',data_source_kind:'generated',data_source_name:'paper-background.geojson'}],catalog:{sources:[{id:'regional',title:'Regional OSM',tables:[areas,{...areas,id:'area-alias'}, {...areas,id:'lines',table:'planet_osm_line'}, {...areas,id:'points',table:'planet_osm_point'}]},{id:'other',title:'Separate permission',tables:[areas]}],trees:[]}};
const sources:ProjectSource[]=inputs.configured.map(l=>({kind:'configured',id:l.id,layer_id:l.id}));
const nodes:ProjectNode[]=sources.map((s,i)=>({kind:'layer',id:'n-'+s.id,title:s.id,source_id:s.id,style:defaultStyle(),visible:true,opacity:1,min_zoom:i,max_zoom:22}));
describe('physical project sources',()=>{
 it('groups managed thematic aliases and physical tables, with permission and geometry-column boundaries',()=>{
  const groups=groupProjectSources(sources,inputs,nodes);expect(groups.filter(g=>g.kind==='postgis')).toHaveLength(4);const polygon=groups.find(g=>g.title==='planet_osm_polygon'&&g.subtitle.startsWith('Regional'))!;expect(polygon.aliases.map(s=>s.id)).toEqual(['landuse','overview-landuse']);expect(polygon.dependents.map(n=>n.id)).toEqual(['n-landuse','n-overview-landuse']);expect(sourceGroupMatches(polygon,'overview-landuse','PostGIS')).toBe(true);expect(groups.filter(g=>g.kind==='generated')).toHaveLength(1);expect(groups.find(g=>g.kind==='generated')?.aliases).toHaveLength(2);expect(sources).toHaveLength(7);
 });
 it('groups exact same project asset and configured file tokens but never guesses when metadata is missing',()=>{
  const g=groupProjectSources([{kind:'asset',id:'a',path:'data/a.geojson'},{kind:'asset',id:'b',path:'data/a.geojson'},{kind:'asset',id:'c',path:'data/b.geojson'}],null,[]);expect(g).toHaveLength(2);expect(g[0].aliases).toHaveLength(2);expect(groupProjectSources(sources,null,nodes)).toHaveLength(7);
 });
});
