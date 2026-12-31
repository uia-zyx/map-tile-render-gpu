import {createContext,lazy,Suspense,useContext,useEffect,useState,type ReactNode} from 'react';
const GlassLayer=lazy(()=>import('../../vendor/liquid-glass/glass-layer'));
const Active=createContext(false);
/** One shared mode setting; mobile/reduced-motion keep native interaction and CSS
 * fallback. ?glass=on opts in on touch hardware; ?glass=off is a diagnostic fallback. */
let hardwareGlass:boolean|undefined;
function canUseHardwareGlass(){
 if(hardwareGlass!==undefined)return hardwareGlass;
 try{const c=document.createElement('canvas'),gl=c.getContext('webgl2');if(!gl)return hardwareGlass=false;
  const debug=gl.getExtension('WEBGL_debug_renderer_info'),renderer=debug?String(gl.getParameter(debug.UNMASKED_RENDERER_WEBGL)):String(gl.getParameter(gl.RENDERER));
  hardwareGlass=!/swiftshader|llvmpipe|softpipe|software|basic render|warp rasterizer/i.test(renderer);gl.getExtension('WEBGL_lose_context')?.loseContext();return hardwareGlass;
 }catch{return hardwareGlass=false;}
}
const supported=()=>{const requested=new URLSearchParams(location.search).get('glass');return !matchMedia('(prefers-reduced-motion: reduce)').matches&&!matchMedia('(forced-colors: active)').matches&&requested!=='off'&&(requested==='on'||matchMedia('(min-width: 851px) and (pointer: fine)').matches&&canUseHardwareGlass());};
export function StudioGlassProvider({children}:{children:ReactNode}){
 const [enabled,setEnabled]=useState(false);
 useEffect(()=>{const q=matchMedia('(prefers-color-scheme: dark)');const sync=()=>{document.documentElement.dataset.glassSystemDark=String(q.matches);};sync();q.addEventListener('change',sync);return()=>q.removeEventListener('change',sync);},[]);
 useEffect(()=>{
  const queries=[matchMedia('(prefers-reduced-motion: reduce)'),matchMedia('(forced-colors: active)'),matchMedia('(min-width: 851px) and (pointer: fine)')];let alive=true,seq=0,timer:ReturnType<typeof setTimeout>|undefined;
  const update=()=>{const token=++seq;if(timer)clearTimeout(timer);if(!supported()){setEnabled(false);return;}
   // Native Studio renders first. Only opt into the complete kit after its
   // chunks resolve. Never replace a focused editing control mid-keystroke.
   Promise.all([import('../../vendor/liquid-glass/glass-layer'),import('../../vendor/liquid-glass/glass-button'),import('../../vendor/liquid-glass/glass-card'),import('../../vendor/liquid-glass/glass-input'),import('../../vendor/liquid-glass/glass-select'),import('../../vendor/liquid-glass/controls/Checkbox'),import('../../vendor/liquid-glass/controls/Switch'),import('../../vendor/liquid-glass/controls/RangeSlider'),import('../../vendor/liquid-glass/glass-tabs'),import('../../vendor/liquid-glass/glass-button-group'),import('../../vendor/liquid-glass/glass-dropdown-menu'),import('../../vendor/liquid-glass/glass-popover')]).then(()=>{
    const activate=()=>{if(!alive||seq!==token||!supported())return;if(document.activeElement?.matches('input,textarea,select,button,[contenteditable=true]')){timer=setTimeout(activate,160);return;}setEnabled(true);};timer=setTimeout(activate,0);
   }).catch(()=>{if(alive&&seq===token)setEnabled(false);});
  };update();for(const q of queries)q.addEventListener('change',update);return()=>{alive=false;if(timer)clearTimeout(timer);for(const q of queries)q.removeEventListener('change',update);};
 },[]);
 return <Active.Provider value={enabled}>{children}</Active.Provider>;
}
export function useGlassEnabled(){return useContext(Active);}
/** The native GIS overlays use the original library's low-level lens instead of
 * taking a snapshot of cartographic data. */
export function StudioGlass({navigation=false}:{navigation?:boolean}){
 const enabled=useGlassEnabled();if(!enabled)return null;
 return <Suspense fallback={null}>{navigation?<GlassLayer material="clear" surface="hybrid" backdrop=".workspace-nav" swell={false} pull={false} live={false}/>:<GlassLayer material="tinted" surface="liquid" swell={false} pull={false} live={false}/>}</Suspense>;
}
