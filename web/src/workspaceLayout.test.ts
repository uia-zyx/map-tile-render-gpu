import {describe,it,expect} from 'vitest';
import {readDockLayout,resizeDock,effectiveDockWidths,DOCK_DEFAULT,DOCK_LIMITS,MAP_MIN,DIVIDER,zoomTrack} from './workspaceLayout';
describe('responsive workspace layout',()=>{
 it('clamps a corrupted saved layout and preserves independent collapse flags',()=>{
  expect(readDockLayout('bad')).toEqual(DOCK_DEFAULT);
  expect(readDockLayout('{"left":-2,"right":9000,"leftOpen":false}')).toEqual({left:DOCK_LIMITS.left.min,right:DOCK_LIMITS.right.max,leftOpen:false,rightOpen:true});
 });
 it('keeps at least 280 map pixels at desktop widths, including narrow windows and both max panels',()=>{
  for(const w of [851,900,1024,1440,1920])for(const leftOpen of [true,false])for(const rightOpen of [true,false]){
   const l={left:440,right:520,leftOpen,rightOpen},e=effectiveDockWidths(l,w);
   expect(w-e.left-e.right-DIVIDER*(Number(leftOpen)+Number(rightOpen))).toBeGreaterThanOrEqual(MAP_MIN);
   expect(e.left===0).toBe(!leftOpen);expect(e.right===0).toBe(!rightOpen);
  }
  expect(resizeDock(DOCK_DEFAULT,1440,'left',10000).left).toBe(DOCK_LIMITS.left.max);
  expect(resizeDock(DOCK_DEFAULT,900,'right',10000).right).toBeLessThan(DOCK_LIMITS.right.max);
 });
 it('uses inclusive zoom ranges with a marker even at z22',()=>{
  expect(zoomTrack(22,22,22).marker).toBeLessThan(100);expect(zoomTrack(2,5,6).visible).toBe(false);expect(zoomTrack(0,22,10).width).toBe(100);
 });
});
