import {describe,it,expect} from 'vitest';
import {validatedAgentSymbols} from './gisAgent';
const root='<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">';
const circle='<circle cx="32" cy="32" r="20" fill="#123456" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>';
const valid={layer_id:'layer',title:'Symbol',svg:root+circle+'</svg>',preview_png:'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAE=',width:256,height:256,shape_count:1,review_only:true};
describe('review-only native SVG symbol transport',()=>{
 it('accepts only validated canonical preview and selected layer',()=>{
  expect(validatedAgentSymbols([valid],['layer'],true,true)).toEqual([valid]);
  expect(validatedAgentSymbols(undefined,[],true,undefined)).toEqual([]);
  expect(()=>validatedAgentSymbols([valid],['other'],true,true)).toThrow();
  expect(()=>validatedAgentSymbols([valid],['layer'],false,true)).toThrow();
 });
 it('rejects raw executable SVG, external preview, and unknown fields',()=>{
  for(const payload of [{...valid,svg:root+'<script>alert(1)</script></svg>'},{...valid,svg:valid.svg.replace('r="20"','r="20" onload="alert(1)"')},{...valid,svg:valid.svg.replace('#123456','url(https://evil.invalid)')},{...valid,preview_png:'https://evil.invalid/image.png'},{...valid,shape_count:2},{...valid,write_asset:true}])expect(()=>validatedAgentSymbols([payload],['layer'],true,true)).toThrow();
 });
});
