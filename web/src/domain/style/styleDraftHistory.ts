import type {Style} from '../types';
export type StyleDraftHistory={present:Style|null;past:(Style|null)[];future:(Style|null)[]};
export type StyleDraftAction={kind:'reset';style:Style|null}|{kind:'replace';style:Style|null}|{kind:'change';change:Partial<Style>}|{kind:'undo'}|{kind:'redo'};
export const styleHistory=(style:Style|null):StyleDraftHistory=>({present:style,past:[],future:[]});
const LIMIT=32;
export function styleDraftReducer(state:StyleDraftHistory,action:StyleDraftAction):StyleDraftHistory{
 if(action.kind==='reset')return styleHistory(action.style);
 if(action.kind==='undo'){if(!state.past.length)return state;return {present:state.past.at(-1)??null,past:state.past.slice(0,-1),future:[state.present,...state.future].slice(0,LIMIT)};}
 if(action.kind==='redo'){if(!state.future.length)return state;return {present:state.future[0],past:[...state.past,state.present].slice(-LIMIT),future:state.future.slice(1)};}
 let next:Style|null;
 if(action.kind==='replace')next=action.style&&state.present?.scene3d&&action.style.scene3d===undefined?{...action.style,scene3d:structuredClone(state.present.scene3d)}:action.style;
 else {if(!state.present)return state;next={...state.present,...action.change};if(next.casing&&next.casing.width<next.width)next.casing={...next.casing,width:next.width};}
 if(JSON.stringify(next)===JSON.stringify(state.present))return state;
 return {present:next,past:[...state.past,state.present].slice(-LIMIT),future:[]};
}
