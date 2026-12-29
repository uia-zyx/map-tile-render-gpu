import type {ProjectSource,ProjectNode} from '../types';
import {bindingFor,flatNodes,type ActiveInputs} from './projectEditDomain';
/** Presentation grouping only: aliases remain distinct authorization/query
 * bindings, even when they point to the same table with different filters. */
export type SourceGroupKind='postgis'|'file'|'drawing'|'generated'|'configured';
export type SourceGroup={key:string;kind:SourceGroupKind;title:string;subtitle:string;aliases:ProjectSource[];dependents:Extract<ProjectNode,{kind:'layer'}>[]};
const key=(...parts:string[])=>JSON.stringify(parts);
export function groupProjectSources(sources:ProjectSource[],inputs:ActiveInputs|null,nodes:ProjectNode[]):SourceGroup[]{
 const groups=new Map<string,SourceGroup>();
 for(const source of sources){
  if(source.kind==='drawing'&&source.host_layer_id)continue;
  const configured=source.kind==='configured'?inputs?.configured.find(l=>l.id===source.layer_id):undefined;
  const binding=bindingFor(source,inputs),catalogSource=binding?inputs?.catalog.sources.find(c=>c.id===binding.source_id):undefined,table=binding?catalogSource?.tables.find(t=>t.id===binding.table_id):undefined;
  let group:Omit<SourceGroup,'aliases'|'dependents'>;
  if(binding&&table){group={key:key('postgis',binding.source_id,table.schema,table.table,table.geometry_column),kind:'postgis',title:table.table,subtitle:`${catalogSource!.title} · ${table.schema}.${table.table} · ${table.geometry_column}`};}
  else if(binding){group={key:key('catalog-binding',binding.source_id,binding.table_id),kind:'postgis',title:binding.table_id,subtitle:catalogSource?.title??binding.source_id};}
  else if(source.kind==='asset'){group={key:key('asset',source.path),kind:'file',title:source.path.split('/').pop()??source.id,subtitle:source.path};}
  else if(source.kind==='drawing'){group={key:key('drawing',source.id),kind:'drawing',title:source.id,subtitle:''};}
  else if(configured?.data_source_key&&configured.data_source_kind){group={key:key('configured-file',configured.data_source_kind,configured.data_source_key),kind:configured.data_source_kind,title:configured.data_source_name??configured.title,subtitle:''};}
  else{group={key:key('configured-layer',source.kind==='configured'?source.layer_id:source.id),kind:'configured',title:configured?.title??(source.kind==='configured'?source.layer_id:source.id),subtitle:source.id};}
  const existing=groups.get(group.key);if(existing)existing.aliases.push(source);else groups.set(group.key,{...group,aliases:[source],dependents:[]});
 }
 const owner=new Map<string,SourceGroup>();for(const g of groups.values())for(const alias of g.aliases)owner.set(alias.id,g);
 for(const {node} of flatNodes(nodes))if(node.kind==='layer')owner.get(node.source_id)?.dependents.push(node);
 return [...groups.values()];
}
export function sourceGroupMatches(group:SourceGroup,query:string,label:string){
 const needle=query.trim().toLocaleLowerCase();return !needle||[group.title,group.subtitle,label,...group.aliases.map(s=>s.id),...group.dependents.flatMap(n=>[n.id,n.title])].some(value=>value.toLocaleLowerCase().includes(needle));
}
