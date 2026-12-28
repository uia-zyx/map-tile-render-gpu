import {describe,it,expect} from 'vitest';
import {svgShapes,presetShape,mirrorShape} from './svgShapeLibrary';
import {INITIAL_STYLE,normalizeShape,shapesSvg,createHistory,commitHistory,undoHistory} from './svgEditorDomain';
describe('editable original shapes',()=>{
 it('generates every preset with bounded editable points and no raw SVG content',()=>{
  for(const key of Object.keys(svgShapes) as (keyof typeof svgShapes)[]){
   for(const style of [INITIAL_STYLE,{...INITIAL_STYLE,fill:'#c0ffee'}]){
    const shape=presetShape(key,1,style)!;
    expect(normalizeShape(shape)).toEqual(shape);
    expect(shapesSvg([shape])).not.toMatch(/href|url\(|script|style=/);
   }
  }
 });
 it('mirrors a rotated asymmetric shape reversibly and keeps one undoable edit',()=>{
  const shape={...presetShape('arrow',1,INITIAL_STYLE)!,angle:25};
  const mirrored=mirrorShape(shape,'x');expect(mirrored.angle).toBe(335);expect(mirrorShape(mirrored,'x')).toEqual(shape);
  const h=commitHistory(createHistory([shape]),[mirrored]);expect(undoHistory(h).present).toEqual([shape]);
 });
});
