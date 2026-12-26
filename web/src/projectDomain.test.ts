import {describe,it,expect} from 'vitest';
import {mergeProjectLayers,projectTree,projectMetadataRef,moveProjectLayer,moveProjectSibling,projectOrder,declaredDrawingLayers} from './projectDomain';
import {normalizeStyle,tileUrl} from './domain';
import type {ProjectDraft,Layer,ProjectNode} from './types';
describe('project isolated UI',()=>{
 const style=normalizeStyle({})!;
 it('uses the declared empty drawing geometry without inventing features or changing native metadata',()=>{
  const geometries=['point','line','polygon'] as const;
  const draft:ProjectDraft={title:'Draw',sources:geometries.map(geometry=>({kind:'drawing',id:geometry,geometry,revision:0})),nodes:geometries.map(id=>({kind:'layer',id,title:id,source_id:id,style,visible:true,opacity:1,min_zoom:0,max_zoom:22}))};
  const empty:Layer[]=geometries.map(id=>({id,title:id,kind:'geojson',style,override:null,visible:true,opacity:1,min_zoom:0,max_zoom:22,geometry_type:'Unknown',feature_count:0}));
  const external:Layer={...empty[0],id:'external'};
  const actual:Layer={...empty[0],geometry_type:'POINT',feature_count:1};
  const result=declaredDrawingLayers(draft,[...empty,external]);
  expect(result.slice(0,3).map(l=>l.geometry_type)).toEqual(['Point','LineString','Polygon']);
  expect(result.slice(0,3).map(l=>l.feature_count)).toEqual([0,0,0]);
  expect(result[0].style).toBe(style);
  expect(result[3]).toBe(external);
  expect(declaredDrawingLayers(draft,[actual])[0]).toBe(actual);
  expect(empty.map(l=>l.geometry_type)).toEqual(['Unknown','Unknown','Unknown']);
 });

 it('preserves existing source binding and does not create a second paint layer for local additions',()=>{
  const draft:ProjectDraft={title:'Hybrid',sources:[{id:'src',kind:'catalog',source_id:'city',table_id:'places'},{id:'drawing',kind:'drawing',geometry:'point',revision:1,host_layer_id:'a'}],nodes:[{kind:'layer',id:'a',title:'A',source_id:'src',style,visible:true,opacity:1,min_zoom:0,max_zoom:22}]};
  const layer:Layer={id:'a',title:'A',kind:'postgis',style,override:null,visible:true,opacity:1,min_zoom:0,max_zoom:22,source_id:'city',table_id:'places',localAdditions:true};
  const layers=declaredDrawingLayers(draft,[layer]);expect(layers).toHaveLength(1);expect(layers[0].geometry_type).toBe('Point');expect(layers[0].feature_count).toBeUndefined();
  expect(projectMetadataRef(draft,layers[0])?.source_id).toBe('city');expect(mergeProjectLayers(draft,layers).sources).toEqual(draft.sources);
 });

 it('preserves filters/source aliases while saving active styles and group ordering',()=>{
  const d:ProjectDraft={title:'p',sources:[{id:'src',kind:'configured',layer_id:'old'}],nodes:[{kind:'group',id:'g',title:'G',filter:{op:'eq',column:'x',value:1},children:[{kind:'layer',id:'a',title:'A',source_id:'src',style,visible:true,opacity:1,min_zoom:0,max_zoom:20}]}]};
  const l:Layer={id:'a',title:'A',kind:'vector',style,override:{...style,width:5},visible:false,opacity:.2,min_zoom:0,max_zoom:20};
  const next=mergeProjectLayers(d,[l]);
  expect(next.sources).toEqual(d.sources);
  expect(next.nodes[0]).toMatchObject({filter:{op:'eq',column:'x',value:1},children:[{source_id:'src',style:{width:5},visible:false,opacity:.2}]});
  expect(projectTree(next.nodes)).toMatchObject([{kind:'group',children:[{kind:'layer',layer_id:'a'}]}]);
  expect(tileUrl(l,'auto',false,'/api/projects/one')).toContain('/api/projects/one/tiles/a/');
  expect(tileUrl(l,'auto',false,'/api/projects/two')).toContain('/api/projects/two/tiles/a/');
 });
 it('binds only the selected active project leaf and keeps inherited filter provenance',()=>{
  const base:Layer={id:'same',title:'Leaf',kind:'postgis',style,override:null,visible:true,opacity:1,min_zoom:0,max_zoom:22,source_id:'city',table_id:'roads'};
  const groupFilter={op:'eq',column:'id',value:'group'},leafFilter={op:'ne',column:'id',value:'leaf'};
  const d:ProjectDraft={title:'p',sources:[{id:'alias',kind:'catalog',source_id:'city',table_id:'roads'}],nodes:[{kind:'group',id:'g',title:'Group',filter:groupFilter,children:[{kind:'group',id:'nested',title:'Nested',children:[{kind:'layer',id:'same',title:'Leaf',source_id:'alias',filter:leafFilter,style,visible:true,opacity:1,min_zoom:0,max_zoom:22}]}]}]};
  expect(projectMetadataRef(d,base)).toEqual({source_id:'city',table_id:'roads',filters:[{title:'Group',filter:groupFilter},{title:'Leaf',filter:leafFilter}],configured:false});
  expect(projectMetadataRef(d,{...base,table_id:'other'})).toBeNull();
  expect(projectMetadataRef(d,{...base,id:'other'})).toBeNull();
  expect(projectMetadataRef(d,{...base,source_id:undefined})).toBeNull();
  expect(projectMetadataRef(null,base)).toBeNull();
  expect(projectMetadataRef({...d,sources:[{id:'alias',kind:'asset',path:'data/local.geojson'}]},base)).toBeNull();
  expect(projectMetadataRef({...d,sources:[{id:'alias',kind:'configured',layer_id:'operator'}]},base)?.configured).toBe(true);
 });

 it('keeps paint-order edits among sibling subtrees without reparenting or moving empty nodes',()=>{
  const s={fill:[0,0,0,1],stroke:[0,0,0,0],point:[0,0,0,0],width:0,radius:0,generalize:false} as NonNullable<Layer['style']>;
  const f={op:'eq',column:'id',value:'group'};
  const leaf=(id:string,visible=true):ProjectNode=>({kind:'layer',id,title:id,source_id:'src',style:s,visible,opacity:1,min_zoom:0,max_zoom:22});
  const a1=leaf('a1'),a2=leaf('a2'),b1=leaf('b1'),hidden=leaf('hidden',false);
  const a:ProjectNode={kind:'group',id:'a',title:'A',filter:f,children:[a1,a2]},empty:ProjectNode={kind:'group',id:'empty',title:'Empty',children:[]},b:ProjectNode={kind:'group',id:'b',title:'B',children:[b1,hidden]};
  const draft:ProjectDraft={title:'p',sources:[{id:'src',kind:'configured',layer_id:'base'}],nodes:[a,empty,b]};
  const layers=['a1','a2','b1','hidden'].map(id=>({id,title:id,kind:'geojson',style:s,override:null,visible:id!=='hidden',opacity:1,min_zoom:0,max_zoom:22} as Layer));
  expect(moveProjectLayer(draft,layers,'a2',1)).toBe(layers);
  const reordered=moveProjectLayer(draft,layers,'a2',-1);expect(reordered.map(l=>l.id)).toEqual(['a2','a1','b1','hidden']);
  const merged=mergeProjectLayers(draft,reordered);expect(merged.nodes.map(n=>n.id)).toEqual(['a','empty','b']);expect(merged.nodes[0]).toMatchObject({filter:f,children:[{id:'a2'},{id:'a1'}]});
  expect(projectOrder(merged.nodes)).toEqual(['a2','a1','b1','hidden']);expect(merged.nodes[2]).toMatchObject({children:[{id:'b1'},{id:'hidden',visible:false}]});
  expect(moveProjectSibling(merged.nodes,'a2',-1)).toBe(merged.nodes);
  const movedGroup=moveProjectSibling(moveProjectSibling(merged.nodes,'a',1),'a',1);
  expect(movedGroup.map(n=>n.id)).toEqual(['empty','b','a']);expect(projectOrder(movedGroup)).toEqual(['b1','hidden','a2','a1']);
  expect(moveProjectSibling(movedGroup,'a',1)).toBe(movedGroup);
  expect(movedGroup[2]).toMatchObject({filter:f,children:[{id:'a2'},{id:'a1'}]});
  const mixed:ProjectDraft={...draft,nodes:[leaf('root'),empty,a]};
  const mixedLayers=[{...layers[0],id:'root'},...layers.slice(0,2)];
  const mixedMoved=moveProjectLayer(mixed,mixedLayers,'root',1);expect(mixedMoved.map(l=>l.id)).toEqual(['a1','a2','root']);expect(mergeProjectLayers(mixed,mixedMoved).nodes.map(n=>n.id)).toEqual(['a','empty','root']);
 });

});
