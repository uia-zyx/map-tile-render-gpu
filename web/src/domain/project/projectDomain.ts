import type {ProjectDraft,ProjectNode,Layer,CatalogNode} from '../types';
/** Declared drawing geometry is known even before it has any features.
 * This adjusts only editor/legend presentation: feature_count, geometry
 * metadata from nonempty scenes and the native render stack remain intact. */
export function declaredDrawingLayers(draft:ProjectDraft|null,layers:Layer[]):Layer[]{
 if(!draft)return layers;
 const kinds={point:'Point',line:'LineString',polygon:'Polygon'} as const;
 const sourceTypes=new Map<string,string>(),types=new Map<string,string>();
 for(const source of draft.sources)if(source.kind==='drawing'){if(source.host_layer_id)types.set(source.host_layer_id,kinds[source.geometry]);else sourceTypes.set(source.id,kinds[source.geometry]);}
 if(!sourceTypes.size&&!types.size)return layers;
 const visit=(nodes:ProjectNode[])=>{for(const node of nodes){if(node.kind==='group')visit(node.children);else{const type=sourceTypes.get(node.source_id);if(type)types.set(node.id,type);}}};
 visit(draft.nodes);
 return layers.map(layer=>{
  const declared=types.get(layer.id),known=!!layer.geometry_type&&!/geometry|collection|mixed|unknown|empty/i.test(layer.geometry_type);
  return declared&&(layer.feature_count===0||!known)&&layer.geometry_type!==declared?{...layer,geometry_type:declared}:layer;
 });
}
/** Preserve source aliases, inherited filters and the positions of empty nodes.
 * Only nodes represented in the current paint stack are sorted within siblings. */
export function mergeProjectLayers(draft:ProjectDraft,layers:Layer[]):ProjectDraft {
 const byId=new Map(layers.map((l,i)=>[l.id,{l,i}]));
 const rank=(node:ProjectNode):number=>node.kind==='layer'?(byId.get(node.id)?.i??Number.MAX_SAFE_INTEGER):Math.min(...node.children.map(rank),Number.MAX_SAFE_INTEGER);
 const update=(nodes:ProjectNode[]):ProjectNode[]=>{
  const mapped=nodes.map(node=>{
   if(node.kind==='group')return {...node,children:update(node.children)};
   const l=byId.get(node.id)?.l;if(!l)return node;
   return {...node,style:l.override??l.style??node.style,visible:l.visible,opacity:l.opacity,...(l.blend_mode===undefined?{}:{blend_mode:l.blend_mode})};
  });
  const ordered=mapped.filter(n=>rank(n)<Number.MAX_SAFE_INTEGER).sort((a,b)=>rank(a)-rank(b));let index=0;
  return mapped.map(n=>rank(n)<Number.MAX_SAFE_INTEGER?ordered[index++]:n);
 };
 return {...draft,nodes:update(draft.nodes)};
}
/** Reorder a node with another direct sibling, never silently reparent it.
 * In the paint stack empty groups have no layer to move across; the structure
 * editor can move them explicitly. */
export function moveProjectSibling(nodes:ProjectNode[],id:string,delta:number,skipEmpty=false):ProjectNode[]{
 if(delta!==-1&&delta!==1)return nodes;
 const i=nodes.findIndex(n=>n.id===id);
 if(i>=0){
  let j=i+delta;
  while(skipEmpty&&j>=0&&j<nodes.length&&nodes[j].kind==='group'&&!projectOrder([nodes[j]]).length)j+=delta;
  if(j<0||j>=nodes.length)return nodes;
  const next=[...nodes];[next[i],next[j]]=[next[j],next[i]];return next;
 }
 for(let k=0;k<nodes.length;k++){
  const n=nodes[k];if(n.kind!=='group')continue;
  const children=moveProjectSibling(n.children,id,delta,skipEmpty);
  if(children!==n.children){const next=[...nodes];next[k]={...n,children};return next;}
 }
 return nodes;
}
export function moveProjectLayer(draft:ProjectDraft,layers:Layer[],id:string,delta:number):Layer[]{
 const tree=mergeProjectLayers(draft,layers).nodes;
 const moved=moveProjectSibling(tree,id,delta,true);
 if(moved===tree)return layers;
 const order=new Map(projectOrder(moved).map((layerId,index)=>[layerId,index]));
 return [...layers].sort((a,b)=>(order.get(a.id)??Number.MAX_SAFE_INTEGER)-(order.get(b.id)??Number.MAX_SAFE_INTEGER));
}
export function projectTree(nodes:ProjectNode[]):CatalogNode[]{
 return nodes.map(n=>n.kind==='group'?{kind:'group',id:n.id,title:n.title,query_source_id:n.query_source_id,filter:n.filter,children:projectTree(n.children)}:{kind:'layer',layer_id:n.id,filter:n.filter});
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
 const source=draft.sources.find(s=>s.id===hit.node.source_id);if(!source||source.kind==='asset'||source.kind==='drawing')return null;
 if(source.kind==='catalog'&&(source.source_id!==layer.source_id||source.table_id!==layer.table_id))return null;
 return {source_id:layer.source_id,table_id:layer.table_id,filters:hit.filters,configured:source.kind==='configured'};
}
