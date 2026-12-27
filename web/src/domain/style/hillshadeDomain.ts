import type {HillshadeMode,HillshadeSettings} from '../types';
export const defaultHillshadeSettings=(derived=false):HillshadeSettings=>({mode:derived?'regular':'multidirectional',algorithm:'horn',z_factor:1,compute_edges:!derived,...(derived?{scale:1}:{})});
export function changeHillshadeMode(s:HillshadeSettings,mode:HillshadeMode):HillshadeSettings{
 const next={...s,mode};if(mode==='multidirectional')delete next.azimuth;if(mode==='igor')delete next.altitude;return next;
}
export function validHillshadeSettings(s:HillshadeSettings):boolean{
 const inRange=(n:number|undefined,min:number,max:number)=>n===undefined||Number.isFinite(n)&&n>=min&&n<=max;
 return !!s&&(s.blend===undefined||['grayscale','overlay'].includes(s.blend))&&['regular','combined','multidirectional','igor'].includes(s.mode)&&['horn','zevenbergen_thorne'].includes(s.algorithm)&&typeof s.compute_edges==='boolean'&&typeof s.z_factor==='number'&&inRange(s.z_factor,.01,100)&&inRange(s.scale,.01,1000)&&inRange(s.azimuth,0,360)&&inRange(s.altitude,0,90)&&(s.mode!=='multidirectional'||s.azimuth===undefined)&&(s.mode!=='igor'||s.altitude===undefined);
}
