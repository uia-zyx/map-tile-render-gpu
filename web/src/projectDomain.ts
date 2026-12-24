import type {ProjectDraft,ProjectNode,Layer,CatalogNode} from './types';
/** Preserve source aliases and inherited filters. Reorder within the existing
 * hierarchy, with groups ordered by their first visible member in the studio. */
export function mergeProjectLayers(draft:ProjectDraft,layers:Layer[]):ProjectDraft {
 const byId=new Map(layers.map((l,i)=>[l.id,{l,i}]));
 const rank=(node:ProjectNode):number=>node.kind==='layer'?(byId.get(node.id)?.i??Number.MAX_SAFE_INTEGER):Math.min(...node.children.map(rank),Number.MAX_SAFE_INTEGER);
 const update=(nodes:ProjectNode[]):ProjectNode[]=>nodes.map(node=>{
  if(node.kind==='group')return {...node,children:update(node.children)};
  const l=byId.get(node.id)?.l;if(!l)return node;
  return {...node,style:l.override??l.style??node.style,visible:l.visible,opacity:l.opacity};
 }).sort((a,b)=>rank(a)-rank(b));
 return {...draft,nodes:update(draft.nodes)};
}
export function projectTree(nodes:ProjectNode[]):CatalogNode[]{
 return nodes.map(n=>n.kind==='group'?{kind:'group',id:n.id,title:n.title,filter:n.filter,children:projectTree(n.children)}:{kind:'layer',layer_id:n.id,filter:n.filter});
}

export function projectOrder(nodes:ProjectNode[]):string[]{return nodes.flatMap(n=>n.kind==='group'?projectOrder(n.children):[n.id]);}

/** Only the server-resolved catalog binding of the selected active leaf is
 * used for project metadata. No fallback to a similarly named global layer. */
export function projectMetadataRef(draft:ProjectDraft|null,layer:Layer){
 if(!draft||!layer.source_id||!layer.table_id)return null;
 type FilterEntry={title:string;filter:unknown};
 function visit(nodes:ProjectNode[],parents:FilterEntry[]):{node:Extract<ProjectNode,{kind:'layer'}>;filters:FilterEntry[]}|null{
  for(const node of nodes){
   const filters=node.filter==null?parents:[...parents,{title:node.title,filter:node.filter}];
   if(node.kind==='layer'&&node.id===layer.id)return {node,filters};
   if(node.kind==='group'){const hit=visit(node.children,filters);if(hit)return hit;}
  }
  return null;
 }
 const hit=visit(draft.nodes,[]);if(!hit)return null;
 const source=draft.sources.find(s=>s.id===hit.node.source_id);if(!source||source.kind==='asset')return null;
 if(source.kind==='catalog'&&(source.source_id!==layer.source_id||source.table_id!==layer.table_id))return null;
 return {source_id:layer.source_id,table_id:layer.table_id,filters:hit.filters,configured:source.kind==='configured'};
}
