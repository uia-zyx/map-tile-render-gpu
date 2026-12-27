import {describe,it,expect} from 'vitest';
import {buildFilter,filterError,filterStats,filterSummary,moveFilterChild,newCondition,previewable,restoreFilter,type FilterColumn,type FilterDraft} from './filterDomain';
const cols:FilterColumn[]=[
 {name:'category',kind:'text',operators:['eq','ne','is_null','is_not_null']},
 {name:'lanes',kind:'integer',operators:['eq','gte','lt']},
 {name:'elevation',kind:'number',operators:['gte','lt']},
 {name:'open',kind:'boolean',operators:['eq','is_null']},
 {name:'uid',kind:'uuid',operators:['eq']},
 {name:'geom',kind:'geometry',operators:[]},
 {name:'unsafe-name',kind:'text',operators:['eq']},
];
const leaf=(column:string,op:'eq'|'gte'|'is_null',input:string):FilterDraft=>({kind:'condition',column,op,input});
describe('typed visual filter tree',()=>{
 it('round-trips an existing nested tree with numeric, text, boolean and NULL operands, without flattening',()=>{
  const existing={op:'and',children:[{op:'eq',column:'category',value:'primary'},{op:'or',children:[{op:'gte',column:'lanes',value:2},{op:'eq',column:'open',value:true},{op:'is_null',column:'open'}]}]};
  const restored=restoreFilter(existing);
  expect(buildFilter(restored,cols)).toEqual(existing);
  expect(filterStats(restored)).toEqual({count:6,depth:3});
  expect(filterSummary(existing)).toContain('ИЛИ');
  expect(filterSummary(existing)).toContain('NULL');
  if(restored.kind!=='group')throw Error('fixture');
  const moved=moveFilterChild(restored,0,1);
  expect(buildFilter(moved,cols)).toEqual({op:'and',children:[existing.children[1],existing.children[0]]});
  expect(buildFilter(restored,cols)).toEqual(existing);
 });
 it('rejects unknown and unsupported fields, malformed values, unknown operators and unsafe saved shapes',()=>{
  for(const d of [leaf('lanes','gte',''),leaf('lanes','gte','2.1'),leaf('lanes','gte','0xff'),leaf('lanes','gte','9007199254740993'),leaf('category','gte','x'),leaf('open','eq','maybe'),leaf('uid','eq','not-uuid'),leaf('category','eq','а'.repeat(257)),leaf('category','eq','a\0b'),leaf('geom','eq','x'),leaf('unsafe-name','eq','x'),leaf('missing','eq','x')])expect(filterError(d,cols)).not.toBe('');
  expect(buildFilter(leaf('category','eq',"' OR 1=1 --"),cols)).toEqual({op:'eq',column:'category',value:"' OR 1=1 --"});
  expect(buildFilter(leaf('category','eq',''),cols)).toEqual({op:'eq',column:'category',value:''});
  expect(buildFilter(leaf('elevation','gte','-1.25e2'),cols)).toEqual({op:'gte',column:'elevation',value:-125});
  expect(()=>restoreFilter({op:'xor',children:[]})).toThrow();
  expect(()=>restoreFilter({op:'eq',column:'category',value:'x',sql:'DROP TABLE'})).toThrow();
  expect(()=>restoreFilter({op:'eq',column:'lanes',value:9007199254740992})).toThrow();
  expect(previewable(cols).map(c=>c.name)).toEqual(['category','lanes','elevation','open','uid']);
 });
 it('enforces bounded nesting and total nodes without silently losing existing conditions',()=>{
  const condition=newCondition(cols);
  const max:FilterDraft={kind:'group',mode:'and',children:Array.from({length:63},()=>condition)};
  expect(filterStats(max)).toEqual({count:64,depth:2});
  expect(filterError(max,cols)).toBe('');
  if(max.kind!=='group')throw Error('fixture');
  expect(filterError({...max,children:[...max.children,condition]},cols)).toContain('64');
  let deep=condition;
  for(let i=0;i<7;i++)deep={kind:'group',mode:'and',children:[deep]};
  expect(filterError(deep,cols)).toBe('');
  expect(filterError({kind:'group',mode:'and',children:[deep]},cols)).toContain('8');
  expect(filterError({kind:'group',mode:'and',children:[]},cols)).toContain('условие');
 });
});
