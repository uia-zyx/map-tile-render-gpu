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
