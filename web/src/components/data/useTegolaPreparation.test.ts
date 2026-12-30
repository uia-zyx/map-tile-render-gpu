import {describe,expect,it} from 'vitest';
import {nativePlanAutomatic,nativePlanCompatible,nativePlanConfirmable,type TegolaPlan} from './useTegolaPreparation';

const managed:TegolaPlan={compile_ready:true,safe_automatic_native:true,native_confirmation_ready:true,
 explicit_native_confirmation_required:false,maplibre_style_compatible:false,query_groups:14,issues:[],
 maplibre_unsupported:[{id:'roads',reason:'native_style_not_maplibre_basic'}],
 native_fidelity_issues:[{id:'roads',reason:'line_full_path_label_anchor'}]};

describe('automatic native Tegola policy',()=>{
 it('uses the server attestation independently of portable PBF support',()=>{
  expect(nativePlanAutomatic(managed)).toBe(true);
  expect(nativePlanConfirmable(managed)).toBe(false);
  expect(nativePlanCompatible(managed)).toBe(false);
 });
 it('requires explicit approval for an unattested coarser source',()=>{
  const plan={...managed,safe_automatic_native:false,explicit_native_confirmation_required:true,
   native_fidelity_issues:[{id:'roads',reason:'coarser_overlay_quantization'}]};
  expect(nativePlanAutomatic(plan)).toBe(false);
  expect(nativePlanConfirmable(plan)).toBe(true);
 });
 it('honors previously supported manual-only servers and rejects blocked plans',()=>{
  expect(nativePlanAutomatic({...managed,safe_automatic_native:undefined})).toBe(false);
  expect(nativePlanConfirmable({...managed,safe_automatic_native:undefined,explicit_native_confirmation_required:undefined})).toBe(true);
  const blocked={...managed,partial_preview_ready:true,issues:[{id:'roads',reason:'tegola_query_permission_denied'}]};
  expect(nativePlanAutomatic(blocked)).toBe(false);
  expect(nativePlanConfirmable(blocked)).toBe(false);
  expect(nativePlanAutomatic({...managed,compile_ready:false})).toBe(false);
 });
});
