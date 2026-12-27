import {describe,it,expect} from 'vitest';
import {defaultLineOptions,normalizeStyle,mergeBasicStyle} from '..';
import {newPolygonFill} from './polygonFillDomain';
import {exportTemplate,importTemplate,templateFromDraft} from './styleTemplateDomain';
import {queryGroupTreeError,validateProjectTree,moveNode,duplicateNode,flatNodes} from '../project/projectEditDomain';
import type {Style,ProjectNode,ProjectDraft,LabelStyle} from '../types';
import type {StyleExpressions} from './styleExpressionDomain';

const base:Style={fill:[.1,.2,.3,1],stroke:[0,0,0,1],point:[0,0,0,1],width:1,radius:5,generalize:false};
const label:LabelStyle={field:'name',extra_lines:[{field:'value',field_format:'number',suffix:' m'}],background:{color:[1,1,1,.75],padding:2},offset_px:[3,-4],size_field:'size',angle_field:'rotation',angle_deg:30,size:14,color:[0,0,0,1],halo:[1,1,1,1],halo_width:1,placement:'point',suffix:'',repeat_distance:256,min_zoom:0,max_zoom:22};
const expressions:StyleExpressions={point:{op:'rules',rules:[{min_zoom:5,max_zoom:20,predicate:{kind:'not',child:{kind:'condition',condition:{input:{kind:'field',field:'hidden'},op:'eq',value:true}}},stop:true,value:[1,0,0,1]}],fallback:[0,0,1,1]}};
const polygon:Style={...base,polygon_fills:[newPolygonFill('linear',base.fill),newPolygonFill('hatch',base.fill)],line_options:{...defaultLineOptions,dash_pattern:{segments:[8,3,2,3],offset:4}}};
const marker:Style={...base,label,symbol:{shape:'circle',anchor:'center',components:[{shape:'square',radius:8,color:[1,0,0,1],offset:[-4,2],angle:20}]}};

describe('combined style stages',()=>{
 it('round-trips the distinct new appearance settings in portable gallery templates',()=>{
  for(const [style,geometry] of [[{...base,expressions,label},'point'],[polygon,'polygon'],[marker,'point']] as const){
   const normalized=normalizeStyle(style);expect(normalized).not.toBeNull();
   const template=templateFromDraft('Portable',style,geometry)!;
   expect(template.style).toEqual(normalized);
   expect(importTemplate(exportTemplate(template)!)).toEqual(template);
   const basic=mergeBasicStyle(normalized!,{...base,width:3});
   for(const key of ['polygon_fills','line_options','symbol','label','expressions'] as const)expect(basic[key]).toEqual(normalized![key]);
  }
 });
 it('keeps conflict guards for mutually exclusive expression, fill, marker and dash modes',()=>{
  expect(normalizeStyle({...polygon,expressions})).toBeNull();
  expect(normalizeStyle({...marker,expressions})).toBeNull();
  expect(normalizeStyle({...polygon,dash:[2,4]})).toBeNull();
  expect(normalizeStyle({...marker,point_outline:{color:[1,1,1,1],width:1}})).toBeNull();
 });
 it('preserves raster appearance separately from the query-bound vector group',()=>{
  const vector:ProjectNode={kind:'layer',id:'vector',title:'Vector',source_id:'roads',style:{...base,expressions},visible:true,opacity:1,min_zoom:0,max_zoom:22};
  const image:ProjectNode={kind:'layer',id:'image',title:'Image',source_id:'raster',style:base,visible:true,opacity:1,min_zoom:0,max_zoom:22,raster_display:{bands:[4,3,2],black:0,white:1000,gamma:1.2}};
  const group:ProjectNode={kind:'group',id:'group',title:'Group',query_source_id:'roads',children:[vector]};
  const draft:ProjectDraft={title:'Combined',sources:[{id:'roads',kind:'catalog',source_id:'db',table_id:'roads'},{id:'raster',kind:'asset',path:'images/photo.tif'}],nodes:[group,image]};
  expect(validateProjectTree(draft,null)).toBeNull();
  expect(queryGroupTreeError([{...group,children:[vector,image]}])).not.toBeNull();
  const moved=moveNode(draft.nodes,'image','group');expect(validateProjectTree({...draft,nodes:moved},null)).not.toBeNull();
  const copied=duplicateNode(draft.nodes,'image')!;
  const clone=flatNodes(copied.nodes).find(e=>e.node.id===copied.id)!.node;
  expect(clone.kind==='layer'&&clone.raster_display).toEqual(image.raster_display);
  expect(validateProjectTree({...draft,nodes:copied.nodes},null)).toBeNull();
 });
});
