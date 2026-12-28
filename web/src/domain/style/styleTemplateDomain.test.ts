import {describe,it,expect,vi} from 'vitest';
import {applyTemplate,builtinTemplates,compatibleTemplate,exportTemplate,importTemplate,templateFromDraft,templateGeometry} from './styleTemplateDomain';
import {batchTemplateNames,importMapLibreTemplates} from './mapLibreTemplateImport';
import {normalizeStyle,readTemplates,saveTemplates,STYLE_KEY} from '..';

describe('portable styling templates',()=>{
 it('offers real native presets and geometry types without project binding',()=>{
  expect(builtinTemplates.length).toBeGreaterThanOrEqual(60);
  expect(new Set(builtinTemplates.map(p=>p.id)).size).toBe(builtinTemplates.length);
  expect(new Set(builtinTemplates.map(p=>p.category)).size).toBe(9);
  for(const p of builtinTemplates){expect(normalizeStyle(p.style)).not.toBeNull();expect(importTemplate(exportTemplate(p)!)).not.toBeNull();expect(compatibleTemplate(p,p.geometry)).toBe(true);}
  expect(templateGeometry('MULTIPOLYGON')).toBe('polygon');
  expect(compatibleTemplate(builtinTemplates[0],'line')).toBe(false);
 });
 it('copies instead of linking, and preserves independent target filters',()=>{
  const p=builtinTemplates[0],current=structuredClone(p.style);
  current.feature_filter={mode:'all',conditions:[{input:{kind:'field',field:'type'},op:'eq',value:'x'}]};
  const next=applyTemplate(builtinTemplates[1],current,true);
  expect(next.feature_filter).toEqual(current.feature_filter);
  next.point[0]=0;expect(builtinTemplates[1].style.point[0]).not.toBe(0);
  expect(current.point).toEqual(p.style.point);
 });
 it('shares portable templates between projects but never copies asset-bound templates',()=>{
  const values=new Map<string,string>();
  vi.stubGlobal('localStorage',{getItem:(k:string)=>values.get(k)??null,setItem:(k:string,v:string)=>values.set(k,v)});
  try{const p=templateFromDraft('Generic',builtinTemplates[0].style,'point')!;
   const asset={...p,name:'Local image',style:{...p.style,point_asset:{asset_id:'a'.repeat(64),size:10,unit:'px' as const,dpi:96,anchor:'center' as const,angle:0,opacity:1}}};
   values.set(STYLE_KEY+':alpha',JSON.stringify([asset]));
   expect(readTemplates('alpha').map(t=>t.name)).toEqual(['Local image']);
   expect(saveTemplates([p,...readTemplates('alpha')],'alpha')).toBe(true);
   expect(readTemplates('beta').map(t=>t.name)).toEqual(['Generic']);
   expect(readTemplates('alpha').map(t=>t.name)).toEqual(['Generic','Local image']);
   expect(saveTemplates([],'beta')).toBe(true);
   expect(readTemplates('alpha').map(t=>t.name)).toEqual(['Local image']);
  }finally{vi.unstubAllGlobals();}
 });
 it('round-trips native JSON and rejects unknown, altered, asset-bound or oversize values',()=>{
  const t=templateFromDraft('Local',builtinTemplates[0].style,'point')!;
  expect(importTemplate(exportTemplate(t)!)).toEqual(t);
  const bad=JSON.parse(exportTemplate(t)!);bad.template.style.unknown='x';expect(importTemplate(JSON.stringify(bad))).toBeNull();
  bad.template.style={...t.style,dash:[0,-1]};expect(importTemplate(JSON.stringify(bad))).toBeNull();
  expect(exportTemplate({...t,style:{...t.style,point_asset:{asset_id:'a'.repeat(64),size:10,unit:'px',dpi:96,anchor:'center',angle:0,opacity:1}}})).toBeNull();
  expect(importTemplate('x'.repeat(129*1024))).toBeNull();
 });
});
describe('MapLibre JSON to inert templates',()=>{
 const fixture={version:8,sources:{data:{type:'vector',url:'https://example.invalid/tiles'}},sprite:'https://example.invalid/sprite',glyphs:'https://example.invalid/{fontstack}',layers:[
  {id:'water',type:'fill',source:'data','source-layer':'water',filter:['==','foo','bar'],paint:{'fill-color':'#2299ff','fill-opacity':.5,'fill-pattern':'external'}},
  {id:'roads',type:'line',source:'data',paint:{'line-color':'rgba(255,0,0,0.5)','line-width':2,'line-dasharray':[2,3]},layout:{'line-cap':'round'}},
  {id:'points',type:'circle',paint:{'circle-color':['match',['get','kind'],'a','#ff0000','#00ff00'],'circle-radius':['interpolate',['linear'],['zoom'],0,2,20,10]}},
  {id:'label',type:'symbol',layout:{'text-field':['get','name'],'text-size':12},paint:{'text-color':'white','text-halo-width':1}},
  {id:'external-3d',type:'fill-extrusion',paint:{'fill-extrusion-color':'blue'}}]};
 it('extracts vector paint, typed expressions, and text only; never sources or URLs',()=>{
  const out=importMapLibreTemplates(JSON.stringify(fixture))!;
  expect(out.templates).toHaveLength(4);expect(out.skippedLayers).toBe(1);expect(out.unsupportedProperties).toBe(2);
  const [fill,line,point,label]=out.templates;
  expect(fill.style.fill).toEqual([34/255,153/255,1,.5]);
  expect(line.style.dash).toEqual([4,6]);expect(line.style.line_options?.cap).toBe('round');
  expect(point.style.expressions?.point?.op).toBe('match');expect(point.style.expressions?.radius?.op).toBe('interpolate');
  expect(label.style.label?.field).toBe('name');
  expect(JSON.stringify(out.templates)).not.toMatch(/example\.invalid|source-layer|external|feature_filter/);
 });
 it('rejects malformed or unsupported root, counts unsupported instead of executing expression',()=>{
  expect(importMapLibreTemplates(JSON.stringify({version:7,layers:[]}))).toBeNull();
  const out=importMapLibreTemplates(JSON.stringify({version:8,layers:[{id:'bad',type:'fill',paint:{'fill-color':['image','http://example.invalid']}}]}))!;
  expect(out.templates).toEqual([]);expect(out.skippedLayers).toBe(1);expect(out.unsupportedProperties).toBe(1);
 });
 it('names duplicates without overwriting existing templates and obeys capacity',()=>{
  const t=builtinTemplates[0],x=batchTemplateNames([t],[t,t],2);
  expect(x.templates[0].name).toBe(t.name+' (2)');expect(x.skipped).toBe(1);
 });
});
