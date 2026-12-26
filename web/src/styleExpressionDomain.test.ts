import {describe,it,expect} from 'vitest';
import {evaluateExpression,normalizeStyleExpressions,validExpressionStyle,type StyleExpression,type RulePredicate} from './styleExpressionDomain';
import {normalizeStyle,mergeBasicStyle} from './domain';
const defaultStyle=normalizeStyle({fill:[.1,.2,.3,.4],stroke:[0,0,0,1],point:[1,0,0,1],width:1,radius:3,generalize:false})!;
const field={kind:'field',field:'tags.class'} as const, zoom={kind:'zoom'} as const;
describe('typed style rules',()=>{
 it('distinguishes actual null, missing, string and numeric matches',()=>{
  const e:StyleExpression<number>={op:'match',input:field,branches:[{key:null,value:1},{key:'1',value:2},{key:1,value:3}],fallback:5};
  expect(evaluateExpression(e,{},10)).toBe(5);
  expect(evaluateExpression(e,{tags:{class:null}},10)).toBe(1);
  expect(evaluateExpression(e,{'tags.class':'1',tags:{class:1}},10)).toBe(2);
  expect(evaluateExpression(e,{tags:{class:1}},10)).toBe(3);
 });
 it('evaluates ordered first-match condition groups, with fallback for missing fields',()=>{
  const e:StyleExpression<number>={op:'case',branches:[{mode:'all',conditions:[{input:field,op:'gt',value:'3'},{input:zoom,op:'gte',value:10}],value:6},{mode:'any',conditions:[{input:field,op:'is_null'},{input:field,op:'eq',value:false}],value:2}],fallback:1};
  expect(evaluateExpression(e,{tags:{class:'4.5'}},12)).toBe(6);
  expect(evaluateExpression(e,{tags:{class:'4.5'}},9)).toBe(1);
  expect(evaluateExpression(e,{},9)).toBe(2);
  expect(evaluateExpression(e,{tags:{class:[1]}},9)).toBe(1);
  expect(normalizeStyleExpressions({width:e})).not.toBeNull();
 });
 it('validates nested AND, OR, NOT and evaluates zoom, stop, continue and ELSE',()=>{
  const pred=(k:string,v:string|number|boolean):RulePredicate=>({kind:'condition',condition:{input:{kind:'field',field:k},op:'eq',value:v}});
  const tree:RulePredicate={kind:'all',children:[pred('a',1),{kind:'any',children:[pred('b',true),{kind:'not',child:pred('c','blocked')}]}]};
  const e:StyleExpression<number>={op:'rules',fallback:1,rules:[
   {min_zoom:2,max_zoom:4,predicate:tree,stop:false,value:5},{min_zoom:3,max_zoom:8,predicate:pred('a',1),stop:true,value:9}
  ]};
  const props={a:1,b:false,c:'open'};
  expect([1,2,3,4,5,9].map(z=>evaluateExpression(e,props,z))).toEqual([1,5,9,9,9,1]);
  expect(evaluateExpression(e,{},3)).toBe(1);
  expect(evaluateExpression(e,{a:1,b:false,c:'blocked'},2)).toBe(1);
  const stopped={...e,rules:[{...e.rules[0],stop:true},e.rules[1]]};
  expect(evaluateExpression(stopped,props,3)).toBe(5);
  expect(normalizeStyleExpressions({width:e})).toEqual({width:e});
  let deep=pred('a',1);for(let i=0;i<4;i++)deep={kind:'not',child:deep};
  for(const predicate of [deep,{kind:'any',children:[]},{kind:'any',children:Array(4).fill({kind:'all',children:Array(8).fill(pred('a',1))})}]){
   expect(normalizeStyleExpressions({width:{...e,rules:[{...e.rules[0],predicate}]}})).toBeNull();
  }
  expect(normalizeStyleExpressions({width:{...e,rules:[{...e.rules[0],min_zoom:6}]}})).toBeNull();
  expect(normalizeStyleExpressions({width:{...e,rules:[{...e.rules[0],stop:'false'}]}})).toBeNull();
 });
 it('steps and interpolates with exact clamping and numeric fallback',()=>{
  const e:StyleExpression<number>={op:'step',input:field,stops:[{at:4,value:1},{at:8,value:9}],fallback:0};
  expect([undefined,3,4,'6',8,100].map(value=>evaluateExpression(e,{'tags.class':value},0))).toEqual([0,0,1,1,9,9]);
  const c:StyleExpression<[number,number,number,number]>={op:'interpolate',input:zoom,stops:[{at:4,value:[1,0,0,1]},{at:8,value:[0,0,1,0]}],fallback:[0,0,0,1]};
  expect(evaluateExpression(c,{},6)).toEqual([.5,0,.5,.5]);
  expect(evaluateExpression(c,{},0)).toEqual([1,0,0,1]);
  expect(evaluateExpression(c,{},20)).toEqual([0,0,1,0]);
 });
 it('rejects invalid authored values, duplicate keys, unordered stops and incompatible styles',()=>{
  expect(normalizeStyleExpressions({radius:{op:'literal',value:65}})).toBeNull();
  expect(normalizeStyleExpressions({opacity:{op:'literal',value:NaN}})).toBeNull();
  expect(normalizeStyleExpressions({width:{op:'match',input:field,branches:[{key:1,value:2},{key:1,value:3}],fallback:1}})).toBeNull();
  expect(normalizeStyleExpressions({width:{op:'step',input:zoom,stops:[{at:2,value:2},{at:1,value:3}],fallback:0}})).toBeNull();
  expect(normalizeStyleExpressions({width:{op:'match',input:{kind:'field',field:'a.b.c.d.e'},branches:[{key:'a',value:2}],fallback:1}})).toBeNull();
  expect(normalizeStyleExpressions({width:{op:'match',input:{kind:'field',field:'a. .b'},branches:[{key:'a',value:2}],fallback:1}})).toBeNull();
  const style={...defaultStyle,expressions:{radius:{op:'literal' as const,value:6}}};
  expect(normalizeStyle(style)?.expressions).toEqual(style.expressions);
  expect(validExpressionStyle({...style,civil_symbols:true})).toBe(false);
  expect(mergeBasicStyle(style,{...defaultStyle,width:4}).expressions).toEqual(style.expressions);
 });
});
