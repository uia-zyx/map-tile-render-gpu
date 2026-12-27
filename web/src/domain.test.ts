import {describe,it,expect} from 'vitest';
import {formatScale,scaleRangeLabel,tileScaleDenominator,validScaleRange,scaleIncludes,layerAtZoom,availableFonts,normalizeFont,exportPart,tileCount,tileRange,HALF,normalizeLayers,normalizeStyle,validBounds,mergeBasicStyle,defaultGeneralization,defaultPointDeclutter,defaultBuildingAggregation,nominalScale,wmsPlan,wmsFailureMessage,wmsSizeValid,parseWmsLimits,WMS_LEGACY_LIMITS,pointAssetPreviewLayout,pointAssetSizeForPixels,clampPointAssetSize,pointAssetPixels,validLabelFields,buildingAggregationState,buildingClosingGap} from './domain';
it('preserves explicit independent line grade without road attribute paint',()=>{
 const raw={fill:[0,0,0,0],stroke:[1,0,0,1],point:[0,0,0,0],width:2,radius:0,generalize:false,line_grade:true};
 const grade=normalizeStyle(raw)!;
 expect(grade.line_grade).toBe(true);
 expect(grade.road_attributes).toBeUndefined();
 expect(normalizeStyle({...raw,line_grade:'yes'})).toBeNull();
 expect(mergeBasicStyle(grade,normalizeStyle({...raw,line_grade:false})!).line_grade).toBe(true);
});
const style={fill:[.1,.2,.3,.4],stroke:[0,0,0,1],point:[1,0,0,1],width:1,radius:3,generalize:true};
describe('cartographic client invariants',()=>{
 it('normalizes categorical fill and point outlines without dropping them during basic edits',()=>{
  const feature_fill={field:'category',categories:{residential:[.72,.47,.29,.8]}};
  const point_outline={width:1.25,color:[1,.98,.93,.95]};
  const base=normalizeStyle({...style,feature_fill,point_outline})!;
  expect(base.feature_fill).toEqual(feature_fill);expect(base.point_outline).toEqual(point_outline);
  expect(mergeBasicStyle(base,normalizeStyle(style)!)).toMatchObject({feature_fill,point_outline});
  expect(normalizeStyle({...style,point_outline:{...point_outline,width:4.1}})).toBeNull();
  expect(normalizeStyle({...style,feature_fill:{field:'',categories:{}}})).toBeNull();
 });
 it('normalizes spatial mask conditions, rejects invalid sources, survives basic style edits',()=>{
  const spatial_mask={sources:[{layer_id:'landuse',operation:'include',filter:{field:'category',op:'in',values:['residential']},buffer_m:0,min_zoom:0,max_zoom:22},{layer_id:'buildings',operation:'include',filter:null,buffer_m:20,min_zoom:14,max_zoom:22}],invert:false,inside_stroke:[1,1,1,1]};
  const base=normalizeStyle({...style,spatial_mask})!;
  expect(base.spatial_mask).toEqual(spatial_mask);
  expect(mergeBasicStyle(base,normalizeStyle(style)!)).toMatchObject({spatial_mask});
  expect(normalizeStyle({...style,spatial_mask:{...spatial_mask,sources:[{...spatial_mask.sources[0],buffer_m:101}]}})).toBeNull();
  expect(normalizeStyle({...style,spatial_mask:{...spatial_mask,sources:[{...spatial_mask.sources[0],operation:'exclude'}]}})).toBeNull();
 });
 it('round-trips explicit black categories, nested conditions with literal commas, and opaque halo',()=>{
  const feature_fill={field:'tags.class',categories:{'small, mixed':[0,0,0,1]}};
  const feature_zoom={field:'tags.class',default_range:[0,0],categories:{'small, mixed':[10,22]}};
  const spatial_mask={sources:[{layer_id:'zones',operation:'include',filter:{field:'tags.class',op:'in',values:['small, mixed','suburb']},buffer_m:0,min_zoom:10,max_zoom:22}],invert:false,inside_stroke:[1,1,1,1]};
  const label={field:'name',size:14,color:[0,0,0,1],halo:[1,1,1,1],halo_width:2,placement:'point',suffix:'',repeat_distance:0,min_zoom:0,max_zoom:22};
  const result=normalizeStyle({...style,feature_fill,feature_zoom,spatial_mask,label})!;
  expect(result).toMatchObject({feature_fill,feature_zoom,spatial_mask,label});
  expect(normalizeStyle(JSON.parse(JSON.stringify(result)))).toEqual(result);
  expect(normalizeStyle({...result,spatial_mask:{...spatial_mask,sources:[{...spatial_mask.sources[0],filter:{...spatial_mask.sources[0].filter,values:['']}}]}})).toBeNull();
 });
 it('uses MapServer scale boundaries and keeps optional metadata through reload',()=>{
  const n=tileScaleDenominator(12);
  expect(scaleIncludes({min_scale_denominator:n},n)).toBe(false);
  expect(scaleIncludes({max_scale_denominator:n},n)).toBe(true);
  expect(scaleIncludes({min_scale_denominator:n,max_scale_denominator:n*2},n*1.1)).toBe(true);
  expect(scaleIncludes({min_scale_denominator:n,max_scale_denominator:n*2},n*2.1)).toBe(false);
  expect(validScaleRange({min_scale_denominator:0})).toBe(false);
  expect(validScaleRange({min_scale_denominator:n,max_scale_denominator:n})).toBe(false);
  const a=normalizeLayers([{id:'a',title:'A',kind:'vector',min_scale_denominator:n,max_scale_denominator:n*2}],[])[0];
  expect(layerAtZoom(a,12)).toBe(false);expect(layerAtZoom(a,11)).toBe(true);
 });
 it('describes the near/far gates in user-facing map language',()=>{
  const text=(s:string)=>s.replace(/\s/g,' ');
  expect(text(formatScale(25000))).toBe('1:25 000');
  expect(scaleRangeLabel({})).toBe('На всех масштабах');
  expect(text(scaleRangeLabel({min_scale_denominator:10000}))).toBe('Дальше 1:10 000');
  expect(text(scaleRangeLabel({max_scale_denominator:50000}))).toBe('Не дальше 1:50 000');
  expect(text(scaleRangeLabel({min_scale_denominator:10000,max_scale_denominator:50000}))).toBe('Дальше 1:10 000 · не дальше 1:50 000');
  expect(scaleRangeLabel({min_scale_denominator:50000,max_scale_denominator:10000})).toBe('Нет общего диапазона');
  expect(scaleIncludes({min_scale_denominator:10000,max_scale_denominator:50000},10000)).toBe(false);
  expect(scaleIncludes({min_scale_denominator:10000,max_scale_denominator:50000},50000)).toBe(true);
 });
 it('supports full regional fixture WMS and estimates bounded server source zoom',()=>{
  const bbox:[number,number,number,number]=[826895.7719890364,5425041.6455121,827201.520102177,5425347.393625241];
  expect(wmsPlan(bbox,512,512,19)).toEqual({zoom:18,requestedZoom:18,tiles:4,layerTiles:76});
  expect(wmsPlan(bbox,512,512,32)).toEqual({zoom:18,requestedZoom:18,tiles:4,layerTiles:128});
  const reduced=wmsPlan(bbox,2048,2048,19)!;expect(reduced.requestedZoom).toBe(20);expect(reduced.zoom).toBeLessThan(reduced.requestedZoom);expect(reduced.layerTiles).toBeLessThanOrEqual(128);
  expect(wmsPlan([-HALF,-HALF,HALF,HALF],256,256,1)).toEqual({zoom:0,requestedZoom:0,tiles:1,layerTiles:1});
  for(const n of [0,33,1.5,NaN])expect(wmsPlan(bbox,512,512,n)).toBeNull();
  for(const n of [0,2049,1.5,Infinity])expect(wmsPlan(bbox,n,512,19)).toBeNull();
  expect(wmsPlan(null,512,512,19)).toBeNull();
 });
 it('only enables large WMS with an exact capability and keeps the old conservative fallback',()=>{
  const raw={available:true,max_dim:10000,max_pixels:100000000,max_tiles:4096,max_layer_tiles:65536,max_layers:32,small_max_dim:2048,small_max_layer_tiles:128,max_seconds:1800,crs:['EPSG:3857'],versions:['1.1.1','1.3.0'],large_native_resolution:true,format:'image/png'};
  const limits=parseWmsLimits(raw)!;
  expect(limits.max_dim).toBe(10000);expect(wmsSizeValid(10000,10000,limits)).toBe(true);
  expect(wmsSizeValid(10001,10000,limits)).toBe(false);expect(wmsSizeValid(1.5,1024,limits)).toBe(false);
  expect(wmsSizeValid(2049,2048,WMS_LEGACY_LIMITS)).toBe(false);
  expect(parseWmsLimits({...raw,available:false})).toBeNull();expect(parseWmsLimits({...raw,max_dim:10001})).toBeNull();expect(parseWmsLimits({...raw,large_native_resolution:false})).toBeNull();
  const span=2*HALF/(256*2**18)*10000;
  const bbox:[number,number,number,number]=[826895.77,5425041.64,826895.77+span,5425041.64+span];
  const large=wmsPlan(bbox,10000,10000,6,limits)!;
  expect(large.large).toBe(true);expect(large.zoom).toBe(large.requestedZoom);expect(large.layerTiles).toBeLessThanOrEqual(limits.max_layer_tiles);
  // A deliberately extreme ratio must be rejected, never downgraded.
  expect(wmsPlan([-1,-HALF,1,HALF],10000,1,32,limits)).toBeNull();
  expect(wmsPlan(bbox,2049,1024,6)).toBeNull();
  expect(wmsPlan(bbox,2048,2048,6,limits)).toEqual(wmsPlan(bbox,2048,2048,6));
 });
 it('explains bounded WMS admission and timeout without raw XML',()=>{
  const xml='<ServiceExceptionReport>WMS renderer busy; retry</ServiceExceptionReport>';
  expect(wmsFailureMessage(503,xml)).toContain('повторите скачивание');
  expect(wmsFailureMessage(503,xml)).not.toContain('ServiceExceptionReport');
  expect(wmsFailureMessage(504,xml)).toContain('Уменьшите область');
  expect(wmsFailureMessage(400,'x'.repeat(300))).toBe('HTTP 400 · '+'x'.repeat(180));
  expect(wmsFailureMessage(400,'<ServiceExceptionReport><ServiceException code="InvalidDimensionValue">Too many tiles</ServiceException></ServiceExceptionReport>')).toBe('HTTP 400 · Too many tiles');
 });
 it('partitions full-world z14 without enumerating tiles',()=>{const r=tileRange([-HALF,-HALF,HALF,HALF],14);expect(tileCount(r)).toBe(16384**2);const first=exportPart(r,4,4096,0),last=exportPart(r,4,4096,first.parts-1);expect(first.parts).toBe(262144);expect(tileCount(last.range)*4).toBeLessThanOrEqual(4096);expect(last.range.x_max).toBe(16383);expect(last.range.y_max).toBe(16383);});
 it('rejects invalid extent and enumerates exact tile cover',()=>{expect(validBounds([1,0,0,2])).toBe(false);expect(validBounds([-HALF-1,0,0,2])).toBe(false);expect(tileRange([-HALF,0,0,HALF],1)).toEqual({x_min:0,x_max:0,y_min:0,y_max:0});});
 it('normalizes geometry metadata and never invents remote feature counts',()=>{const result=normalizeLayers([{id:'a',title:'A',kind:'geojson',style,geometry_type:'Point',feature_count:0},{id:'b',title:'B',kind:'postgis',style,feature_count:-1}],[]);expect(result[0].geometry_type).toBe('Point');expect(result[0].feature_count).toBe(0);expect(result[1].feature_count).toBeUndefined();});
 it('refresh preserves user order and visibility',()=>{const raw=[{id:'a',title:'A',kind:'vector',style},{id:'b',title:'B',kind:'raster',opacity:1}];const first=normalizeLayers(raw,[]);const second=normalizeLayers(raw,[{...first[1],visible:false},first[0]]);expect(second.map(x=>[x.id,x.visible])).toEqual([['b',false],['a',true]]);});
 it('validates base styles and preserves supported extensions',()=>{expect(normalizeStyle({...style,width:100})).toBeNull();expect(normalizeStyle({...style,dash:[4,3]})?.dash).toEqual([4,3]);expect(normalizeStyle({...style,dash:[0,3]})?.dash).toBeUndefined();});
 it('previews nominal marker size and aspect, not only intrinsic source bounds',()=>{
  const p={size:96,unit:'px' as const,dpi:96,anchor:'center' as const,angle:0};
  const a=pointAssetPreviewLayout(p,8,4)!;
  expect([a.width,a.height,a.origin]).toEqual([96,48,'50% 50%']);
  const mm=pointAssetPreviewLayout({...p,size:96*25.4/96,unit:'mm'},8,4)!;
  for(const key of ['width','height','frameWidth','frameHeight','left','top','anchorX','anchorY'] as const)expect(mm[key]).toBeCloseTo(a[key],8);
  expect(mm.origin).toBe(a.origin);
  expect(pointAssetPreviewLayout(p,0,4)).toBeNull();
  expect(pointAssetPreviewLayout({...p,size:200},8,4)).toBeNull();
 });
 it('keeps nominal millimetre conversions inside strict server bounds at every integer DPI',()=>{
  const asset={asset_id:'a'.repeat(64),unit:'mm' as const,anchor:'center' as const,angle:0,opacity:1};
  for(const dpi of [...Array.from({length:1153},(_,i)=>48+i),78.01,92.17,1199.99])for(const px of [2,128]){
   const size=pointAssetSizeForPixels(px,'mm',dpi),actual=pointAssetPixels({size,unit:'mm',dpi});
   expect(actual).toBeGreaterThan(2);expect(actual).toBeLessThan(128);expect(actual).toBeCloseTo(px,8);
   expect(pointAssetSizeForPixels(actual,'px',dpi)).toBe(px);
   expect(normalizeStyle({...style,point_asset:{...asset,size,dpi}})?.point_asset).toBeDefined();
  }
  expect(clampPointAssetSize(41.68205128205128,'mm',78)).toBeLessThan(41.68205128205128);
  expect(clampPointAssetSize(0.5521739130434782,'mm',92)).toBeGreaterThan(0.5521739130434782);
  // The first adjacent representable value can still round outward in a JSON parser.
  expect(clampPointAssetSize(41.682051282051276,'mm',78)).toBeLessThan(41.682051282051276);
  expect(clampPointAssetSize(25.4,'mm',96)).toBe(25.4);
  for(const raw of [0,2000]){const n=pointAssetPixels({size:clampPointAssetSize(raw,'mm',78),unit:'mm',dpi:78});expect(n).toBeGreaterThanOrEqual(2);expect(n).toBeLessThanOrEqual(128);}
 });
 it('keeps every rotated marker corner in the padded preview at both anchors',()=>{
  for(const [w,h] of [[8,4],[4,8],[6,9],[256,256],[1,256]])for(const size of [2,48,128])for(const angle of [0,30,45,90,135,180,270,360])for(const anchor of ['center','bottom'] as const){
   const l=pointAssetPreviewLayout({size,unit:'px',dpi:96,angle,anchor},w,h)!;
   expect(Math.max(l.width,l.height)).toBeCloseTo(size,8);
   expect(l.left+l.width/2).toBeCloseTo(l.anchorX,8);
   expect(l.top+(anchor==='bottom'?l.height:l.height/2)).toBeCloseTo(l.anchorY,8);
   const c=Math.cos(angle*Math.PI/180),s=Math.sin(angle*Math.PI/180);
   for(const x of [l.left,l.left+l.width])for(const y of [l.top,l.top+l.height]){
    const dx=x-l.anchorX,dy=y-l.anchorY,rx=l.anchorX+c*dx-s*dy,ry=l.anchorY+s*dx+c*dy;
    expect(rx).toBeGreaterThanOrEqual(6-1e-8);expect(rx).toBeLessThanOrEqual(l.frameWidth-6+1e-8);
    expect(ry).toBeGreaterThanOrEqual(6-1e-8);expect(ry).toBeLessThanOrEqual(l.frameHeight-6+1e-8);
   }
  }
 });
 it('normalizes image point symbols and physical size bounds',()=>{
  const asset='a'.repeat(64),base=normalizeStyle({...style,point_asset:{asset_id:asset,size:8,unit:'mm',dpi:96,angle:37,anchor:'bottom'}})!;
  expect(base.point_asset?.unit).toBe('mm');expect(base.point_asset?.opacity).toBe(1);
  expect(normalizeStyle({...style,point_asset:{asset_id:'../unsafe'}})?.point_asset).toBeUndefined();
  expect(normalizeStyle({...style,point_asset:{asset_id:asset,size:80,unit:'mm',dpi:96}})?.point_asset).toBeUndefined();
  expect(mergeBasicStyle(base,normalizeStyle(style)!).point_asset).toEqual(base.point_asset);
 });
 it('normalizes explicit contour aggregation and fixed reference scale',()=>{
  const base=normalizeStyle({...style,building_aggregation:{reference_latitude:43.7384,min_scale_denominator:100000}})!;
  expect(base.building_aggregation).toEqual({...defaultBuildingAggregation,reference_latitude:43.7384,min_scale_denominator:100000});
  expect(nominalScale(12,43.7384)).toBeGreaterThan(95000);
  expect(nominalScale(12,43.7384)).toBeLessThan(100000);
  expect(normalizeStyle({...style,building_aggregation:{cell_px:1.5}})?.building_aggregation).toBeUndefined();
  expect(normalizeStyle({...style,building_aggregation:{reference_latitude:90}})?.building_aggregation).toBeUndefined();
  expect(mergeBasicStyle(base,normalizeStyle(style)!).building_aggregation).toEqual(base.building_aggregation);
  expect(normalizeStyle({...style,building_aggregation:{separate_feature_fill:true}})?.building_aggregation?.separate_feature_fill).toBe(true);
  expect(normalizeStyle({...style,building_aggregation:{separate_feature_fill:'yes'}})?.building_aggregation).toBeUndefined();
 });
 it('normalizes and preserves priority and collision spacing',()=>{
  const base=normalizeStyle({...style,point_declutter:{priority_field:'importance',buffer_px:12}})!;
  expect(base.point_declutter).toEqual({...defaultPointDeclutter,priority_field:'importance',buffer_px:12});
  expect(normalizeStyle({...style,point_declutter:{buffer_px:33}})?.point_declutter).toBeUndefined();
  expect(normalizeStyle({...style,point_declutter:{min_zoom:18,max_zoom:12}})?.point_declutter).toBeUndefined();
  expect(normalizeStyle({...style,point_declutter:{priority_field:'\n'}})?.point_declutter).toBeUndefined();
  expect(mergeBasicStyle(base,normalizeStyle(style)!).point_declutter).toEqual(base.point_declutter);
 });
 it('normalizes and preserves scale-dependent generalization rules',()=>{
  const base=normalizeStyle({...style,generalization:{max_zoom:11,point_cell_px:12}})!;
  expect(base.generalization).toEqual({...defaultGeneralization,max_zoom:11,point_cell_px:12});
  expect(normalizeStyle({...style,generalization:{point_cell_px:1}})?.generalization).toBeUndefined();
  expect(normalizeStyle({...style,generalization:{max_zoom:23}})?.generalization).toBeUndefined();
  expect(normalizeStyle({...style,generalization:{foo:3}})?.generalization).toBeUndefined();
  expect(mergeBasicStyle(base,normalizeStyle(style)!).generalization).toEqual(base.generalization);
 });
 it('reports explicit contour eligibility and quantized closing without mutating legacy settings',()=>{
  const base=normalizeStyle({...style,generalization:{...defaultGeneralization,max_zoom:13,aggregate_buildings:true},building_aggregation:{...defaultBuildingAggregation,min_zoom:11,max_zoom:13,cell_px:1,gap_px:1,min_scale_denominator:95000,reference_latitude:43.7384}})!;
  const layer={min_zoom:11,max_zoom:22,visible:true,opacity:1};
  const before=JSON.stringify(base);
  expect(buildingAggregationState(base,12,layer)).toBe('eligible');
  expect(buildingAggregationState(base,13,layer)).toBe('denominator');
  expect(buildingAggregationState(base,14,layer)).toBe('rule-zoom');
  expect(buildingAggregationState(base,10,layer)).toBe('layer-zoom');
  expect(buildingAggregationState(base,12,{...layer,visible:false})).toBe('hidden');
  expect(buildingAggregationState(base,12,{...layer,opacity:0})).toBe('hidden');
  expect(buildingAggregationState({...base,generalize:false},12,layer)).toBe('generalize-off');
  expect(buildingAggregationState({...base,fill:[0,0,0,0]},12,layer)).toBe('transparent-fill');
  expect(buildingAggregationState({...base,dash:[2,2]},12,layer)).toBe('complex-style');
  expect(buildingAggregationState({...base,building_aggregation:null},12,layer)).toBe('none');
  const categorical={...base,feature_fill:{field:'tags.map:quarter_class',categories:{rural:[0,1,0,1] as [number,number,number,number]}}};
  expect(buildingAggregationState(categorical,12,layer)).toBe('complex-style');
  expect(buildingAggregationState({...categorical,building_aggregation:{...base.building_aggregation!,separate_feature_fill:true}},12,layer)).toBe('eligible');
  expect(buildingAggregationState({...base,generalization:{...defaultGeneralization,max_zoom:0,aggregate_buildings:false}},12,layer)).toBe('eligible');
  for(const cell_px of [.5,1,2])for(let i=0;i<=8;i++){const gap_px=i*.5;const effective=buildingClosingGap({cell_px,gap_px});expect(effective).toBeLessThanOrEqual(gap_px);expect(gap_px-effective).toBeLessThan(2*cell_px);expect(Number.isInteger(effective/(2*cell_px))).toBe(true)}
  expect(buildingClosingGap({cell_px:1,gap_px:1})).toBe(0);
  expect(JSON.stringify(base)).toBe(before);
 });
 it('retains validated immutable fill patterns and rejects unsafe identifiers',()=>{
  const pattern={asset_id:'a'.repeat(64),size:18,gap:5,angle:37,opacity:.8};
  const n=normalizeStyle({...style,pattern})!;expect(n.pattern).toEqual(pattern);expect(mergeBasicStyle(n,{...n,width:2}).pattern).toEqual(pattern);
  expect(normalizeStyle({...style,pattern:{...pattern,asset_id:'../unsafe'}})?.pattern).toBeUndefined();expect(normalizeStyle({...style,pattern:{...pattern,size:999}})?.pattern).toBeUndefined();expect(normalizeStyle({...style,pattern:{...pattern,angle:Infinity}})?.pattern).toBeUndefined();
 });
 it('preserves actual allowlisted font face selections and rejects paths',()=>{
  const label={field:'name',size:14,color:[0,0,0,1],halo:[1,1,1,1],halo_width:1,placement:'auto',suffix:'',repeat_distance:256,min_zoom:0,max_zoom:22};
  const font={font_family:'liberation_serif',font_weight:'bold',font_slant:'italic'};
  expect(normalizeStyle({...style,label:{...label,...font}})?.label).toMatchObject(font);
  expect(normalizeStyle({...style,label})?.label).not.toHaveProperty('font_family');
  expect(normalizeStyle({...style,label:{...label,font_family:'/tmp/font.ttf'}})).toBeNull();
  expect(availableFonts([font,font,{font_family:'x'}])).toEqual([font]);
  expect(normalizeFont({})).toEqual({font_family:'dejavu_sans',font_weight:'regular',font_slant:'normal'});
 });
 it('rejects label fields outside native UTF-8/control and Unicode suffix limits',()=>{
  const label={field:'name',size:14,color:[0,0,0,1],halo:[1,1,1,1],halo_width:1,placement:'auto',suffix:'',repeat_distance:256,min_zoom:0,max_zoom:22};
  const valid=[{field:'a'.repeat(128)},{field:'я'.repeat(64)},{field:'😀'.repeat(32)},{suffix:'😀'.repeat(16)},{suffix:'я'.repeat(16)},{priority_field:'я'.repeat(64)}];
  const invalid=[{field:'a'.repeat(129)},{field:'я'.repeat(65)},{field:'😀'.repeat(33)},{field:'name\u0085'},{field:'name\ud800'},{suffix:'😀'.repeat(17)},{suffix:'x'.repeat(17)},{suffix:'x\u007f'},{priority_field:'я'.repeat(65)},{priority_field:'\r'},{priority_field:'  '}];
  for(const change of valid){expect(validLabelFields({...label,...change})).toBe(true);expect(normalizeStyle({...style,label:{...label,...change}})?.label).toMatchObject(change)}
  for(const change of invalid){expect(validLabelFields({...label,...change})).toBe(false);expect(normalizeStyle({...style,label:{...label,...change}})?.label).toBeUndefined()}
 });
 it('round-trips optional curved lines without changing legacy tangent labels',()=>{
  const label={field:'name',placement:'line',size:14,color:[0,0,0,1],halo:[1,1,1,1],halo_width:1,suffix:'',repeat_distance:256,min_zoom:0,max_zoom:22};
  expect(normalizeStyle({...style,label})?.label).not.toHaveProperty('line_layout');
  const curve={...label,line_layout:'follow_curve',max_turn_deg:30};
  expect(normalizeStyle({...style,label:curve})?.label).toMatchObject({line_layout:'follow_curve',max_turn_deg:30});
  for(const bad of [{max_turn_deg:61},{placement:'auto'},{angle_deg:20},{extra_lines:[{field:'x'}]},{background:{color:[1,1,1,1],padding:1}}])expect(normalizeStyle({...style,label:{...curve,...bad}})?.label).toBeUndefined();
 });
 it('validates actual compound/symbol/hatch options and preserves them for basic style proposals',()=>{
  const base=normalizeStyle({...style,casing:{color:[0,0,0,1],width:3},symbol:{shape:'diamond',anchor:'bottom'},hatch:{color:[.3,.3,.3,1],spacing:8,width:1,angle:45}})!;
  expect(base.symbol?.shape).toBe('diamond');expect(base.hatch?.spacing).toBe(8);expect(base.casing?.width).toBe(3);
  const merged=mergeBasicStyle(base,{...base,width:5});expect(merged.casing?.width).toBe(5);expect(merged.symbol?.anchor).toBe('bottom');
  expect(normalizeStyle({...style,casing:{color:[0,0,0,1],width:.5}})?.casing).toBeUndefined();
  expect(normalizeStyle({...style,symbol:{shape:'star',anchor:'center'}})?.symbol).toBeUndefined();
  expect(normalizeStyle({...style,hatch:{color:[0,0,0,1],spacing:2,width:4,angle:90}})?.hatch).toBeUndefined();
 });
});

