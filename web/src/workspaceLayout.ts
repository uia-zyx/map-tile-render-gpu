export type DockSide='left'|'right';
export type DockLayout={left:number;right:number;leftOpen:boolean;rightOpen:boolean};
export const DESKTOP_MIN=851,MAP_MIN=280,DIVIDER=8;
export const DOCK_DEFAULT:DockLayout={left:284,right:324,leftOpen:true,rightOpen:true};
export const DOCK_LIMITS={left:{min:224,max:440},right:{min:280,max:520}} as const;
const bound=(n:number,min:number,max:number)=>Math.max(min,Math.min(max,n));
export function readDockLayout(raw:string|null):DockLayout{
 try{const x=JSON.parse(raw??'null');if(!x||typeof x!=='object')return {...DOCK_DEFAULT};
 return {left:typeof x.left==='number'&&Number.isFinite(x.left)?bound(x.left,DOCK_LIMITS.left.min,DOCK_LIMITS.left.max):DOCK_DEFAULT.left,
 right:typeof x.right==='number'&&Number.isFinite(x.right)?bound(x.right,DOCK_LIMITS.right.min,DOCK_LIMITS.right.max):DOCK_DEFAULT.right,
 leftOpen:typeof x.leftOpen==='boolean'?x.leftOpen:true,rightOpen:typeof x.rightOpen==='boolean'?x.rightOpen:true};}catch{return {...DOCK_DEFAULT};}
}
export function effectiveDockWidths(layout:DockLayout,windowWidth:number){
 let left=layout.leftOpen?bound(layout.left,DOCK_LIMITS.left.min,DOCK_LIMITS.left.max):0;
 let right=layout.rightOpen?bound(layout.right,DOCK_LIMITS.right.min,DOCK_LIMITS.right.max):0;
 const space=Math.max(0,windowWidth-MAP_MIN-DIVIDER*(Number(layout.leftOpen)+Number(layout.rightOpen)));
 const excess=Math.max(0,left+right-space);
 if(excess>0){const leftRoom=layout.leftOpen?left-DOCK_LIMITS.left.min:0,rightRoom=layout.rightOpen?right-DOCK_LIMITS.right.min:0,total=leftRoom+rightRoom;
 if(total>0){left-=Math.min(leftRoom,excess*leftRoom/total);right-=Math.min(rightRoom,excess*rightRoom/total);}}
 return {left:Math.floor(left),right:Math.floor(right)};
}
export function resizeDock(layout:DockLayout,width:number,side:DockSide,desired:number):DockLayout{
 const effective=effectiveDockWidths(layout,width),other=side==='left'?'right':'left';
 const maximum=Math.max(DOCK_LIMITS[side].min,Math.min(DOCK_LIMITS[side].max,width-MAP_MIN-DIVIDER*(Number(layout.leftOpen)+Number(layout.rightOpen))-effective[other]));
 return {...layout,[side]:Math.round(bound(desired,DOCK_LIMITS[side].min,maximum))};
}
export function zoomTrack(min:number,max:number,current:number){
 const lo=bound(Math.round(min),0,22),hi=bound(Math.round(max),lo,22),z=bound(Math.round(current),0,22);
 return {start:lo/23*100,width:(hi-lo+1)/23*100,marker:(z+.5)/23*100,visible:z>=lo&&z<=hi};
}
