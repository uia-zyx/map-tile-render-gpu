import {describe,it,expect} from 'vitest';
import {normalizedManualSql,manualAlias,manualSqlBytes,quotedManualColumn,validatedManualResult,MANUAL_SQL_MAX_BYTES} from './manualQueryDomain';
import type {ProjectDraft} from '../types';
import type {FilterColumn} from './filterDomain';
describe('manual SQL-WHERE draft',()=>{
 it('generates quoted, editable normalized SQL without changing typed values',()=>{
  expect(normalizedManualSql('public','places',{op:'and',children:[{op:'eq',column:'id',value:"a'; select 1; --"},{op:'eq',column:'enabled',value:true},{op:'gte',column:'score',value:-3}]})).toBe('SELECT * FROM "public"."places"\nWHERE ("id" = \'a\'\'; select 1; --\' AND "enabled" = TRUE AND "score" >= -3);');
  expect(normalizedManualSql('public','places',null)).toBe('SELECT * FROM "public"."places";');
  expect(()=>normalizedManualSql('public','places',{op:'raw_sql',sql:'DROP TABLE places'})).toThrow();
 });
 it('resolves one project source for explicit query group and nested descendants',()=>{
  const draft:ProjectDraft={title:'p',sources:[{kind:'catalog',id:'source',source_id:'db',table_id:'places'}],nodes:[{kind:'group',id:'q',title:'q',query_source_id:'source',children:[{kind:'group',id:'inner',title:'inner',children:[]}]}]};
  const group=draft.nodes[0];if(group.kind!=='group')throw Error('fixture');
  expect(manualAlias(group,draft)).toBe('source');expect(manualAlias(group.children[0],draft)).toBe('source');
 });
 it('validates the actual server result against source geometry and typed fields, without rewriting the filter',()=>{
  const columns:FilterColumn[]=[{name:'enabled',kind:'boolean',operators:['eq']},{name:'id',kind:'text',operators:['eq','ne']}];
  const filter={op:'and',children:[{op:'eq',column:'enabled',value:true},{op:'ne',column:'id',value:'x'}]};
  const raw={executed:false,filter,template:{sql:'SELECT * FROM registered WHERE enabled = $1'},geometry_column:'geom'};
  const result=validatedManualResult(raw,columns,'geom');expect(result.filter).toBe(filter);expect(result.executed).toBe(false);
  expect(()=>validatedManualResult({...raw,executed:true},columns,'geom')).toThrow();
  expect(()=>validatedManualResult({...raw,geometry_column:'other'},columns,'geom')).toThrow();
  expect(()=>validatedManualResult({...raw,filter:{op:'eq',column:'not_registered',value:1}},columns,'geom')).toThrow();
  expect(()=>validatedManualResult({...raw,filter:{op:'eq',column:'enabled',value:'not boolean'}},columns,'geom')).toThrow();
  expect(()=>validatedManualResult({executed:false,template:{sql:'SELECT *'}},columns,'geom')).toThrow();
 });
 it('counts UTF-8 bytes and inserts quoted identifier text only',()=>{
  expect(manualSqlBytes('я'.repeat(4096))).toBe(MANUAL_SQL_MAX_BYTES);
  expect(manualSqlBytes('я'.repeat(4097))).toBeGreaterThan(MANUAL_SQL_MAX_BYTES);
  expect(quotedManualColumn('id"unsafe')).toBe('"id""unsafe"');
 });

});
