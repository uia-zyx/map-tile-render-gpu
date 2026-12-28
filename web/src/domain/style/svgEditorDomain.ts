/** Native editable SVG subset. Never inject an imported SVG into the DOM. */
import {flattenIconPath} from "./svgPathImport";
export type Point=[number,number];
export type ShapeKind='rect'|'ellipse'|'line'|'path';
export type Tool='select'|'circle'|ShapeKind;
export type ShapeStyle={stroke:string|null;fill:string|null;width:number};
export type Shape=ShapeStyle&{id:number;kind:ShapeKind;points:Point[];angle:number};
export type Document=Shape[];
export type History={past:Document[];present:Document;future:Document[]};
export const EDGE=64,MAX_SHAPES=64,MAX_PATH_POINTS=180,MAX_TOTAL_POINTS=1536,MAX_HISTORY=32,MAX_SVG_BYTES=64*1024;
export const INITIAL_STYLE:ShapeStyle={stroke:'#427044',fill:null,width:2};
const finite=(v:number)=>Number.isFinite(v),round=(v:number)=>Math.round(v*100)/100,roundHalf=(v:number)=>Math.round(v*1000)/1000;
export const clamp=(n:number,min:number,max:number)=>Math.max(min,Math.min(max,n));
export const normalizedAngle=(a:number)=>round((a%360+360)%360)%360;
const color=(v:unknown):v is string|null=>v===null||typeof v==='string'&&/^#[a-fA-F0-9]{6}$/.test(v);
export const countPoints=(doc:Document)=>doc.reduce((n,s)=>n+s.points.length,0);
export const bounds=(s:Shape)=>{const xs=s.points.map(p=>p[0]),ys=s.points.map(p=>p[1]),x0=Math.min(...xs),x1=Math.max(...xs),y0=Math.min(...ys),y1=Math.max(...ys);return {x0,y0,x1,y1,w:x1-x0,h:y1-y0,cx:(x0+x1)/2,cy:(y0+y1)/2};};
export const center=(s:Shape):Point=>{const b=bounds(s);return [b.cx,b.cy];};
export function rotatePoint(point:Point,pivot:Point,angle:number):Point{const a=angle*Math.PI/180,dx=point[0]-pivot[0],dy=point[1]-pivot[1];return [pivot[0]+Math.cos(a)*dx-Math.sin(a)*dy,pivot[1]+Math.sin(a)*dx+Math.cos(a)*dy];}
export function normalizeShape(s:Shape):Shape|null{
 if(!Number.isSafeInteger(s.id)||s.id<1||!['rect','ellipse','line','path'].includes(s.kind)||!Array.isArray(s.points)||s.points.length<2||s.points.length>(s.kind==='path'?MAX_PATH_POINTS:2)||!color(s.stroke)||!color(s.fill)||(!s.stroke&&!s.fill)||s.kind==='line'&&!s.stroke||s.kind==='line'&&s.fill!==null||!finite(s.width)||s.width<.5||s.width>12||!finite(s.angle))return null;
 const points:Point[]=[];
 for(const p of s.points){if(!Array.isArray(p)||p.length!==2||!p.every(v=>finite(v)&&v>=0&&v<=EDGE))return null;points.push([round(p[0]),round(p[1])]);}
 const shape={...s,points,angle:normalizedAngle(s.angle),width:round(s.width),fill:s.fill?.toLowerCase()??null,stroke:s.stroke?.toLowerCase()??null};
 const b=bounds(shape);if(s.kind==='rect'||s.kind==='ellipse'){if(b.w<.5||b.h<.5)return null;}else if(Math.hypot(b.w,b.h)<.5)return null;
 if(shape.kind==='path'&&shape.fill&&shape.points.length<3)return null;
 return shape;
}
export function normalizeDocument(doc:Document):Document|null{
 if(!Array.isArray(doc)||doc.length>MAX_SHAPES)return null;
 const ids=new Set<number>(),out:Document=[];let total=0;
 for(const s of doc){if(!s||typeof s!=='object')return null;const shape=normalizeShape(s);if(!shape||ids.has(shape.id))return null;total+=shape.points.length;if(total>MAX_TOTAL_POINTS)return null;ids.add(shape.id);out.push(shape);}
 return out;
}
export function makeShape(tool:Exclude<Tool,'select'>,id:number,points:Point[],style:ShapeStyle,angle=0):Shape|null{
 if(points.length<2)return null;
 let p:Point[]=points;
 if(tool==='circle'){
  const [a,b]=points,dirX=b[0]>=a[0]?1:-1,dirY=b[1]>=a[1]?1:-1;
  const length=Math.min(Math.max(Math.abs(b[0]-a[0]),Math.abs(b[1]-a[1])),dirX>0?EDGE-a[0]:a[0],dirY>0?EDGE-a[1]:a[1]);
  p=[a,[a[0]+dirX*length,a[1]+dirY*length]];
 }
 return normalizeShape({id,kind:tool==='circle'?'ellipse':tool,points:p,...style,fill:tool==='line'?null:style.fill,stroke:tool==='line'?style.stroke??'#000000':style.stroke,angle});
}
export function translateShape(s:Shape,dx:number,dy:number):Shape{
 const b=bounds(s),x=clamp(dx,-b.x0,EDGE-b.x1),y=clamp(dy,-b.y0,EDGE-b.y1);
 return normalizeShape({...s,points:s.points.map(p=>[round(p[0]+x),round(p[1]+y)])})??s;
}
/** Resize around the existing center, before applying the rotation.
 * Degenerate horizontal/vertical lines keep their orientation. */
