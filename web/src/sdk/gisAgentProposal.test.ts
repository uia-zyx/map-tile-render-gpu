import {describe,it,expect} from 'vitest';
import {validatedAgentProposals,applyAgentStylePatch} from './gisAgent';
import {mergeBasicStyle,normalizeStyle} from '../domain';
const basic={fill:[.1,.2,.3,1],stroke:[0,0,0,1],point:[1,0,0,1],width:2,radius:4,generalize:false};
const row={layer_id:'a',style:basic,visible:null,opacity:.8};
describe('GIS agent review-only proposals',()=>{
 it('accepts only scoped complete preview proposals, preserves advanced style when merged',()=>{
  const [p]=validatedAgentProposals([row],['a'],true,true);
  expect(p.layer_id).toBe('a');
  const current=normalizeStyle({...basic,label:{field:'name',placement:'auto',size:14,color:[0,0,0,1],halo:[1,1,1,1],halo_width:1,suffix:'',repeat_distance:0,min_zoom:0,max_zoom:22}})!;
  expect(mergeBasicStyle(current,p.style!).label).toEqual(current.label);
  for(const [rows,ids,complete,preview] of [
    [[row],['x'],true,true],[[row,row],['a','b'],true,true],[[row],['a'],false,true],[[row],['a'],true,false],
    [[{...row,opacity:1.5}],['a'],true,true],[[{...row,style:{...basic,unknown:true}}],['a'],true,true],
    [[{...row,style:null,visible:null,opacity:null}],['a'],true,true]
  ] as [unknown,string[],boolean,boolean][]){expect(()=>validatedAgentProposals(rows,ids,complete,preview)).toThrow();}
  expect(validatedAgentProposals(undefined,[],true,undefined)).toEqual([]);
 });
});

describe('typed style patch draft and stale guards',()=>{
 it('changes only explicit canonical fields, preserves unrelated fields and refuses stale nested values',()=>{
  const current=normalizeStyle({...basic,label:{field:'name',placement:'auto',size:14,color:[0,0,0,1],halo:[1,1,1,1],halo_width:1,suffix:'',repeat_distance:0,min_zoom:0,max_zoom:22},point_outline:{color:[1,1,1,1],width:1}})!;
  const label={...current.label!,size:20};
  const row={layer_id:'a',mode:'style_patch',style:null,style_patch:{label},base_style_fields:{label:current.label},visible:null,opacity:null};
  const [p]=validatedAgentProposals([row],['a'],true,true);
  const updated=applyAgentStylePatch(current,p.style_patch,p.base_style_fields);
  expect(updated.label).toEqual(label);expect(updated.point_outline).toEqual(current.point_outline);
  expect(updated.point).toEqual(current.point);
  expect(()=>applyAgentStylePatch({...current,label:{...current.label!,size:16}},p.style_patch,p.base_style_fields)).toThrow();
  expect(()=>applyAgentStylePatch(current,{unknown:true},{unknown:null})).toThrow();
  const removed=applyAgentStylePatch(current,{point_outline:null},{point_outline:current.point_outline});
  expect(removed.point_outline).toBeUndefined();expect(removed.label).toEqual(current.label);
  expect(()=>validatedAgentProposals([{...row,base_style_fields:{}}],['a'],true,true)).toThrow();
 });
});
