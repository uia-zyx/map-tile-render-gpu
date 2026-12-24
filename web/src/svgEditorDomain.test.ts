import {describe,it,expect} from 'vitest';
import {MAX_HISTORY,MAX_PATH_POINTS,MAX_SHAPES,MAX_SVG_BYTES,MAX_TOTAL_POINTS,INITIAL_STYLE,bounds,center,makeShape,normalizeShape,normalizeDocument,translateShape,resizeShape,rotateShape,reorder,createHistory,commitHistory,undoHistory,redoHistory,shapeAttributes,shapesSvg,parseEditableSvg} from './svgEditorDomain';
import type {Shape,Point} from './svgEditorDomain';
const circle=makeShape('circle',1,[[10,15],[20,22]],INITIAL_STYLE)!;
const rect=makeShape('rect',2,[[3,4],[25,28]],{stroke:'#102030',fill:'#abcdef',width:2.5})!;
describe('native editable SVG domain',()=>{
 it('creates a true circle from a dragged rectangle without oversized radius',()=>{
  expect(circle.kind).toBe('ellipse');expect(bounds(circle)).toMatchObject({w:10,h:10});
  expect(shapeAttributes(circle)).toMatchObject({cx:15,cy:20,rx:5,ry:5});
  const edge=makeShape('circle',3,[[62,60],[64,64]],INITIAL_STYLE)!;
  expect(bounds(edge)).toMatchObject({w:2,h:2,x1:64});
 });
 it('keeps moved geometry bounded and resizes around the center',()=>{
  const moved=translateShape(rect,200,200);expect(bounds(moved)).toMatchObject({x1:64,y1:64,w:22,h:24});
  const resized=resizeShape(rect,10,12);expect(center(resized)).toEqual(center(rect));expect(bounds(resized)).toMatchObject({w:10,h:12});
  expect(rotateShape(resized,-90).angle).toBe(270);
  expect(shapeAttributes(rotateShape(resized,90)).transform).toBe('rotate(90 14 16)');
 });
 it('preserves independent fill and stroke and serializes only the strict safe shape subset',()=>{
  const svg=shapesSvg([rotateShape(rect,20),circle]);
  expect(svg).toContain('<rect stroke="#102030" fill="#abcdef" stroke-width="2.5"');expect(svg).toContain('transform="rotate(20 14 16)"');
  expect(svg).toContain('<ellipse');expect(svg).not.toContain('style=');expect(svg).not.toContain('href');
  expect(()=>shapesSvg([{...rect,fill:'url(https://example.test/a)'}])).toThrow();
  expect(()=>shapesSvg([{...rect,stroke:'" onclick="alert(1)'}])).toThrow();
  const half=makeShape('ellipse',3,[[.01,2],[9.98,15.03]],INITIAL_STYLE)!;
  // Half-pixel arithmetic retains the third decimal for exact XML import geometry.
  expect(shapeAttributes(half)).toMatchObject({cx:4.995,rx:4.985,cy:8.515,ry:6.515});
 });
 it('does not silently accept invalid or oversize shape data',()=>{
  expect(normalizeShape({...rect,points:[[3,4],[90,28]]})).toBeNull();
  expect(normalizeShape({...rect,width:1e9})).toBeNull();
  expect(normalizeDocument([rect,rect])).toBeNull();
  expect(normalizeDocument(Array.from({length:MAX_SHAPES+1},(_,i)=>({...rect,id:i+1})))).toBeNull();
  const points:Point[]=Array.from({length:MAX_PATH_POINTS},(_,i)=>[i%63,Math.floor(i/63)+10]);
  const path=makeShape('path',1,points,INITIAL_STYLE)!;
  expect(normalizeShape({...path,points:[...points,[1,1]]})).toBeNull();
  const maxPaths=Math.floor(MAX_TOTAL_POINTS/MAX_PATH_POINTS),doc=Array.from({length:maxPaths},(_,i)=>({...path,id:i+1}));
  expect(new TextEncoder().encode(shapesSvg(doc)).length).toBeLessThan(MAX_SVG_BYTES);
  expect(normalizeDocument([...doc,{...path,id:maxPaths+1}])).toBeNull();
 });
 it('reorders layers without changing geometry and offers bounded immutable undo and redo',()=>{
  expect(reorder([circle,rect],circle.id,1)).toEqual([rect,circle]);
  expect(reorder([circle,rect],rect.id,1)).toEqual([circle,rect]);
  let h=createHistory([circle]);
  h=commitHistory(h,[circle,rect]);h=undoHistory(h);expect(h.present).toEqual([circle]);expect(redoHistory(h).present).toEqual([circle,rect]);
  h=commitHistory(h,[rotateShape(circle,20)]);expect(h.future).toEqual([]);
  for(let i=0;i<MAX_HISTORY+7;i++)h=commitHistory(h,[rotateShape(circle,i+1)]);
  expect(h.past).toHaveLength(MAX_HISTORY);
  expect(commitHistory(h,[{...circle,width:999}])).toBe(h);
 });
 it('rejects XML entities, declarations and oversized editable import before any parsing',()=>{
  expect(()=>parseEditableSvg('<!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/passwd">]><svg>&x;</svg>')).toThrow();
  expect(()=>parseEditableSvg('<?xml version="1.0"?><svg/>')).toThrow();
  expect(()=>parseEditableSvg('x'.repeat(MAX_SVG_BYTES+1))).toThrow();
 });
});
