import {describe,expect,it} from 'vitest';
import {archiveJobRunning,archivePollDelay} from './useArchiveJobStatus';
describe('archive status request budgeting',()=>{
 it('does not poll idle or terminal jobs, even when status is unavailable',()=>{
  for(const state of ['idle','complete','failed','cancelled'] as const){
   expect(archiveJobRunning(state)).toBe(false);expect(archivePollDelay(state,false,0)).toBeNull();expect(archivePollDelay(state,true,1)).toBeNull();
  }
 });
 it('follows active progress and backs off on transient failures',()=>{
  expect(archivePollDelay('running',false,0)).toBe(1200);
  expect(archivePollDelay('publishing',false,0)).toBe(1200);
  expect(archivePollDelay('running',true,1)).toBe(3000);
  expect(archivePollDelay('running',true,50)).toBe(10000);
 });
});
