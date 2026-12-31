import {describe,expect,it} from 'vitest';
import {readFileSync} from 'node:fs';
import {glassTokens} from '../../vendor/liquid-glass/controls/glass/tokens';
const style=readFileSync(new URL('../../styles/liquidGlass.css',import.meta.url),'utf8');
const legacy=readFileSync(new URL('../../styles/global.css',import.meta.url),'utf8');
describe('one Liquid Glass visual token system',()=>{
 it('uses the upstream neutral theme and accent values without a second legacy root palette',()=>{
  for(const t of Object.values(glassTokens))for(const value of [t.surface,t.track,t.accent,t.accentDeep,t.frostCenter,t.frostEdge,t.text,t.textMuted])expect(style.toLowerCase(),value).toContain(value.toLowerCase());
  expect(legacy).not.toMatch(/--(?:bg|panel|surface|text|muted|accent):\s*#/);expect(legacy).not.toContain('#111923');expect(legacy).not.toContain('#2563d6');
 });
});
