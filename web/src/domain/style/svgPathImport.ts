import type {Point} from './svgEditorDomain';
/** Bounded conversion of one flat SVG subpath to editable 64px vertices. The
 * curve tolerance is expressed in normalized artboard units. No XML or SVG execution. */
export function flattenIconPath(text:string,project:(x:number,y:number)=>Point,maxPoints:number):{points:Point[];closed:boolean}|null {
 try {
  const tokens=text.match(/[MLHVQCZmlhvqcz]|[-+]?(?:\d+\.?\d*|\.\d+)/g)??[];
  if(!tokens.length||tokens.length>maxPoints*8||text.replace(/[MLHVQCZmlhvqcz]|[-+]?(?:\d+\.?\d*|\.\d+)|[\s,]/g,''))return null;
  let i=0,commands=0,current:Point=[0,0],start:Point=[0,0],cmd='',closed=false;
  const points:Point[]=[];
  const add=(p:Point)=>{if(points.length>=maxPoints)throw Error();if(!points.length||Math.hypot(p[0]-points.at(-1)![0],p[1]-points.at(-1)![1])>.001)points.push(p);};
  const number=()=>{const token=tokens[i++];if(token===undefined||!/^[-+]?(?:\d+\.?\d*|\.\d+)$/.test(token))throw Error();const n=Number(token);if(!Number.isFinite(n)||Math.abs(n)>1e6)throw Error();return n;};
  const point=(relative:boolean):Point=>[number()+(relative?current[0]:0),number()+(relative?current[1]:0)];
  const mid=(a:Point,b:Point):Point=>[(a[0]+b[0])/2,(a[1]+b[1])/2];
  const distance=(p:Point,a:Point,b:Point)=>{const dx=b[0]-a[0],dy=b[1]-a[1],den=dx*dx+dy*dy,t=den?Math.max(0,Math.min(1,((p[0]-a[0])*dx+(p[1]-a[1])*dy)/den)):0;return Math.hypot(p[0]-a[0]-t*dx,p[1]-a[1]-t*dy)};
  const curve=(a:Point,b:Point,c:Point,d:Point,depth=0)=>{
   if(Math.max(distance(b,a,d),distance(c,a,d))<=.16){add(d);return;}if(depth>=10)throw Error();
   const ab=mid(a,b),bc=mid(b,c),cd=mid(c,d),abc=mid(ab,bc),bcd=mid(bc,cd),m=mid(abc,bcd);curve(a,ab,abc,m,depth+1);curve(m,bcd,cd,d,depth+1);
  };
  while(i<tokens.length){if(++commands>maxPoints)throw Error();if(/^[A-Za-z]$/.test(tokens[i]))cmd=tokens[i++];if(!cmd||closed)throw Error();
   const type=cmd.toUpperCase(),relative=cmd!==type;
   if(type==='M'){if(points.length)throw Error();current=point(relative);start=current;add(project(...current));cmd=relative?'l':'L';continue;}
   if(!points.length)throw Error();
   if(type==='Z'){closed=true;if(i!==tokens.length)throw Error();continue;}
   if(type==='L'){current=point(relative);add(project(...current));}
   else if(type==='H'){current=[number()+(relative?current[0]:0),current[1]];add(project(...current));}
   else if(type==='V'){current=[current[0],number()+(relative?current[1]:0)];add(project(...current));}
   else if(type==='C'||type==='Q'){
    const a=project(...current),b=project(...point(relative));
    if(type==='C'){const c=project(...point(relative));current=point(relative);curve(a,b,c,project(...current));}
    else{current=point(relative);const d=project(...current);curve(a,[a[0]+(b[0]-a[0])*2/3,a[1]+(b[1]-a[1])*2/3],[d[0]+(b[0]-d[0])*2/3,d[1]+(b[1]-d[1])*2/3],d);}
   }else throw Error();
  }
  if(closed&&points.length>2){const z=project(...start),last=points.at(-1)!;if(Math.hypot(z[0]-last[0],z[1]-last[1])<.001)points.pop();}
  return points.length>=2?{points,closed}:null;
 }catch{return null;}
}
