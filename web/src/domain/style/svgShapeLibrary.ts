import {normalizeShape,type Point,type Shape,type ShapeStyle} from './svgEditorDomain';
/** Original parametric primitives. Inserted as editable native shapes, never raw markup. */
export const svgShapes={triangle:'Треугольник',pentagon:'Пятиугольник',hexagon:'Шестиугольник',star:'Звезда',diamond:'Ромб',arrow:'Стрелка',chevron:'Шеврон',cross:'Крест',ring:'Кольцо',pin:'Метка',house:'Дом',tree:'Дерево'} as const;
export type SvgPreset=keyof typeof svgShapes;
const radial=(n:number,r:number,inner?:number):Point[]=>Array.from({length:inner?n*2:n},(_,i)=>{const a=-Math.PI/2+i*Math.PI*2/(inner?n*2:n),d=inner&&i%2?inner:r;return [32+Math.cos(a)*d,32+Math.sin(a)*d]});
const outlines:Record<Exclude<SvgPreset,'ring'>,Point[]>={
 triangle:radial(3,24),pentagon:radial(5,24),hexagon:radial(6,24),star:radial(5,24,10.5),diamond:radial(4,23),
 arrow:[[8,24],[37,24],[37,12],[56,32],[37,52],[37,40],[8,40]],
 chevron:[[10,13],[25,13],[54,32],[25,51],[10,51],[39,32]],
 cross:[[25,10],[39,10],[39,25],[54,25],[54,39],[39,39],[39,54],[25,54],[25,39],[10,39],[10,25],[25,25]],
 pin:[[32,58],[11,29],[12,17],[20,9],[32,6],[44,9],[52,17],[53,29]],
 house:[[7,30],[32,8],[57,30],[51,30],[51,55],[13,55],[13,30]],
 tree:[[32,7],[49,29],[42,29],[55,45],[37,45],[37,57],[27,57],[27,45],[9,45],[22,29],[15,29]],
};
export function presetShape(kind:SvgPreset,id:number,style:ShapeStyle):Shape|null {
 if(kind==='ring')return normalizeShape({...style,id,kind:'ellipse',points:[[10,10],[54,54]],fill:null,stroke:style.stroke??style.fill??'#243d36',angle:0});
 const points=outlines[kind];if(!points)return null;
 return normalizeShape({...style,id,kind:'path',points:style.fill?points:[...points,points[0]],angle:0});
}
/** Reflect visible shape across the selected local bounding box center. */
export const mirrorShape=(shape:Shape,axis:'x'|'y'):Shape=>{
 const coord=axis==='x'?0:1,values=shape.points.map(p=>p[coord]),sum=Math.min(...values)+Math.max(...values);
 return normalizeShape({...shape,angle:-shape.angle,points:shape.points.map(p=>coord===0?[sum-p[0],p[1]]:[p[0],sum-p[1]])})??shape;
};
