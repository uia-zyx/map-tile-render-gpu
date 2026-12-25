import {describe,it,expect} from 'vitest';
import {MAX_HISTORY,MAX_PATH_POINTS,MAX_SHAPES,MAX_SVG_BYTES,MAX_TOTAL_POINTS,INITIAL_STYLE,bounds,center,makeShape,normalizeShape,normalizeDocument,translateShape,resizeShape,rotateShape,reorder,createHistory,commitHistory,undoHistory,redoHistory,shapeAttributes,shapesSvg,parseEditableSvg,hasVertices,vertexPosition,moveVertex,insertVertex,removeVertex} from './svgEditorDomain';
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

describe('vertex editing',()=>{
 const path=makeShape('path',1,[[16,24],[25,39],[46,30]],INITIAL_STYLE,37)!;
 const near=(a:Point,b:Point)=>expect(Math.hypot(a[0]-b[0],a[1]-b[1])).toBeLessThan(.03);
 it('moves a rotated endpoint in visible coordinates without shifting untouched vertices',()=>{
  const edited=moveVertex(path,0,[8,29])!;
  expect(edited.angle).toBe(37);near(vertexPosition(edited,0),[8,29]);
  near(vertexPosition(edited,1),vertexPosition(path,1));near(vertexPosition(edited,2),vertexPosition(path,2));
  expect(edited.points).not.toEqual(path.points);expect(path.points[0]).toEqual([16,24]);
  expect(moveVertex(path,0,[1000,1000])).toBeNull();
  expect(moveVertex(path,0,[NaN,29])).toBeNull();
  expect(moveVertex(path,-1,[10,20])).toBeNull();
  expect(moveVertex(path,1.5,[10,20])).toBeNull();
 });
 it('edits line endpoints but does not insert or remove line vertices',()=>{
  const line=makeShape('line',3,[[10,20],[30,40]],INITIAL_STYLE,90)!;
  const edited=moveVertex(line,1,[5,50])!;
  near(vertexPosition(edited,0),vertexPosition(line,0));near(vertexPosition(edited,1),[5,50]);
  expect(edited.kind).toBe('line');expect(edited.points).toHaveLength(2);
  expect(hasVertices(line)).toBe(true);expect(hasVertices(rect)).toBe(false);
  expect(moveVertex(rect,0,[5,5])).toBeNull();
  expect(insertVertex(line,0)).toBeNull();expect(removeVertex(line,0)).toBeNull();
 });
 it('splits the right segment of open and closed paths and preserves geometry',()=>{
  const split=insertVertex(path,1)!;
  expect(split.index).toBe(2);expect(split.shape.points).toHaveLength(4);
  const a=vertexPosition(path,1),b=vertexPosition(path,2);
  near(vertexPosition(split.shape,2),[(a[0]+b[0])/2,(a[1]+b[1])/2]);
  near(vertexPosition(split.shape,1),a);near(vertexPosition(split.shape,3),b);
  const restored=removeVertex(split.shape,split.index)!;
  expect(restored).toEqual(path);
  const atLast=insertVertex(path,2)!;
  expect(atLast.index).toBe(2);expect(atLast.shape).toEqual(split.shape);
  const polygon=makeShape('path',2,[[14,18],[45,20],[34,47]],{...INITIAL_STYLE,fill:'#abcd12'},20)!;
  const closed=insertVertex(polygon,2)!;
  expect(closed.index).toBe(3);
  const p=vertexPosition(polygon,2),q=vertexPosition(polygon,0);
  near(vertexPosition(closed.shape,3),[(p[0]+q[0])/2,(p[1]+q[1])/2]);
  expect(removeVertex(polygon,1)).toBeNull();
  expect(removeVertex(closed.shape,3)).toEqual(polygon);
  const minimum=makeShape('path',4,[[10,10],[30,30]],INITIAL_STYLE)!;
  expect(removeVertex(minimum,0)).toBeNull();
  const degenerate=makeShape('path',5,[[10,10],[10,10],[30,30]],INITIAL_STYLE)!;
  expect(insertVertex(degenerate,0)).toBeNull();
  expect(removeVertex(degenerate,2)).toBeNull();
 });
 it('preserves unaffected vertices when removing an extremal rotated point',()=>{
  const removed=removeVertex(path,0)!;
  near(vertexPosition(removed,0),vertexPosition(path,1));near(vertexPosition(removed,1),vertexPosition(path,2));
 });
 it('preserves limits, one committed gesture in history, and safe serialization',()=>{
  const max=makeShape('path',1,Array.from({length:MAX_PATH_POINTS},(_,i)=>[i%60,10+Math.floor(i/60)]),INITIAL_STYLE)!;
  expect(insertVertex(max,0)).toBeNull();
  const newPath=moveVertex(path,0,[8,29])!;
  const h=commitHistory(createHistory([path]),[newPath]);
  expect(h.past).toHaveLength(1);expect(undoHistory(h).present).toEqual([path]);expect(redoHistory(undoHistory(h)).present).toEqual([newPath]);
  const svg=shapesSvg([newPath]);
  expect(svg).toContain('<path');expect(svg).toMatch(/d="M[\d.]+ [\d.]+ L[\d.]+ [\d.]+ L[\d.]+ [\d.]+"/);
  expect(svg).not.toContain('style=');expect(svg).not.toContain('href');
  expect(()=>shapesSvg([{...newPath,stroke:'" onload="alert(1)'}])).toThrow();
 });
});
