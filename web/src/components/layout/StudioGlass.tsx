import {lazy,Suspense,useEffect,useState} from 'react';
const GlassLayer=lazy(()=>import('../../vendor/liquid-glass/glass-layer'));

/** A bounded set of decorative upstream lenses, preserving native controls.
 * Clear refraction is confined to the navigation bar (no map/data snapshots).
 * Map overlays are tinted, not reconstructed from the map's WebGL framebuffer.
 */
export function StudioGlass({navigation=false}:{navigation?:boolean}){
 const supported=()=>{const requested=new URLSearchParams(location.search).get('glass');return !matchMedia('(prefers-reduced-motion: reduce)').matches&&!matchMedia('(forced-colors: active)').matches&&requested!=='off'&&(requested==='on'||matchMedia('(min-width: 851px) and (pointer: fine)').matches);};
 const [enabled,setEnabled]=useState(supported);
 useEffect(()=>{const queries=[matchMedia('(prefers-reduced-motion: reduce)'),matchMedia('(forced-colors: active)'),matchMedia('(min-width: 851px) and (pointer: fine)')];const update=()=>setEnabled(supported());for(const q of queries)q.addEventListener('change',update);return()=>{for(const q of queries)q.removeEventListener('change',update);};},[]);
 if(!enabled)return null;
 return <Suspense fallback={null}>{navigation?<GlassLayer material="clear" surface="hybrid" backdrop=".workspace-nav" swell={false} pull={false} live={false}/>:<GlassLayer material="tinted" surface="liquid" swell={false} pull={false} live={false}/>}</Suspense>;
}
