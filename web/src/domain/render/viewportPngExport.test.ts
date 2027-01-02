import {describe,it,expect,vi} from 'vitest';
import {planViewportPng,exportViewportPng,assertTilePng} from './viewportPngExport';
const selection={z:2,west:-90,east:0,south:0,north:66.51326044311186,lon:-45,lat:40};
const png=(size=256)=>{const a=new Uint8Array(24);a.set([137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82]);const v=new DataView(a.buffer);v.setUint32(16,size);v.setUint32(20,size);return new Blob([a],{type:'image/png'});};
describe('viewport PNG',()=>{
 it('excludes adjacent tiles touching only a viewport edge',()=>expect(planViewportPng(selection,false)).toEqual({z:2,width:256,height:256,tiles:[{x:1,y:1,column:0,row:0}]}));
 it('joins both sides of the antimeridian in geographic left-to-right order',()=>{
  const plan=planViewportPng({...selection,west:179,east:-179},false);
  expect(plan.tiles.map(t=>[t.x,t.y,t.column,t.row])).toEqual([[3,1,0,0],[0,1,1,0]]);
  expect(planViewportPng({...selection,west:179,east:181},false)).toEqual(plan);
 });
 it('wraps center at longitude 180 and clips only beyond Mercator poles',()=>{
  expect(planViewportPng({...selection,lon:180,lat:-90},true).tiles[0]).toEqual({x:0,y:3,column:0,row:0});
  expect(planViewportPng({...selection,north:90,south:66.51326044311186},false).tiles[0].y).toBe(0);
 });
 it('rejects too-large group before allocating canvas instead of dropping tiles',()=>expect(()=>planViewportPng({...selection,z:22,west:-180,east:180},false)).toThrow('PNG слишком велик'));
 it('rejects malformed or wrong-size PNG',async()=>{
  await expect(assertTilePng(new Blob(['not a png']))).rejects.toThrow('некорректный');
  await expect(assertTilePng(png(512))).rejects.toThrow('размера');
 });
 it('returns the original blob for single tile',async()=>{
  const blob=png(),progress=vi.fn();
  expect(await exportViewportPng(planViewportPng(selection,true),async()=>blob,new AbortController(),progress)).toBe(blob);
  expect(progress).toHaveBeenCalledWith(1,1);
 });
 it('aborts sibling requests and does not encode a partial mosaic',async()=>{
  const drawImage=vi.fn(),toBlob=vi.fn();
  const canvas={width:0,height:0,getContext:()=>({drawImage}),toBlob};
  vi.stubGlobal('document',{createElement:()=>canvas});
  const ctrl=new AbortController();
  const load=vi.fn(async(tile,signal)=>{if(tile.column===0)throw Error('missing');return new Promise<Blob>((_,reject)=>{signal.addEventListener('abort',()=>reject(new DOMException('Aborted','AbortError')),{once:true});});});
  try{await expect(exportViewportPng(planViewportPng({...selection,west:179,east:181},false),load,ctrl,vi.fn())).rejects.toThrow('missing');expect(ctrl.signal.aborted).toBe(true);expect(toBlob).not.toHaveBeenCalled();expect(drawImage).not.toHaveBeenCalled();expect(canvas.width).toBe(0);}
  finally{vi.unstubAllGlobals();}
 });
 it('writes every tile at an exact 256-pixel offset independently of completion order',async()=>{
  const drawImage=vi.fn(),result=png(),close=vi.fn();
  vi.stubGlobal('document',{createElement:()=>({width:0,height:0,getContext:()=>({drawImage}),toBlob:(cb:(b:Blob)=>void)=>cb(result)})});vi.stubGlobal('createImageBitmap',async(blob:Blob)=>({blob,close}));
  try{const a=png(),b=png();const plan=planViewportPng({...selection,west:179,east:181},false);
   const produced=await exportViewportPng(plan,async tile=>{if(tile.column===0){await new Promise(r=>setTimeout(r,20));return a;}return b;},new AbortController(),vi.fn());
   expect(produced).toBe(result);expect(drawImage.mock.calls.map(([bitmap,x,y])=>[bitmap.blob,x,y])).toEqual([[b,256,0],[a,0,0]]);expect(close).toHaveBeenCalledTimes(2);
  }finally{vi.unstubAllGlobals();}
 });
});