describe('automatic civil symbol mode',()=>{
 it('preserves automatic signs during basic style edits and forbids mixed point modes',()=>{
  const automatic=normalizeStyle({...style,civil_symbols:true})!;
  expect(automatic.civil_symbols).toBe(true);
  expect(mergeBasicStyle(automatic,normalizeStyle({...style,radius:8})!).civil_symbols).toBe(true);
  expect(normalizeStyle({...style,civil_symbols:true,point_asset:{asset_id:'a'.repeat(64),size:18}})).toBeNull();
  expect(normalizeStyle({...style,civil_symbols:'true'})).toBeNull();
  expect(normalizeStyle({...style,civil_symbols:false})?.civil_symbols).toBeUndefined();
 });
});

describe('composed label appearance',()=>{
 it('round-trips multiline fields, background, numeric fields and displacement without legacy changes',()=>{
  const base={fill:[.1,.2,.3,1],stroke:[0,0,0,1],point:[0,0,0,1],width:1,radius:3,generalize:false};
  const label={field:'name',placement:'auto',font_family:'dejavu_sans',size:14,color:[0,0,0,1],halo:[1,1,1,1],halo_width:1,suffix:'',repeat_distance:0,min_zoom:0,max_zoom:22,extra_lines:[{field:'height',field_format:'number',suffix:' m'},{field:'meta',field_format:'string',json_path:'owner'}],background:{color:[1,1,1,.8],padding:4},offset_px:[-12,9],angle_deg:20,size_field:'size',angle_field:'heading'};
  const n=normalizeStyle({...base,label})!;
  expect(n.label).toMatchObject({extra_lines:label.extra_lines,background:label.background,offset_px:label.offset_px,angle_deg:20,size_field:'size',angle_field:'heading'});
  expect(normalizeStyle(JSON.parse(JSON.stringify(n)))).toEqual(n);
  for(const change of [{offset_px:[33,0]},{angle_deg:181},{extra_lines:[{field:'a'},{field:'b'},{field:'c'}]},{background:{color:[0,0,0,1],padding:9}},{size_field:'../bad'}])expect(normalizeStyle({...base,label:{...label,...change}})?.label).toBeUndefined();
 });
});
