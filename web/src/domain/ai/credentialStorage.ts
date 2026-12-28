// Migration of a removed feature. Never read or transmit the prior value.
// This also runs at application startup, not only after opening AI settings.
const LEGACY_AI_KEY='map-tile.ai.key.v1';
export function purgeLegacyAIKey():void {
 try{localStorage.removeItem(LEGACY_AI_KEY);}catch{/* disabled browser storage */}
 try{sessionStorage.removeItem(LEGACY_AI_KEY);}catch{/* disabled browser storage */}
}
export function watchLegacyAIKey():void {
 purgeLegacyAIKey();
 if(typeof window!=='undefined')window.addEventListener('storage',e=>{if(e.key===LEGACY_AI_KEY)purgeLegacyAIKey();});
}
