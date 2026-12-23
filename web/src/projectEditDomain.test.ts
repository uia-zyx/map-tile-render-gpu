import {describe,it,expect} from 'vitest';
import {addNode,defaultStyle,flatNodes,moveNode,nodeBinding,stripUnscopedAssets,validateProjectTree} from './projectEditDomain';
import type {ProjectDraft,ProjectNode} from './types';
describe('project structure',()=>{
 const leaf:ProjectNode={kind:'layer',id:'road',title:'Дороги',source_id:'roads',style:defaultStyle(),visible:true,opacity:1,min_zoom:0,max_zoom:22};
 const group:ProjectNode={kind:'group',id:'transport',title:'Транспорт',children:[{kind:'group',id:'sub',title:'Подгруппа',children:[leaf]}]};
 const draft:ProjectDraft={title:'Карта',sources:[{id:'roads',kind:'catalog',source_id:'public-gis',table_id:'roads'}],nodes:[group]};
 it('preserves hierarchy, prevents cycles and validates typed filter scope',()=>{
  expect(moveNode(draft.nodes,'transport','sub')).toEqual(draft.nodes);
  expect(flatNodes(moveNode(draft.nodes,'road',null)).find(f=>f.node.id==='road')?.parent).toBeNull();
  expect(nodeBinding(group,draft,null)).toEqual({source_id:'public-gis',table_id:'roads'});
  const bad={...draft,nodes:addNode(draft.nodes,'sub',{...leaf,id:'local',source_id:'missing'})};
  expect(validateProjectTree(bad,null)).toContain('отсутствующий');
  expect(validateProjectTree(draft,null)).toBeNull();
  const safe=stripUnscopedAssets({...defaultStyle(),pattern:{asset_id:'a'.repeat(64),size:18,gap:5,angle:0,opacity:1},point_asset:{asset_id:'b'.repeat(64),size:16,unit:'px',dpi:96,anchor:'center',angle:0,opacity:1}});
  expect(safe).not.toHaveProperty('pattern');expect(safe).not.toHaveProperty('point_asset');
 });
});
