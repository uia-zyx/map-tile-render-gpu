import {describe,it,expect} from 'vitest';
import {safeUiFailure} from './uiFailureDomain';
describe('safe local UI failure receipt',()=>{
 it('classifies minified React depth errors without raw messages, URLs or project data',()=>{
  const result=safeUiFailure(new Error('Minified React error #185; secret map query'), '\n at MapCanvas (https://host/project?name=private)\n at Studio (index.js:1:4)\n at https://host/secret\n at invalid/secret');
  expect(result).toEqual({code:'react_maximum_update_depth',components:['MapCanvas','Studio']});
  expect(safeUiFailure(new Error('Maximum update depth exceeded'),null).code).toBe('react_maximum_update_depth');
  expect(safeUiFailure(new Error('database password'),null)).toEqual({code:'ui_render_failure',components:[]});
 });
});
