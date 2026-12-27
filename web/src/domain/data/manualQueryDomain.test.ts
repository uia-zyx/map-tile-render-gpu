import {describe,it,expect} from 'vitest';
import {normalizedManualSql,manualAlias} from './manualQueryDomain';
import type {ProjectDraft} from '../types';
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
});
