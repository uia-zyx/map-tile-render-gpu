import {describe,it,expect} from 'vitest';
import {evaluateExpression,normalizeFeatureFilter,normalizeStyleExpressions,type ExpressionInput,type StyleExpression} from '../style/styleExpressionDomain';
import {normalizeStyle,mergeBasicStyle} from '..';
const field=(format:'number'|'string'|'boolean',json_path?:string):ExpressionInput=>({kind:'parsed_field',field:'raw',format,...(json_path?{json_path}:{})});
const expr=(input:ExpressionInput,key:unknown):StyleExpression<number>=>({op:'match',input,branches:[{key:key as never,value:8}],fallback:2});
describe('parsed feature fields',()=>{
 it('uses explicit conversion, literal key precedence and bounded JSON paths',()=>{
  expect(evaluateExpression(expr(field('number'),12),{raw:' 12 '},0)).toBe(8);
  expect(evaluateExpression(expr(field('boolean'),true),{raw:' YES '},0)).toBe(8);
  expect(evaluateExpression(expr(field('string'),'false'),{raw:false},0)).toBe(8);
  expect(evaluateExpression(expr(field('number','a.b'),20),{raw:'{"a":{"b":10},"a.b":"20"}'},0)).toBe(8);
  for(const raw of ['not-json',null,[],{},'x'.repeat(4097)])expect(evaluateExpression(expr(field('number','a.b'),null),{raw},0)).toBe(8);
  expect(evaluateExpression(expr({kind:'field',field:'raw'},12),{raw:'12'},0)).toBe(2);
  expect(normalizeStyleExpressions({width:expr(field('number','a..b'),12)})).toBeNull();
 });
 it('persists filter and label formatting; rejects invalid filters',()=>{
  const feature_filter={mode:'all',conditions:[{input:field('boolean'),op:'eq',value:true}]};
  const base={fill:[0,0,0,1],point:[0,0,0,1],stroke:[0,0,0,1],width:1,radius:5,generalize:false};
  const style=normalizeStyle({...base,feature_filter});
  expect(style?.feature_filter).toEqual(feature_filter);
  expect(mergeBasicStyle(style!,normalizeStyle(base)!).feature_filter).toEqual(feature_filter);
  expect(normalizeFeatureFilter({mode:'all',conditions:[]})).toBeNull();
  expect(normalizeStyle({...base,feature_filter:{...feature_filter,conditions:Array(9).fill(feature_filter.conditions[0])}})).toBeNull();
 });
});
