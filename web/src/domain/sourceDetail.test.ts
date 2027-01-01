import {expect,it} from 'vitest';
import {normalizeStyle,mergeBasicStyle} from './index';
it('accepts and retains optical source detail without changing base styles',()=>{
 const raw={fill:[.1,.2,.3,1],stroke:[.1,.2,.3,1],point:[.1,.2,.3,1],width:1,radius:1,generalize:true,scene3d:{role:'building',height_field:'height',levels_field:'building:levels',fallback_height_m:10,level_height_m:3.2}};
 const plain=normalizeStyle(raw)!;expect(plain.scene3d?.source_detail).toBeUndefined();
 const full=normalizeStyle({...raw,scene3d:{...raw.scene3d,source_detail:true}})!;
 expect(full.scene3d?.source_detail).toBe(true);expect(full.generalize).toBe(true);
 expect(mergeBasicStyle(full,plain).scene3d?.source_detail).toBe(true);
 expect(normalizeStyle({...raw,scene3d:{...raw.scene3d,source_detail:'yes'}})).toBeNull();
});