export function resizeShape(s:Shape,width:number,height:number):Shape{
 const b=bounds(s),w=b.w<.01?0:clamp(width,.5,Math.min(EDGE,2*Math.min(b.cx,EDGE-b.cx))),h=b.h<.01?0:clamp(height,.5,Math.min(EDGE,2*Math.min(b.cy,EDGE-b.cy)));
 return normalizeShape({...s,points:s.points.map(p=>[round(b.cx+(b.w?(p[0]-b.cx)*w/b.w:0)),round(b.cy+(b.h?(p[1]-b.cy)*h/b.h:0))])})??s;
}
export const rotateShape=(s:Shape,angle:number)=>normalizeShape({...s,angle})??s;
/** Line/path vertices are edited in visible canvas coordinates. When bounds
 * change, compensate the rotation center shift so untouched points stay put. */
export const hasVertices=(s:Shape)=>s.kind==='line'||s.kind==='path';
export function vertexPosition(s:Shape,index:number):Point{
 return rotatePoint(s.points[index],center(s),s.angle);
}
function withVertices(s:Shape,points:Point[]):Shape|null{
 const oldCenter=center(s),newCenter=center({...s,points});
 const delta:Point=[oldCenter[0]-newCenter[0],oldCenter[1]-newCenter[1]];
 const rotatedDelta=rotatePoint(delta,[0,0],s.angle);
 // New center is different; translate the entire local model by (I-R)delta.
 const shift:Point=[delta[0]-rotatedDelta[0],delta[1]-rotatedDelta[1]];
 const moved:Point[]=points.map(p=>[round(p[0]+shift[0]),round(p[1]+shift[1])]);
 return normalizeShape({...s,points:moved});
}
export function moveVertex(s:Shape,index:number,target:Point):Shape|null{
 if(!hasVertices(s)||!Number.isInteger(index)||index<0||index>=s.points.length||!target.every(finite))return null;
 const local=rotatePoint(target,center(s),-s.angle);
 return withVertices(s,s.points.map((p,i)=>i===index?local:p));
}
export function insertVertex(s:Shape,index:number):{shape:Shape;index:number}|null{
 if(s.kind!=='path'||!Number.isInteger(index)||index<0||index>=s.points.length||s.points.length>=MAX_PATH_POINTS)return null;
 // At the last node of an open path, split the preceding segment instead.
 const before=index===s.points.length-1&&!s.fill?index-1:index;
 const after=(before+1)%s.points.length,a=s.points[before],b=s.points[after];
 const point:Point=[round((a[0]+b[0])/2),round((a[1]+b[1])/2)];
 if((a[0]===point[0]&&a[1]===point[1])||(b[0]===point[0]&&b[1]===point[1]))return null;
 const next=before+1,points=[...s.points.slice(0,next),point,...s.points.slice(next)];
 const shape=withVertices(s,points);return shape?{shape,index:next}:null;
}
export function removeVertex(s:Shape,index:number):Shape|null{
 if(s.kind!=='path'||!Number.isInteger(index)||index<0||index>=s.points.length||s.points.length<=(s.fill?3:2))return null;
 return withVertices(s,s.points.filter((_,i)=>i!==index));
}

