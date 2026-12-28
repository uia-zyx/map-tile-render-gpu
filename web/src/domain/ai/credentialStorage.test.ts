import {describe,it,expect,vi} from 'vitest';
import {purgeLegacyAIKey} from './credentialStorage';
describe('legacy provider credential scrub',()=>{
 it('removes exact legacy values from both stores without reading or writing',()=>{
  const local={removeItem:vi.fn(),getItem:vi.fn(),setItem:vi.fn()};const session={removeItem:vi.fn(),getItem:vi.fn(),setItem:vi.fn()};
  vi.stubGlobal('localStorage',local);vi.stubGlobal('sessionStorage',session);
  try{purgeLegacyAIKey();expect(local.removeItem).toHaveBeenCalledOnce();expect(local.removeItem).toHaveBeenCalledWith('map-tile.ai.key.v1');expect(session.removeItem).toHaveBeenCalledWith('map-tile.ai.key.v1');expect(local.getItem).not.toHaveBeenCalled();expect(local.setItem).not.toHaveBeenCalled();expect(session.getItem).not.toHaveBeenCalled();expect(session.setItem).not.toHaveBeenCalled();}finally{vi.unstubAllGlobals();}
 });
});
