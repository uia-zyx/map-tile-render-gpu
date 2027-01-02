import {type ComponentPropsWithRef,type ReactNode,type HTMLAttributes} from 'react';
import {StudioGlass} from './StudioGlass';
import type {ToolHelpId} from '../../domain/ui/toolHelp';

/** Stable, opaque native Studio controls. Only map overlays opt into the
 * decorative lens; editing DOM must never be replaced by a WebGL component. */
export function StudioButton(props:ComponentPropsWithRef<'button'>){
 const {children,...rest}=props;
 return <button {...rest}>{children}</button>;
}
export function StudioCard({children,...props}:HTMLAttributes<HTMLElement>){
 return <section {...props}>{children}</section>;
}
export function StudioSearch({value,onChange,label,icon}:{value:string;onChange:(s:string)=>void;label:string;icon?:ReactNode}){
 return <div className="search">{icon}<input aria-label={label} placeholder={label} value={value} onChange={e=>onChange(e.target.value)}/></div>;
}
export function StudioSelect({label,value,options,onChange,disabled=false,id,help}:{label:string;value:string;options:{value:string;label:string;disabled?:boolean}[];onChange:(v:string)=>void;disabled?:boolean;id?:string;help?:ToolHelpId}){
 return <label className="field">{label}<select id={id} aria-label={label} data-tool-help={help} value={value} disabled={disabled} onChange={e=>onChange(e.target.value)}>{options.map(o=><option key={o.value} value={o.value} disabled={o.disabled}>{o.label}</option>)}</select></label>;
}
export function StudioCheck({label,checked,onChange,disabled=false,help,switchControl=false}:{label:string;checked:boolean;onChange:(b:boolean)=>void;disabled?:boolean;help?:ToolHelpId;switchControl?:boolean}){
 return <label className={'checkbox-row'+(switchControl?' studio-switch-row':'')}><input className={switchControl?'studio-switch':undefined} data-tool-help={help} type="checkbox" checked={checked} disabled={disabled} onChange={e=>onChange(e.target.checked)}/> <span>{label}</span></label>;
}
export function StudioRange({label,value,onChange,min,max,step,disabled=false,help}:{label:string;value:number;onChange:(v:number)=>void;min:number;max:number;step:number;disabled?:boolean;help?:ToolHelpId}){
 return <input aria-label={label} data-tool-help={help} type="range" min={min} max={max} step={step} value={value} disabled={disabled} onChange={e=>onChange(e.target.valueAsNumber)}/>;
}
export function StudioTabs<T extends string>({label,value,options,onChange}:{label:string;value:T;options:{value:T;label:ReactNode}[];onChange:(v:T)=>void}){
 return <div role="group" aria-label={label} className="studio-liquid-tabs-fallback">{options.map(o=><button key={o.value} type="button" aria-pressed={o.value===value} onClick={()=>onChange(o.value)}>{o.label}</button>)}</div>;
}

/** One decorative lens behind the native floating controls. Same geometry,
 * events and accessibility in hardware, disabled and reduced-motion modes. */
export function StudioToolbarGroup({children,label,vertical=false,className=''}:{children:ReactNode;label:string;vertical?:boolean;className?:string}){
 return <div data-glass-host="" data-map-glass="toolbar" data-orientation={vertical?'vertical':'horizontal'} className={className} role="group" aria-label={label}><StudioGlass/>{children}</div>;
}
export function StudioMenuSurface(props:ComponentPropsWithRef<'div'>){
 const {children,...rest}=props;return <div {...rest}>{children}</div>;
}
export function StudioActionMenu({label,icon,items}:{label:string;icon?:ReactNode;items:{label:string;action:()=>void;icon?:ReactNode}[]}) {
 return <details className="data-advanced" onKeyDown={e=>{if(e.key==='Escape'){e.currentTarget.open=false;e.currentTarget.querySelector('summary')?.focus();}}}><summary>{icon} {label}</summary>{items.map(item=><button key={item.label} type="button" className="secondary wide" onClick={e=>{const menu=e.currentTarget.closest('details');if(menu)menu.open=false;item.action();}}>{item.icon} {item.label}</button>)}</details>;
}
export function StudioPopover({label,children,help}:{label:string;children:ReactNode;help?:ToolHelpId}){
 return <details className="composition-help" onKeyDown={e=>{if(e.key==='Escape'){e.currentTarget.open=false;e.currentTarget.querySelector('summary')?.focus();}}}><summary data-tool-help={help}>{label}</summary>{children}</details>;
}
