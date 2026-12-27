import {describe,it,expect} from 'vitest';
import {compositeBody,compositeTileUrl} from './sharedComposite';
import {parseDiagnosticReport,noteDiagnostic,summarizeDiagnostics,receiptId,DIAGNOSTIC_TTL,MAX_DIAGNOSTIC_TILES,diagnosticsFor,mergeDiagnosticBatch,newDiagnosticGeneration,type DiagnosticGeneration,type DiagnosticUpdate} from './renderDiagnosticsDomain';
const report={tile:{z:2,x:1,y:2},requested:2,rendered:1,all_failed:false,issues:[{layer_id:'roads',source_alias:'db',code:'invalid_filter',mask_source_id:null}]};
describe('partial composite diagnostics',()=>{
 it('opts in only in Studio POST, preserves strict saved URL behavior',()=>{const c={layers:['a','b'],priorities:[0,1],buffer:4};expect(compositeBody(c,'cpu')).toBeUndefined();expect(compositeTileUrl(c,'cpu','/api/projects/p')).toContain('?layers=');expect(JSON.parse(compositeBody(c,'cpu',true)!).recover_sources).toBe(true);expect(compositeTileUrl(c,'cpu','/api/projects/p',false,true)).toBe('/api/projects/p/composite/{z}/{x}/{y}.png')});
 it('validates scope, counts, known codes and strips driver text',()=>{const r=parseDiagnosticReport({...report,raw_sql:'password=secret'},['roads','water'])!;expect(r.issues[0].code).toBe('invalid_filter');expect(JSON.stringify(r)).not.toContain('secret');expect(parseDiagnosticReport(report,['water'])).toBeNull();expect(parseDiagnosticReport({...report,all_failed:true},['roads'])).toBeNull();expect(parseDiagnosticReport({...report,issues:[{...report.issues[0],code:'raw sql'}]},['roads'])).toBeNull();expect(receiptId('a'.repeat(32))).toBe('a'.repeat(32));expect(receiptId('../a')).toBeNull()});
 it('accepts typed raster codes but never raw GDAL text',()=>{for(const code of ['raster_unavailable','raster_empty','raster_timeout']){expect(parseDiagnosticReport({...report,issues:[{...report.issues[0],source_alias:null,code}]},['roads'])?.issues[0].code).toBe(code)}expect(parseDiagnosticReport({...report,issues:[{...report.issues[0],code:'gdal arbitrary diagnostic'}]},['roads'])).toBeNull()});
 it('records partial receipts and clears only a recovered tile, not unrelated failures',()=>{const r=parseDiagnosticReport(report,['roads'])!;let state=noteDiagnostic(new Map(),'a',r,100);state=noteDiagnostic(state,'b',r,100);state=noteDiagnostic(state,'a',null,101);expect(summarizeDiagnostics(state,['roads'],101).partialTiles).toBe(1);state=noteDiagnostic(state,'b',null,102);expect(summarizeDiagnostics(state,['roads'],102).partialTiles).toBe(0)});
 it('server receipt expiry never silently turns cached partial image healthy; scope and zoom remain isolated',()=>{const r=parseDiagnosticReport(report,['roads'])!;let state=noteDiagnostic(new Map(),'a',r,0,2);state=noteDiagnostic(state,'b',undefined,100,3);expect(summarizeDiagnostics(state,[],101,3).unknownTiles).toBe(1);expect(summarizeDiagnostics(state,['roads'],DIAGNOSTIC_TTL+1,2).partialTiles).toBe(1);expect(summarizeDiagnostics(state,['roads'],DIAGNOSTIC_TTL+1,2).expiredTiles).toBe(1);expect(summarizeDiagnostics(state,['roads'],102,4).partialTiles).toBe(0);state=noteDiagnostic(state,'a',null,DIAGNOSTIC_TTL+2,2);expect(summarizeDiagnostics(state,['roads'],DIAGNOSTIC_TTL+2,2).partialTiles).toBe(0)});
 it('rejects delayed old-source receipts after retry/switch, including same tile key',()=>{
  expect(newDiagnosticGeneration()).not.toBe(newDiagnosticGeneration());
  const r=parseDiagnosticReport(report,['roads'])!,old:DiagnosticGeneration={identity:'old',reports:noteDiagnostic(new Map(),'same',r,1,2)};
  const update=(receipt:DiagnosticUpdate['receipt'],observed:number):DiagnosticUpdate=>({key:'same',receipt,observed,zoom:2});
  const stale={identity:'old',updates:new Map([['same',update(r,2)]])};
  expect(diagnosticsFor(old,'new').size).toBe(0);
  expect(mergeDiagnosticBatch(old,'new',stale)).toBe(old);
  const healthy={identity:'new',updates:new Map([['same',update(null,3)]])};
  expect(diagnosticsFor(mergeDiagnosticBatch(old,'new',healthy),'new').size).toBe(0);
  const next=mergeDiagnosticBatch(old,'new',{identity:'new',updates:new Map([['same',update(undefined,4)]])});
  expect(diagnosticsFor(next,'new').get('same')?.receipt).toBeUndefined();
  expect(mergeDiagnosticBatch(next,'new',stale)).toBe(next);
  const recovered=mergeDiagnosticBatch(next,'new',healthy);expect(recovered.reports.size).toBe(0);
  expect(mergeDiagnosticBatch(recovered,'new',healthy)).toBe(recovered);
 });
 it('bounds local report state',()=>{let state=noteDiagnostic(new Map(),'0',undefined,0);for(let i=1;i<=MAX_DIAGNOSTIC_TILES;i++)state=noteDiagnostic(state,String(i),undefined,i);expect(state.size).toBe(MAX_DIAGNOSTIC_TILES);expect(state.has('0')).toBe(false)});
});
