import {describe,it,expect} from 'vitest';
import type {Layer} from './types';
import {tileScaleDenominator} from './domain';
import {sharedSelection,compositeBody,compositeIsDraft,rasterMapStyle,vectorMapStyle,compositeTileUrl,applyWmsShared,possibleSharedOverlay,sharedLayerLimit,roadNetworkGroups} from './sharedComposite';
const layer=(id:string):Layer=>({id,title:id,kind:'geojson',opacity:1,serverOpacity:1,visible:true,min_zoom:0,max_zoom:22,style:null,override:null});
describe('shared composition',()=>{
 it('preserves paint order and explicit priority, uses scoped XYZ and same WMS order',()=>{
  const c=sharedSelection([layer('roads'),layer('names')],{roads:9},6).config!;
  expect(c).toEqual({layers:['roads','names'],priorities:[9,1],buffer:6});
  const url=compositeTileUrl(c,'cpu','/api/projects/regional');
  expect(url.startsWith('/api/projects/regional/composite/{z}/{x}/{y}.png?')).toBe(true);
  expect(new URLSearchParams(url.split('?')[1]).get('priorities')).toBe('9,1');
  const q=new URLSearchParams();applyWmsShared(q,c);
  expect(q.get('DECLUTTER')).toBe('shared');expect(q.get('PRIORITIES')).toBe('9,1');
 });
 it('uses advertised 32 source layers, keeps old 8 fallback and filters base priority controls',()=>{
  const all=Array.from({length:19},(_,i)=>layer(String(i)));
  expect(sharedSelection(all,{},4).config).toBeNull();
  expect(sharedSelection(all,{18:100},4,32).config?.priorities.at(-1)).toBe(100);
  expect(sharedSelection(Array.from({length:33},(_,i)=>layer(String(i))),{},4,32).config).toBeNull();
  expect(sharedLayerLimit(10000)).toBe(32);expect(sharedLayerLimit(NaN)).toBe(8);
  const style={fill:[0,0,0,0],stroke:[0,0,0,0],point:[0,0,0,1],radius:3,width:0,generalize:false} as const;
  const precise={...style,fill:[...style.fill],stroke:[...style.stroke],point:[...style.point]} as NonNullable<Layer['style']>;
  expect(possibleSharedOverlay({...layer('line'),style:precise,geometry_type:'LineString'})).toBe(false);
  expect(possibleSharedOverlay({...layer('point'),style:precise,geometry_type:'Point'})).toBe(true);
 });
 it('will not silently ignore style/opacity edits or too many layers',()=>{
  expect(sharedSelection([{...layer('a'),opacity:.5}],{},4).config).toBeNull();
  expect(sharedSelection([layer('a')],{},33).config).toBeNull();
  expect(sharedSelection(Array.from({length:9},(_,i)=>layer(String(i))),{},4).config).toBeNull();
  expect(sharedSelection([layer('a'),{...layer('b'),visible:false}],{},4).config?.layers).toEqual(['a']);
 });
 it('makes a single POST for draft opacity and vector style instead of falling back',()=>{
  const base=layer('roads'),style={fill:[.1,.2,.3,1],stroke:[0,0,0,1],point:[0,0,0,1],width:1,radius:2,generalize:false} as NonNullable<Layer['style']>;
  const c=sharedSelection([{...layer('photo'),kind:'raster',opacity:.25},{...layer('dem'),kind:'hillshade'},{...base,override:style}],{},4,32,128).config!;
  expect(c.layers).toEqual(['photo','dem','roads']);expect(compositeIsDraft(c)).toBe(true);
  expect(compositeTileUrl(c,'cpu','/api/projects/regional')).toBe('/api/projects/regional/composite/{z}/{x}/{y}.png');
  expect(JSON.parse(compositeBody(c,'cpu')!)).toEqual({layers:[{id:'photo',opacity:.25},{id:'dem'},{id:'roads',style}],buffer:4,priorities:[0,1,2],renderer:'cpu'});
 });
 it('draft layer blending is a single uncached server preview, not exported as saved state',()=>{
  const base={...layer('shade'),kind:'hillshade',blend_mode:'overlay' as const,serverBlendMode:'multiply' as const};
  expect(sharedSelection([base],{},4,32).config).toBeNull();
  const c=sharedSelection([layer('photo'),base],{},4,32,128).config!;
  expect(compositeIsDraft(c)).toBe(true);
  expect(JSON.parse(compositeBody(c,'cpu')!)).toEqual({layers:[{id:'photo'},{id:'shade',blend_mode:'overlay'}],priorities:[0,1],buffer:4,renderer:'cpu'});
  const saved=sharedSelection([{...base,serverBlendMode:'overlay'}],{},4,32,128).config!;
  expect(compositeIsDraft(saved)).toBe(false);expect(compositeBody(saved,'cpu')).toBeUndefined();
 });
 it('supports all 128 configured leaves; large saved maps still use a cacheable POST',()=>{
  const many=Array.from({length:128},(_,i)=>layer(String(i)));
  const c=sharedSelection(many,{},4,32,128).config!;
  expect(c.layers).toHaveLength(128);expect(compositeIsDraft(c)).toBe(false);expect(c.preview).toHaveLength(128);
  expect(sharedSelection([...many,layer('overflow')],{},4,32,128).config).toBeNull();
 });
 it('exports separate ordered raster sources in a MapLibre style, not invented MVT',()=>{
  const style=rasterMapStyle([{...layer('photo'),kind:'raster',opacity:.5},{...layer('dem'),kind:'hillshade'},layer('roads'),{...layer('hidden'),visible:false}],'cpu','/api/projects/m','http://localhost:8080');
  expect(style.version).toBe(8);expect(style.layers.map(l=>l.id)).toEqual(['photo','dem','roads']);expect(style.layers[0].paint['raster-opacity']).toBe(.5);expect(style.sources.roads.type).toBe('raster');expect(style.sources.roads.tiles[0]).toBe('http://localhost:8080/api/projects/m/tiles/roads/{z}/{x}/{y}.png?renderer=cpu');
 });
 it('exports true vector sources only for server-eligible layers, preserving PNG terrain/advanced layers',()=>{
  const base={...layer('basic'),mvtEligible:true,min_zoom:14,style:{fill:[1,0,0,.5],stroke:[0,0,0,1],point:[0,0,1,1],width:2,radius:3,generalize:false}} as Layer;
  const masked={...layer('masked'),mvtEligible:false,style:base.style};
  const dem={...layer('dem'),kind:'hillshade',mvtEligible:false};
  const style=vectorMapStyle([dem,base,masked],'cpu','/api/projects/m','http://localhost:8080','© OpenStreetMap contributors');
  expect(style.sources.basic).toEqual({type:'vector',tiles:['http://localhost:8080/api/projects/m/mvt/basic/{z}/{x}/{y}.pbf'],minzoom:14,maxzoom:22,scheme:'xyz',attribution:'© OpenStreetMap contributors'});
  expect(style.sources.masked).toMatchObject({type:'raster'});
  expect(style.sources.dem).toMatchObject({type:'raster',attribution:'© OpenStreetMap contributors'});
  expect(style.layers.map(l=>l.id)).toEqual(['dem','basic:fill','basic:line','basic:circle','masked']);
  expect(style.layers[1]).toMatchObject({'source-layer':'data',type:'fill',minzoom:14,paint:{'fill-color':'#ff0000','fill-opacity':.5}});
  expect(style.metadata['map-tile-studio:raster-fallback']).toEqual(['masked']);
 });
 it('bounds external MVT and PNG source and style zoom to effective denominators, omitting impossible intervals',()=>{
  const bounded={...layer('bounded'),min_scale_denominator:tileScaleDenominator(14),max_scale_denominator:tileScaleDenominator(11)};
  const vector={...bounded,mvtEligible:true,style:{fill:[1,0,0,1],stroke:[0,0,0,1],point:[0,0,1,1],width:1,radius:2,generalize:false}} as Layer;
  const impossible={...bounded,id:'impossible',min_scale_denominator:tileScaleDenominator(11)};
  const mixed=vectorMapStyle([vector,impossible],'cpu','/api/projects/m','http://localhost:8080');
  expect(mixed.sources.bounded).toMatchObject({type:'vector',minzoom:11,maxzoom:13});
  expect(mixed.layers.every(l=>l.minzoom===11&&l.maxzoom===14)).toBe(true);
  expect(mixed.sources).not.toHaveProperty('impossible');
  const png=rasterMapStyle([bounded,impossible],'cpu','','http://localhost:8080');
  expect(png.sources.bounded).toMatchObject({minzoom:11,maxzoom:13});
  expect(png.layers[0]).toMatchObject({minzoom:11,maxzoom:14});
  expect(png.sources).not.toHaveProperty('impossible');
 });
 it('groups only adjacent saved opaque road layers and preserves intervening layers',()=>{
 const road=(id:string)=>({...layer(id),style:{fill:[0,0,0,0],stroke:[0,0,0,1],point:[0,0,0,0],width:1,radius:0,generalize:false,road_attributes:true}} as Layer);
 const a=road('a'),b=road('b'),c=road('c');
 expect(roadNetworkGroups([a,b,layer('water'),c]).map(x=>x.id)).toEqual(['@roads:a,b','water','c']);
 expect(roadNetworkGroups([a,{...b,override:b.style},c]).map(x=>x.id)).toEqual(['a','b','c']);
 const rail={...road('rail'),style:{...road('rail').style!,road_attributes:false,line_grade:true}};
 expect(roadNetworkGroups([a,rail,c]).map(x=>x.id)).toEqual(['@roads:a,rail,c']);
 expect(roadNetworkGroups([a,{...rail,opacity:.5},c]).map(x=>x.id)).toEqual(['a','rail','c']);
 });
});
