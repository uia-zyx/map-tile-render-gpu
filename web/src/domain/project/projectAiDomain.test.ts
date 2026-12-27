import {describe,it,expect} from 'vitest';
import {applyProjectProposals,layerFingerprint,validateProjectBatch} from './projectAiDomain';
import type {Layer,Style} from '../types';
const style:Style={fill:[.1,.2,.3,1],stroke:[.2,.3,.4,1],point:[0,0,0,1],width:1,radius:3,generalize:false,point_outline:{color:[1,1,1,1],width:1}};
const layers:Layer[]=[{id:'a',title:'Дороги',kind:'vector',visible:true,opacity:1,min_zoom:0,max_zoom:20,style,override:null},{id:'b',title:'Растр',kind:'raster',visible:true,opacity:1,min_zoom:0,max_zoom:20,style:null,override:null}];
const row={layer_id:'a',style:{...style,width:2},visible:null,opacity:0.5};
const batch={reply:'ok',proposals:[row],coverage:['a','b'],snapshot:'a'.repeat(64),batch_count:1,preview_only:true as const,database_metadata:[{layer_id:'a',available:true}]};
describe('project-wide proposal',()=>{
 it('requires exact coverage and immutable server snapshot',()=>{expect(validateProjectBatch(batch,['a','b'],null,1).proposals.length).toBe(1);expect(()=>validateProjectBatch({...batch,coverage:['a']},['a','b'],null,1)).toThrow();expect(()=>validateProjectBatch(batch,['a','b'],'b'.repeat(64),1)).toThrow();expect(()=>validateProjectBatch({...batch,proposals:[row,row]},['a','b'],null,1)).toThrow()});
 it('includes universal layer blend in project proposal freshness and preserves it when applying',()=>{
  const edited=layers.map(l=>({...l,blend_mode:'multiply' as const}));
  expect(layerFingerprint(edited)).not.toBe(layerFingerprint(layers));
  expect(()=>applyProjectProposals(edited,[row],layerFingerprint(layers))).toThrow();
  expect(applyProjectProposals(edited,[row],layerFingerprint(edited))[0].blend_mode).toBe('multiply');
 });
 it('preserves advanced styling, changes all reviewed proposals at once, and rejects stale/raster changes',()=>{const fingerprint=layerFingerprint(layers);const next=applyProjectProposals(layers,[row,{layer_id:'b',style:null,visible:false,opacity:null}],fingerprint);expect(next[0].override?.point_outline).toEqual(style.point_outline);expect(next[0].override?.width).toBe(2);expect(next[1].visible).toBe(false);expect(layers[1].visible).toBe(true);expect(()=>applyProjectProposals(next,[row],fingerprint)).toThrow();expect(()=>applyProjectProposals(layers,[{...row,layer_id:'b'}],fingerprint)).toThrow()});
});