export function reorder(doc:Document,id:number,delta:-1|1){const i=doc.findIndex(s=>s.id===id),j=i+delta;if(i<0||j<0||j>=doc.length)return doc;const out=[...doc];[out[i],out[j]]=[out[j],out[i]];return out;}
export function createHistory(present:Document=[]):History{return {past:[],present,future:[]};}
export function commitHistory(history:History,next:Document):History{
 const doc=normalizeDocument(next);if(!doc||JSON.stringify(history.present)===JSON.stringify(doc))return history;
 return {past:[...history.past,history.present].slice(-MAX_HISTORY),present:doc,future:[]};
}
export function undoHistory(h:History):History{return !h.past.length?h:{past:h.past.slice(0,-1),present:h.past.at(-1)!,future:[h.present,...h.future].slice(0,MAX_HISTORY)};}
export function redoHistory(h:History):History{return !h.future.length?h:{past:[...h.past,h.present].slice(-MAX_HISTORY),present:h.future[0],future:h.future.slice(1)};}
export function shapeAttributes(s:Shape):Record<string,string|number>{
 const b=bounds(s),a=s.points[0],z=s.points.at(-1)!;
 const common:Record<string,string|number>={stroke:s.stroke??'none',fill:s.fill??'none',strokeWidth:s.width,strokeLinecap:'round',strokeLinejoin:'round'};
 if(s.angle)common.transform=`rotate(${s.angle} ${roundHalf(b.cx)} ${roundHalf(b.cy)})`;
 switch(s.kind){
  case 'rect':return {...common,x:b.x0,y:b.y0,width:round(b.w),height:round(b.h)};
  case 'ellipse':return {...common,cx:roundHalf(b.cx),cy:roundHalf(b.cy),rx:roundHalf(b.w/2),ry:roundHalf(b.h/2)};
  case 'line':return {...common,x1:a[0],y1:a[1],x2:z[0],y2:z[1]};
  case 'path':return {...common,d:s.points.map((p,i)=>(i?'L':'M')+p.join(' ')).join(' ')+(s.fill?' Z':'')};
 }
}
/** Serialize bounded, normalized numeric data and allowlisted hex colors only. */
export function shapesSvg(doc:Document):string{
 const valid=normalizeDocument(doc);if(!valid)throw Error('Недопустимая фигура или слишком сложный рисунок.');
 const svg='<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">'+valid.map(shape=>`<${shape.kind} ${Object.entries(shapeAttributes(shape)).map(([k,v])=>`${k.replace(/[A-Z]/g,m=>'-'+m.toLowerCase())}="${v}"`).join(' ')}/>`).join('')+'</svg>';
 if(new TextEncoder().encode(svg).length>MAX_SVG_BYTES)throw Error('SVG превышает 64 КиБ.');
 return svg;
}
/** Import only the round-trippable editor subset. Other safe static SVG files
 * remain available via the existing raw upload/normalization tab. DOMParser
 * output is inspected, never attached to the document or rendered directly. */
