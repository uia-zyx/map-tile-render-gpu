/** A normalized SQL-WHERE editor draft only. Server parses and validates it;
 * text is never interpolated into a database query or persisted as executable SQL. */
import {restoreFilter} from './filterDomain';
import type {ProjectDraft,ProjectNode} from '../types';
import {flatNodes,querySourceForParent} from '../project/projectEditDomain';
const quote=(v:string)=>'"'+v.replace(/"/g,'""')+'"';
const scalar=(value:string)=>"'"+value.replace(/'/g,"''")+"'";
export function normalizedManualSql(schema:string,table:string,raw:unknown):string{
 const head='SELECT * FROM '+quote(schema)+'.'+quote(table);
 if(raw==null)return head+';';
 // Restore first to reject corrupt or non-roundtrippable saved values.
 restoreFilter(raw);
 function expr(v:unknown):string{
  const c=v as {op:string;column?:string;value?:unknown;children?:unknown[]};
  if(c.op==='and'||c.op==='or')return '('+c.children!.map(expr).join(c.op==='and'?' AND ':' OR ')+')';
  const col=quote(c.column!);
  if(c.op==='is_null'||c.op==='is_not_null')return col+(c.op==='is_null'?' IS NULL':' IS NOT NULL');
  const op=({eq:'=',ne:'<>',lt:'<',lte:'<=',gt:'>',gte:'>='} as Record<string,string>)[c.op];
  const value=typeof c.value==='string'?scalar(c.value):typeof c.value==='boolean'?(c.value?'TRUE':'FALSE'):String(c.value);
  return col+' '+op+' '+value;
 }
 return head+'\nWHERE '+expr(raw)+';';
}
export function manualAlias(node:ProjectNode|undefined,draft:ProjectDraft):string|undefined{
 if(!node)return undefined;
 if(node.kind==='layer')return node.source_id;
 const entry=flatNodes(draft.nodes).find(f=>f.node.id===node.id);
 return node.query_source_id??querySourceForParent(draft.nodes,entry?.parent??null);
}
