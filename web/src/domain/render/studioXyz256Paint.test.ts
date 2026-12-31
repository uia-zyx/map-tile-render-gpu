import {describe,it,expect} from 'vitest';
import type {StyleSpecification,LineLayerSpecification} from 'maplibre-gl';
import {studioXyz256Paint} from './studioXyz256Paint';
const url=(template:string,tileSize=256)=>'data:application/json,'+encodeURIComponent(JSON.stringify({tilejson:'3.0.0',scheme:'xyz',tileSize,tiles:[template]}));
const template='https://studio.example/api/projects/topo/tegola/tiles/{z}/{x}/{y}.pbf?map=id&rev=1';
const width=['interpolate',['linear'],['zoom'],-1,4,13,6,21,8] as const;
function fixture():StyleSpecification{return {version:8,metadata:{'rustmap:xyz-tile-size':256},sources:{'map-data':{type:'vector',url:url(template)},'rms-tile-7':{type:'vector',url:url('rms-tile://7/{z}/{x}/{y}')},external:{type:'vector',url:url('https://other.example/tiles/{z}/{x}/{y}.pbf')},normal:{type:'vector',url:url('https://other.example/tiles/{z}/{x}/{y}.pbf',512)},draw:{type:'geojson',data:{type:'FeatureCollection',features:[]}},png:{type:'raster',tiles:['https://studio.example/tiles/{z}/{x}/{y}.png'],tileSize:256}},layers:[
 {id:'casing',type:'line',source:'map-data','source-layer':'roads',paint:{'line-width':15,'line-color':'#00f'}},
 {id:'stroke',type:'line',source:'map-data','source-layer':'roads',filter:['==',['get','kind'],'road'],layout:{'line-cap':'round'},paint:{'line-width':width as unknown as NonNullable<LineLayerSpecification['paint']>['line-width'],'line-color':'#0ff','line-dasharray':[4,3],'line-opacity':.8}},
 {id:'local',type:'line',source:'rms-tile-7','source-layer':'data',paint:{'line-width':4}},
 {id:'external',type:'line',source:'external','source-layer':'roads',paint:{'line-width':6}},
 {id:'normal',type:'line',source:'normal','source-layer':'roads',paint:{'line-width':6}},
 {id:'overlay',type:'line',source:'draw',paint:{'line-width':3}},
 {id:'fill',type:'fill',source:'map-data','source-layer':'land',paint:{'fill-color':'#fff'}},
 {id:'circle',type:'circle',source:'map-data','source-layer':'pois',paint:{'circle-radius':8,'circle-stroke-width':3}},
 {id:'label',type:'symbol',source:'map-data','source-layer':'pois',layout:{'text-size':13,'text-field':'name'}},
 {id:'png',type:'raster',source:'png'}]};}
const line=(s:StyleSpecification,i:number)=>(s.layers[i] as LineLayerSpecification).paint!;
describe('Studio pinned MapLibre XYZ256 line paint adapter',()=>{
 it('corrects the active saved Tegola casing and zoom stroke only; preserves source, filter, dash, fill, label and original JSON',()=>{
  const s=fixture(),before=JSON.stringify(s);const p=studioXyz256Paint(s,'6.23.1');
  expect(p.sources).toBe(s.sources);expect(p.metadata).toBe(s.metadata);expect(JSON.stringify(s)).toBe(before);
  expect(line(p,0)['line-width']).toBe(7.5);expect(line(p,1)['line-width']).toEqual(['interpolate',['linear'],['zoom'],-1,2,13,3,21,4]);expect(line(p,2)['line-width']).toBe(4);expect(studioXyz256Paint(s,'6.23.1')).toEqual(p);
  expect({...line(p,1),'line-width':line(s,1)['line-width']}).toEqual(line(s,1));expect({...p.layers[1],paint:s.layers[1].type==='line'?s.layers[1].paint:undefined}).toEqual(s.layers[1]);
  for(let i=2;i<s.layers.length;i++)expect(p.layers[i]).toBe(s.layers[i]);
 });
 it('matches strict, operator preview and aggregate generated map-data URLs; refuses future runtimes and unowned sources',()=>{
  expect(studioXyz256Paint(fixture(),'6.23.2')).toEqual(fixture());
  for(const t of [template,template+'&preview=true','https://studio.example/api/projects/topo/mvt-composite/{z}/{x}/{y}.pbf?layers=road&rev=1']){const s=fixture();s.sources['map-data']={type:'vector',url:url(t)};expect(line(studioXyz256Paint(s,'6.23.1'),0)['line-width']).toBe(7.5);}
  for(const source of [{type:'vector' as const,url:url(template,512)},{type:'vector' as const,url:'https://other.example/tiles.json'},{type:'vector' as const,url:'data:application/json,%broken'},{type:'vector' as const,url:url('https://other.example/tiles/{z}/{x}/{y}.pbf')}]){const s=fixture();s.sources['map-data']=source;expect(line(studioXyz256Paint(s,'6.23.1'),0)['line-width']).toBe(15);}
  const s=fixture();delete s.metadata;expect(line(studioXyz256Paint(s,'6.23.1'),0)['line-width']).toBe(15);
 });
 it('retains a valid camera step including negative zoom and leaves unrecognized feature expressions unchanged',()=>{
  const s=fixture();line(s,0)['line-width']=['step',['zoom'],2,-1,4,13,6];line(s,1)['line-width']=['match',['get','kind'],'road',4,1];
  const p=studioXyz256Paint(s,'6.23.1');expect(line(p,0)['line-width']).toEqual(['step',['zoom'],1,-1,2,13,3]);expect(p.layers[1]).toBe(s.layers[1]);
 });
});