export function parseEditableSvg(xml:string):Document{
 const rejected=()=>{throw Error('SVG не входит в редактируемый набор. Откройте его как статическое изображение во вкладке загрузки.');};
 if(new TextEncoder().encode(xml).length>MAX_SVG_BYTES||/[&]|<!|<\?/.test(xml))return rejected() as never;
 const doc=new DOMParser().parseFromString(xml,'image/svg+xml'),root=doc.documentElement;
 const ns='http://www.w3.org/2000/svg';
 if(root.localName!=='svg'||root.namespaceURI!==ns||root.getAttribute('width')!=='64'||root.getAttribute('height')!=='64'||root.getAttribute('viewBox')!=='0 0 64 64'||root.children.length>MAX_SHAPES)return rejected() as never;
 const rootAllowed=new Set(['xmlns','width','height','viewBox']);
 if(Array.from(root.attributes).some(a=>!rootAllowed.has(a.name)))return rejected() as never;
 const shapes:Document=[],number=(v:string|null):number=>{if(v===null||!/^\d+(?:\.\d{1,3})?$/.test(v))return rejected() as never;const n=Number(v);if(!finite(n)||n>EDGE) return rejected() as never;return n;};
 for(const node of Array.from(root.childNodes)){
  if(node.nodeType===3&&!(node.textContent??'').trim())continue;
  if(node.nodeType!==1)return rejected() as never;
  const e=node as Element,kind=e.localName as ShapeKind;
  if(e.namespaceURI!==ns||e.childNodes.length||!['rect','ellipse','line','path'].includes(kind))return rejected() as never;
  const keys:Record<ShapeKind,string[]>={rect:['x','y','width','height'],ellipse:['cx','cy','rx','ry'],line:['x1','y1','x2','y2'],path:['d']};
  const allowed=new Set(['stroke','fill','stroke-width','stroke-linecap','stroke-linejoin','transform',...keys[kind]]);
  if(Array.from(e.attributes).some(a=>a.namespaceURI!==null||!allowed.has(a.name)))return rejected() as never;
  if(e.getAttribute('stroke-linecap')!=='round'||e.getAttribute('stroke-linejoin')!=='round')return rejected() as never;
  const parseColor=(v:string|null)=>v==='none'?null:v!==null&&color(v)?v:rejected() as never;
  const stroke=parseColor(e.getAttribute('stroke')),fill=parseColor(e.getAttribute('fill')),width=number(e.getAttribute('stroke-width'));
  const n=(name:string)=>number(e.getAttribute(name));
  let points:Point[];
  if(kind==='rect'){const x=n('x'),y=n('y');points=[[x,y],[round(x+n('width')),round(y+n('height'))]];}
  else if(kind==='ellipse'){const x=n('cx'),y=n('cy'),rx=n('rx'),ry=n('ry');points=[[round(x-rx),round(y-ry)],[round(x+rx),round(y+ry)]];}
  else if(kind==='line'){points=[[n('x1'),n('y1')],[n('x2'),n('y2')]];}
  else {
   const d=e.getAttribute('d')??'',command=/([ML])(\d+(?:\.\d{1,3})?) (\d+(?:\.\d{1,3})?)/g;
   const tokens=Array.from(d.matchAll(command));
   points=tokens.map(m=>[number(m[2]),number(m[3])]);
   if(tokens.length<2||tokens[0][1]!=='M'||tokens.slice(1).some(m=>m[1]!=='L')||tokens.map(m=>m[0]).join(' ')+(fill?' Z':'')!==d)return rejected() as never;
  }
  const shape:Shape={id:shapes.length+1,kind,points,angle:0,stroke,fill,width};
  const transform=e.getAttribute('transform');
  if(transform!==null){const m=/^rotate\((\d+(?:\.\d{1,3})?) (\d+(?:\.\d{1,3})?) (\d+(?:\.\d{1,3})?)\)$/.exec(transform);if(!m||Number(m[1])>=360)return rejected() as never;
    const c=center(shape);if(Math.abs(number(m[2])-c[0])>.02||Math.abs(number(m[3])-c[1])>.02)return rejected() as never;shape.angle=Number(m[1]);
  }
  const valid=normalizeShape(shape);if(!valid)return rejected() as never;shapes.push(valid);
 }
 const clean=normalizeDocument(shapes);
 if(!clean||!clean.length)return rejected() as never;
 return clean;
}

/** Common flat icon subset: center in the canonical square artboard, preserving aspect
 * ratio. Deliberately rejects unsupported markup rather than approximating curves,
 * groups, links, effects, arcs, or multiple subpaths. Supported cubic/quadratic curves are converted to bounded editable vertices. Parsed SVG is never inserted into DOM. */
export function parseFlatIconSvg(xml:string):Document {
 const fail=():never=>{throw Error('SVG не входит в редактируемый набор. Откройте его как статическое изображение во вкладке загрузки.');};
 if(new TextEncoder().encode(xml).length>MAX_SVG_BYTES||/[&]|<!|<\?/.test(xml))return fail();
 const root=new DOMParser().parseFromString(xml,'image/svg+xml').documentElement,ns='http://www.w3.org/2000/svg';
 if(root.localName!=='svg'||root.namespaceURI!==ns||!root.children.length||root.children.length>MAX_SHAPES)return fail();
 if(Array.from(root.attributes).some(a=>!['xmlns','width','height','viewBox'].includes(a.name)))return fail();
 const numeric=(text:string|null)=>{if(text===null||!/^[-+]?(?:\d+(?:\.\d+)?|\.\d+)$/.test(text.trim()))return fail();const x=Number(text);if(!finite(x)||Math.abs(x)>1e6)return fail();return x;};
 const list=(text:string)=>text.trim().split(/[\s,]+/).map(numeric);
 const vb=list(root.getAttribute('viewBox')??'');
 if(vb.length!==4||vb[2]<=0||vb[3]<=0)return fail();
 // Width/height are only accepted when numeric and consistent with default aspect fitting.
 for(const k of ['width','height'])if(root.hasAttribute(k)&&numeric(root.getAttribute(k))<=0)return fail();
 const scale=EDGE/Math.max(vb[2],vb[3]),dx=(EDGE-vb[2]*scale)/2,dy=(EDGE-vb[3]*scale)/2;
 const p=(x:number,y:number):Point=>[round((x-vb[0])*scale+dx),round((y-vb[1])*scale+dy)];
 const paint=(v:string|null,defaultColor:string|null)=>{if(v===null)return defaultColor;if(v==='none')return null;if(!/^#[a-fA-F0-9]{3}(?:[a-fA-F0-9]{3})?$/.test(v))return fail();return v.length===4?'#'+v.slice(1).split('').map(x=>x+x).join(''):v;};
 const result:Document=[];
 for(const node of Array.from(root.childNodes)){
  if(node.nodeType===3&&!(node.textContent??'').trim())continue;
  if(node.nodeType!==1)return fail();
  const e=node as Element,k=e.localName,coords:Record<string,string[]>={rect:['x','y','width','height'],circle:['cx','cy','r'],ellipse:['cx','cy','rx','ry'],line:['x1','y1','x2','y2'],polygon:['points'],polyline:['points'],path:['d']};
  if(e.namespaceURI!==ns||e.childNodes.length||!Object.hasOwn(coords,k)||Array.from(e.attributes).some(a=>a.namespaceURI!==null||!['fill','stroke','stroke-width','stroke-linecap','stroke-linejoin',...coords[k]].includes(a.name)))return fail();
  if(e.hasAttribute('stroke-linecap')&&e.getAttribute('stroke-linecap')!=='round'||e.hasAttribute('stroke-linejoin')&&e.getAttribute('stroke-linejoin')!=='round')return fail();
  const stroke=paint(e.getAttribute('stroke'),null),fill=k==='line'?null:paint(e.getAttribute('fill'),'#000000');
  // Do not change SVG default butt/miter stroke appearance on polylines or rectangles.
  if(stroke&&((k==='line'||k==='polyline'||k==='path')&&e.getAttribute('stroke-linecap')!=='round'||['rect','polygon','polyline','path'].includes(k)&&e.getAttribute('stroke-linejoin')!=='round'))return fail();
  const width=stroke?numeric(e.getAttribute('stroke-width')??'1')*scale:1;
  const n=(name:string,def?:number)=>e.hasAttribute(name)?numeric(e.getAttribute(name)):def===undefined?fail():def;
  let points:Point[],kind:ShapeKind;
  if(k==='rect'){const x=n('x',0),y=n('y',0),w=n('width'),h=n('height');if(w<=0||h<=0)return fail();points=[p(x,y),p(x+w,y+h)];kind='rect';}
  else if(k==='circle'||k==='ellipse'){const x=n('cx',0),y=n('cy',0),rx=n(k==='circle'?'r':'rx'),ry=k==='circle'?rx:n('ry');if(rx<=0||ry<=0)return fail();points=[p(x-rx,y-ry),p(x+rx,y+ry)];kind='ellipse';}
  else if(k==='line'){points=[p(n('x1',0),n('y1',0)),p(n('x2',0),n('y2',0))];kind='line';}
  else if(k==='path'){const converted=flattenIconPath(e.getAttribute('d')??'',p,MAX_PATH_POINTS);if(!converted||!converted.closed&&stroke&&fill)return fail();points=converted.points;if(converted.closed&&!fill)points.push(points[0]);kind='path';}
  else{const values=list(e.getAttribute('points')??'');if(values.length%2||values.length<(k==='polygon'?6:4)||values.length>2*MAX_PATH_POINTS)return fail();points=[];for(let i=0;i<values.length;i+=2)points.push(p(values[i],values[i+1]));if(k==='polygon'&&!fill)points.push(points[0]);if(k==='polyline'&&fill)return fail();kind='path';}
  const shape=normalizeShape({id:result.length+1,kind,points,angle:0,stroke,fill,width});
  if(!shape)return fail();result.push(shape);
 }
 const clean=normalizeDocument(result);if(!clean?.length)return fail();return clean;
}
